//! File operations relative to a directory that stays open. A folder or link put in
//! its place later is never used.
use std::{fs::File, io, path::Path};

/// Volume and file number. Equal for two handles only when they are the same file.
pub(crate) type Identity = (u64, u64);

pub(crate) struct HeldDir(File);

impl HeldDir {
    /// Opens the directory itself, never one that a link leads to.
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        native::open_root(path).map(Self)
    }

    /// The open directory, to check or to flush.
    pub(crate) fn file(&self) -> &File {
        &self.0
    }

    pub(crate) fn child(&self, name: &str) -> io::Result<Option<Self>> {
        found(native::open_dir(&self.0, name)).map(|dir| dir.map(Self))
    }

    /// An ordinary file with one name. A link, a directory or a pipe is an error.
    pub(crate) fn open_file(&self, name: &str) -> io::Result<Option<File>> {
        found(native::open_file(&self.0, name))
    }

    /// What has this name now. Links are not followed.
    pub(crate) fn entry(&self, name: &str) -> io::Result<Option<Identity>> {
        found(native::entry(&self.0, name))
    }

    /// Creates a file that only its owner can read, for `replace` or `discard`.
    pub(crate) fn create(&self, name: &str) -> io::Result<File> {
        native::create(&self.0, name)
    }

    /// Gives `file`, which `create` made as `from`, the name `to`.
    pub(crate) fn replace(&self, file: &File, from: &str, to: &str) -> io::Result<()> {
        native::replace(&self.0, file, from, to)
    }

    /// Removes a file that `create` made, unless something else has its name now.
    pub(crate) fn discard(&self, file: &File, name: &str) -> io::Result<()> {
        if self.entry(name)? == Some(identity(file)?) {
            self.remove(name)?;
        }
        Ok(())
    }

    /// Removes a file or a link, never a directory. An absent name is no error.
    pub(crate) fn remove(&self, name: &str) -> io::Result<()> {
        found(native::remove(&self.0, name)).map(|_| ())
    }

    /// The longest name an entry here can have.
    pub(crate) fn name_limit(&self) -> io::Result<usize> {
        native::name_limit(&self.0)
    }
}

pub(crate) fn identity(file: &File) -> io::Result<Identity> {
    native::identity(file)
}

