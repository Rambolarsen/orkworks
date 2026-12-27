//! File operations relative to a directory that stays open. A folder or link put in
//! its place later is never used.
use std::{fs::File, io, path::Path};

/// Volume and file number. Equal for two handles only when they are the same file.
pub(crate) type Identity = (u64, u64);

/// Changes when anyone writes, replaces or links the file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stamp {
    pub(crate) identity: Identity,
    pub(crate) len: u64,
    times: [i64; 4],
}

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

    /// Fails for a name that exists. Open it with `child`.
    pub(crate) fn create_dir(&self, name: &str) -> io::Result<()> {
        native::create_dir(&self.0, name)
    }

    /// Removes `dir`, which must be empty and still have this name.
    pub(crate) fn remove_dir(&self, name: &str, dir: &Self) -> io::Result<()> {
        native::remove_dir(&self.0, name, &dir.0)
    }

    /// The names in this directory. More than `limit` is the error `FileTooLarge`.
    /// `check` runs before each one.
    pub(crate) fn names(
        &self,
        limit: usize,
        check: impl FnMut() -> io::Result<()>,
    ) -> io::Result<Vec<String>> {
        native::names(&self.0, limit, check)
    }

    /// An ordinary file with one name. A link, a directory or a pipe is an error.
    pub(crate) fn open_file(&self, name: &str) -> io::Result<Option<File>> {
        found(native::open_file(&self.0, name))
    }

    /// Like `open_file`, but everything written goes to the end.
    pub(crate) fn open_append(&self, name: &str) -> io::Result<Option<File>> {
        found(native::open_append(&self.0, name))
    }

    /// What has this name now. Links are not followed.
    pub(crate) fn entry(&self, name: &str) -> io::Result<Option<Identity>> {
        found(native::entry(&self.0, name))
    }

    /// Creates a file that only its owner can read.
    pub(crate) fn create(&self, name: &str) -> io::Result<File> {
        native::create(&self.0, name)
    }

    /// Gives `file`, now called `from`, the name `to`.
    pub(crate) fn replace(&self, file: &File, from: &str, to: &str) -> io::Result<()> {
        native::replace(&self.0, file, from, to)
    }

    /// Removes `file`, unless something else has its name now.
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

pub(crate) fn stamp(file: &File) -> io::Result<Stamp> {
    native::stamp(file)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn not_text() -> io::Error {
    invalid("directory entry name is not text")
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
        ffi::{CStr, CString},
        os::{
            fd::{AsRawFd, FromRawFd, IntoRawFd},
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
        open_name(dir, &component(name)?, flags)
    }

    fn open_name(dir: &File, name: &CStr, flags: i32) -> io::Result<File> {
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
        open_regular(dir, name, libc::O_RDONLY)
    }

    pub(super) fn open_append(dir: &File, name: &str) -> io::Result<File> {
        open_regular(dir, name, libc::O_RDWR | libc::O_APPEND)
    }

    fn open_regular(dir: &File, name: &str, access: i32) -> io::Result<File> {
        // A pipe would wait for its other end without O_NONBLOCK.
        let flags = libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        let file = open(dir, name, access | flags)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.nlink() != 1 {
            return Err(invalid("entry is not an unaliased regular file"));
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

    pub(super) fn create_dir(dir: &File, name: &str) -> io::Result<()> {
        let name = component(name)?;
        // SAFETY: a live directory FD and a NUL-terminated single name.
        check(unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) }).map(|_| ())
    }

    pub(super) fn remove_dir(parent: &File, name: &str, dir: &File) -> io::Result<()> {
        if entry(parent, name)? != identity(dir)? {
            return Err(invalid("directory to remove was replaced"));
        }
        let name = component(name)?;
        let flags = libc::AT_REMOVEDIR;
        // SAFETY: a live directory FD and a NUL-terminated single name. Only an
        // empty directory is removed.
        check(unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) }).map(|_| ())
    }

    struct Entries(*mut libc::DIR);
    impl Drop for Entries {
        fn drop(&mut self) {
            // SAFETY: fdopendir returned this stream, and only this value closes it.
            unsafe { libc::closedir(self.0) };
        }
    }

    pub(super) fn names(
        dir: &File,
        limit: usize,
        mut proceed: impl FnMut() -> io::Result<()>,
    ) -> io::Result<Vec<String>> {
        // Opened again, because handles share their position in the directory.
        let fd = open_name(dir, c".", libc::O_RDONLY | DIRECTORY)?.into_raw_fd();
        // SAFETY: a live directory FD that nothing else owns.
        let stream = unsafe { libc::fdopendir(fd) };
        if stream.is_null() {
            let error = io::Error::last_os_error();
            // SAFETY: fdopendir failed and left the FD to us.
            unsafe { libc::close(fd) };
            return Err(error);
        }
        let stream = Entries(stream);
        let mut names = Vec::new();
        loop {
            proceed()?;
            // SAFETY: errno belongs to this thread. Zero tells the end from an error.
            #[cfg(target_os = "macos")]
            unsafe {
                *libc::__error() = 0
            };
            #[cfg(target_os = "linux")]
            unsafe {
                *libc::__errno_location() = 0
            };
            // SAFETY: the stream is live. The name is copied before the next call.
            let next = unsafe { libc::readdir(stream.0) };
            if next.is_null() {
                let error = io::Error::last_os_error();
                return match error.raw_os_error() {
                    Some(0) => Ok(names),
                    _ => Err(error),
                };
            }
            // SAFETY: readdir returned an entry with a NUL-terminated name.
            let name = unsafe { CStr::from_ptr((*next).d_name.as_ptr()) };
            if name == c"." || name == c".." {
                continue;
            }
            if names.len() == limit {
                return Err(io::Error::new(
                    io::ErrorKind::FileTooLarge,
                    "directory exceeds entry bound",
                ));
            }
            names.push(name.to_str().map_err(|_| not_text())?.to_owned());
        }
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

    pub(super) fn stamp(file: &File) -> io::Result<Stamp> {
        let m = file.metadata()?;
        Ok(Stamp {
            identity: (m.dev(), m.ino()),
            len: m.len(),
            times: [m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()],
        })
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod native {
    use super::*;
    use crate::windows_fs;
    use std::{
        ffi::OsStr,
        io::{Seek, SeekFrom},
        os::windows::fs::OpenOptionsExt,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
        FILE_GENERIC_WRITE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    // Windows flushes only what is open for writing, directories included.
    const ACCESS: u32 = FILE_GENERIC_READ | FILE_GENERIC_WRITE;
    const SHARED: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

    pub(super) fn open_root(path: &Path) -> io::Result<File> {
        let dir = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(SHARED)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        windows_fs::verify_kind(&dir, true)?;
        Ok(dir)
    }

    pub(super) fn open_dir(dir: &File, name: &str) -> io::Result<File> {
        windows_fs::child_inherited(dir, OsStr::new(name), true, ACCESS, false, SHARED)
    }

    pub(super) fn open_file(dir: &File, name: &str) -> io::Result<File> {
        windows_fs::child_inherited(dir, OsStr::new(name), false, ACCESS, false, SHARED)
    }

    pub(super) fn open_append(dir: &File, name: &str) -> io::Result<File> {
        let mut file = open_file(dir, name)?;
        file.seek(SeekFrom::End(0))?;
        Ok(file)
    }

    pub(super) fn entry(dir: &File, name: &str) -> io::Result<Identity> {
        identity(&windows_fs::entry(dir, OsStr::new(name))?)
    }

    pub(super) fn create(dir: &File, name: &str) -> io::Result<File> {
        windows_fs::child_inherited(dir, OsStr::new(name), false, ACCESS, true, SHARED)
    }

    /// The entry with this name for a change, if it still is `expected`.
    fn change(dir: &File, name: &str, expected: &File) -> io::Result<File> {
        let entry = windows_fs::entry_for_change(dir, OsStr::new(name))?;
        if identity(&entry)? != identity(expected)? {
            return Err(invalid("entry to change was replaced"));
        }
        Ok(entry)
    }

    pub(super) fn replace(dir: &File, file: &File, from: &str, to: &str) -> io::Result<()> {
        windows_fs::replace_entry(&change(dir, from, file)?, OsStr::new(to))
    }

    pub(super) fn create_dir(dir: &File, name: &str) -> io::Result<()> {
        windows_fs::child_inherited(dir, OsStr::new(name), true, ACCESS, true, SHARED).map(|_| ())
    }

    pub(super) fn remove_dir(parent: &File, name: &str, dir: &File) -> io::Result<()> {
        let entry = change(parent, name, dir)?;
        windows_fs::verify_kind(&entry, true)?;
        windows_fs::mark_remove(&entry)
    }

    pub(super) fn names(
        dir: &File,
        limit: usize,
        mut proceed: impl FnMut() -> io::Result<()>,
    ) -> io::Result<Vec<String>> {
        proceed()?;
        // Opened again, because handles share their position in the directory.
        windows_fs::names_up_to(&windows_fs::reopen_directory(dir)?, limit)?
            .into_iter()
            .map(|name| {
                proceed()?;
                name.into_string().map_err(|_| not_text())
            })
            .collect()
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

    pub(super) fn stamp(file: &File) -> io::Result<Stamp> {
        Ok(Stamp {
            identity: identity(file)?,
            len: file.metadata()?.len(),
            times: windows_fs::times(file)?,
        })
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
    pub(super) fn open_append(_: &File, _: &str) -> io::Result<File> {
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
    pub(super) fn create_dir(_: &File, _: &str) -> io::Result<()> {
        unsupported()
    }
    pub(super) fn remove_dir(_: &File, _: &str, _: &File) -> io::Result<()> {
        unsupported()
    }
    pub(super) fn names(
        _: &File,
        _: usize,
        _: impl FnMut() -> io::Result<()>,
    ) -> io::Result<Vec<String>> {
        let _ = not_text;
        unsupported()
    }
    pub(super) fn name_limit(_: &File) -> io::Result<usize> {
        unsupported()
    }
    pub(super) fn identity(_: &File) -> io::Result<Identity> {
        unsupported()
    }
    pub(super) fn stamp(_: &File) -> io::Result<Stamp> {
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
    fn a_directory_is_removed_only_when_empty_and_unchanged() {
        let (root, dir) = held();
        dir.create_dir("child").unwrap();
        assert!(dir.create_dir("child").is_err());
        let child = dir.child("child").unwrap().unwrap();
        for name in ["a", "b"] {
            child.create(name).unwrap();
        }
        let mut names = child.names(2, || Ok(())).unwrap();
        names.sort();
        assert_eq!(names, ["a", "b"]);
        assert!(child.names(1, || Ok(())).is_err());
        assert!(child.names(2, || Err(io::Error::other("late"))).is_err());
        assert!(dir.remove_dir("child", &child).is_err());
        for name in names {
            child.remove(&name).unwrap();
        }
        fs::create_dir(root.path().join("other")).unwrap();
        assert!(dir.remove_dir("other", &child).is_err());
        dir.remove_dir("child", &child).unwrap();
        assert_eq!(dir.names(9, || Ok(())).unwrap(), ["other"]);
    }

    #[test]
    fn a_stamp_changes_with_the_file_and_not_with_a_reader() {
        let (root, dir) = held();
        let mut file = dir.create("one").unwrap();
        file.write_all(b"first").unwrap();
        file.sync_all().unwrap();
        let written = stamp(&file).unwrap();
        assert_eq!(written.identity, identity(&file).unwrap());
        assert_eq!(written.len, 5);
        drop(file);
        fs::read(root.path().join("one")).unwrap();
        let mut file = dir.open_append("one").unwrap().unwrap();
        assert_eq!(stamp(&file).unwrap(), written);
        std::thread::sleep(std::time::Duration::from_millis(20));
        file.write_all(b" more").unwrap();
        file.sync_all().unwrap();
        let appended = stamp(&file).unwrap();
        assert_eq!(appended.len, 10);
        drop(file);
        let file = dir.open_file("one").unwrap().unwrap();
        assert_eq!(stamp(&file).unwrap(), appended);
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(root.path().join("one"), b"other text").unwrap();
        let changed = stamp(&file).unwrap();
        assert_eq!(changed.len, 10);
        assert_ne!(changed, appended);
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