fn found<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(unix)]
mod native {
    use super::*;
    use std::{
        ffi::CString,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::fs::{MetadataExt, OpenOptionsExt},
        },
    };

    const DIRECTORY: i32 = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

    fn component(name: &str) -> io::Result<CString> {
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a single file name",
            ));
        }
        CString::new(name).map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))
    }

    fn check(result: i32) -> io::Result<i32> {
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(result)
    }

    fn open(dir: &File, name: &str, flags: i32) -> io::Result<File> {
        let name = component(name)?;
        // SAFETY: a live directory FD and a NUL-terminated single name.
        let fd = check(unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags, 0o600) })?;
        // SAFETY: openat returned a new FD that only this File owns.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    pub(super) fn open_root(path: &Path) -> io::Result<File> {
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(DIRECTORY)
            .open(path)
    }

    pub(super) fn open_dir(dir: &File, name: &str) -> io::Result<File> {
        open(dir, name, libc::O_RDONLY | DIRECTORY)
    }

    pub(super) fn open_file(dir: &File, name: &str) -> io::Result<File> {
        // A pipe would wait for its other end without O_NONBLOCK.
        let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        let file = open(dir, name, flags)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.nlink() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "entry is not an unaliased regular file",
            ));
        }
        Ok(file)
    }

    pub(super) fn entry(dir: &File, name: &str) -> io::Result<Identity> {
        let name = component(name)?;
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: a live directory FD, a NUL-terminated name and a writable output.
        check(unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        })?;
        // SAFETY: a successful fstatat filled the structure.
        let stat = unsafe { stat.assume_init() };
        Ok((stat.st_dev as u64, stat.st_ino as u64))
    }

    pub(super) fn create(dir: &File, name: &str) -> io::Result<File> {
        let new = libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        open(dir, name, libc::O_RDWR | new)
    }

    pub(super) fn replace(dir: &File, _: &File, from: &str, to: &str) -> io::Result<()> {
        let (from, to) = (component(from)?, component(to)?);
        let fd = dir.as_raw_fd();
        // SAFETY: a live directory FD and two NUL-terminated single names.
        check(unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) }).map(|_| ())
    }

    pub(super) fn remove(dir: &File, name: &str) -> io::Result<()> {
        let name = component(name)?;
        // SAFETY: a live directory FD and a NUL-terminated single name. Without
        // flags only a file or a link is removed.
        check(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) }).map(|_| ())
    }

    pub(super) fn name_limit(dir: &File) -> io::Result<usize> {
        // SAFETY: a live FD and a valid query.
        let limit = unsafe { libc::fpathconf(dir.as_raw_fd(), libc::_PC_NAME_MAX) };
        usize::try_from(limit)
            .ok()
            .filter(|limit| *limit > 0)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::Unsupported,
                    "directory name limit unavailable",
                )
            })
    }

    pub(super) fn identity(file: &File) -> io::Result<Identity> {
        let metadata = file.metadata()?;
        Ok((metadata.dev(), metadata.ino()))
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod native {
    use super::*;
    use crate::windows_fs;
    use std::{ffi::OsStr, os::windows::fs::OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
        FILE_GENERIC_WRITE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    // Windows flushes only what is open for writing, directories included.
    const ACCESS: u32 = FILE_GENERIC_READ | FILE_GENERIC_WRITE;
    // Nobody can rename or remove a directory that is held.
    const HELD: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;

    pub(super) fn open_root(path: &Path) -> io::Result<File> {
        let dir = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(HELD)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        windows_fs::verify_kind(&dir, true)?;
        Ok(dir)
    }

    pub(super) fn open_dir(dir: &File, name: &str) -> io::Result<File> {
        windows_fs::child_inherited(dir, OsStr::new(name), true, ACCESS, false, HELD)
    }

    pub(super) fn open_file(dir: &File, name: &str) -> io::Result<File> {
        let sharing = HELD | FILE_SHARE_DELETE;
        windows_fs::child_inherited(dir, OsStr::new(name), false, ACCESS, false, sharing)
    }

    pub(super) fn entry(dir: &File, name: &str) -> io::Result<Identity> {
        identity(&windows_fs::entry(dir, OsStr::new(name))?)
    }

    pub(super) fn create(dir: &File, name: &str) -> io::Result<File> {
        let (access, sharing) = (ACCESS | DELETE, HELD | FILE_SHARE_DELETE);
        windows_fs::child_inherited(dir, OsStr::new(name), false, access, true, sharing)
    }

    pub(super) fn replace(_: &File, file: &File, _: &str, to: &str) -> io::Result<()> {
        windows_fs::replace_entry(file, OsStr::new(to))
    }

    pub(super) fn remove(dir: &File, name: &str) -> io::Result<()> {
        windows_fs::remove_entry(dir, OsStr::new(name))
    }

    pub(super) fn name_limit(_: &File) -> io::Result<usize> {
        Ok(255)
    }

    pub(super) fn identity(file: &File) -> io::Result<Identity> {
        let (volume, index) = windows_fs::file_identity(file)?;
        Ok((volume.into(), index))
    }
}

#[cfg(not(any(unix, all(windows, target_arch = "x86_64"))))]
mod native {
    use super::*;

    fn unsupported<T>() -> io::Result<T> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "held directories are not supported on this platform",
        ))
    }
    pub(super) fn open_root(_: &Path) -> io::Result<File> {
        unsupported()
    }
    pub(super) fn open_dir(_: &File, _: &str) -> io::Result<File> {
        unsupported()
    }
    pub(super) fn open_file(_: &File, _: &str) -> io::Result<File> {
        unsupported()
    }
    pub(super) fn entry(_: &File, _: &str) -> io::Result<Identity> {
        unsupported()
    }
    pub(super) fn create(_: &File, _: &str) -> io::Result<File> {
        unsupported()
    }
    pub(super) fn replace(_: &File, _: &File, _: &str, _: &str) -> io::Result<()> {
        unsupported()
    }
    pub(super) fn remove(_: &File, _: &str) -> io::Result<()> {
        unsupported()
    }
    pub(super) fn name_limit(_: &File) -> io::Result<usize> {
        unsupported()
    }
    pub(super) fn identity(_: &File) -> io::Result<Identity> {
        unsupported()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    fn held() -> (tempfile::TempDir, HeldDir) {
        let root = tempfile::tempdir().unwrap();
        let dir = HeldDir::open(root.path()).unwrap();
        (root, dir)
    }

    #[test]
    fn a_created_file_replaces_one_that_is_open() {
        let (root, dir) = held();
        fs::write(root.path().join("kept"), b"old").unwrap();
        let reader = dir.open_file("kept").unwrap().unwrap();
        let mut file = dir.create("next").unwrap();
        file.write_all(b"new").unwrap();
        file.sync_all().unwrap();
        assert!(dir.create("next").is_err());
        dir.replace(&file, "next", "kept").unwrap();
        dir.file().sync_all().unwrap();
        assert_eq!(fs::read(root.path().join("kept")).unwrap(), b"new");
        assert_eq!(dir.entry("next").unwrap(), None);
        assert_eq!(dir.entry("kept").unwrap(), Some(identity(&file).unwrap()));
        assert_ne!(identity(&reader).unwrap(), identity(&file).unwrap());
    }

    #[test]
    fn absent_names_are_not_errors() {
        let (_root, dir) = held();
        assert!(dir.child("none").unwrap().is_none());
        assert!(dir.open_file("none").unwrap().is_none());
        assert_eq!(dir.entry("none").unwrap(), None);
        dir.remove("none").unwrap();
    }

    #[test]
    fn a_name_cannot_lead_out_of_the_directory() {
        let (_root, dir) = held();
        for name in ["", ".", "..", "a/b"] {
            assert!(dir.entry(name).is_err(), "{name:?}");
            assert!(dir.remove(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn directories_and_second_names_are_refused() {
        let (root, dir) = held();
        fs::create_dir(root.path().join("folder")).unwrap();
        fs::write(root.path().join("folder/inside"), b"keep").unwrap();
        assert!(dir.open_file("folder").is_err());
        assert!(dir.remove("folder").is_err());
        fs::write(root.path().join("one"), b"keep").unwrap();
        assert!(dir.child("one").is_err());
        fs::hard_link(root.path().join("one"), root.path().join("two")).unwrap();
        assert!(dir.open_file("one").is_err());
        dir.remove("two").unwrap();
        assert_eq!(fs::read(root.path().join("one")).unwrap(), b"keep");
        assert_eq!(
            fs::read(root.path().join("folder/inside")).unwrap(),
            b"keep"
        );
    }

    #[test]
    fn discard_leaves_a_file_that_took_the_name() {
        let (root, dir) = held();
        let file = dir.create("mine").unwrap();
        fs::rename(root.path().join("mine"), root.path().join("moved")).unwrap();
        fs::write(root.path().join("mine"), b"other").unwrap();
        dir.discard(&file, "mine").unwrap();
        assert_eq!(fs::read(root.path().join("mine")).unwrap(), b"other");
        dir.discard(&file, "moved").unwrap();
        assert_eq!(dir.entry("moved").unwrap(), None);
    }

    #[test]
    fn links_are_removed_but_never_followed() {
        #[cfg(unix)]
        use std::os::unix::fs::{symlink as link_dir, symlink as link_file};
        #[cfg(windows)]
        use std::os::windows::fs::{symlink_dir as link_dir, symlink_file as link_file};
        let (root, dir) = held();
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("target");
        fs::write(&target, b"outside").unwrap();
        if let Err(error) = link_file(&target, root.path().join("file")) {
            // Windows lets only some accounts make links.
            assert_eq!(error.raw_os_error(), Some(1314), "{error}");
            return;
        }
        link_dir(outside.path(), root.path().join("folder")).unwrap();
        assert!(HeldDir::open(&root.path().join("folder")).is_err());
        assert!(dir.open_file("file").is_err());
        assert!(dir.child("folder").is_err());
        assert_ne!(
            dir.entry("file").unwrap(),
            Some(identity(&File::open(&target).unwrap()).unwrap())
        );
        dir.remove("file").unwrap();
        dir.remove("folder").unwrap();
        assert_eq!(dir.entry("folder").unwrap(), None);
        assert_eq!(fs::read(&target).unwrap(), b"outside");
    }
}
