//! Dormant native writer for an explicitly authorized capture export.
//! Only owner-private directories on local, ownership-enforcing APFS are
//! supported. This does not establish desktop transport or activation authority.
use std::{
    ffi::{c_void, CString},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    mem::MaybeUninit,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
};

const ACL_TYPE_EXTENDED: libc::c_int = 0x100; // Darwin sys/acl.h

extern "C" {
    fn acl_get_fd_np(fd: libc::c_int, acl_type: libc::c_int) -> *mut c_void;
    fn acl_free(acl: *mut c_void) -> libc::c_int;
}

fn unavailable() -> io::Error {
    io::Error::other("Private capture destination unavailable")
}

/// Do not remove or reinterpret ACL entries: even deny-only ACLs are refused.
/// On APFS an absent extended ACL is reported as ENOENT. Any other failure
/// (including filesystems unable to report ACLs) is not evidence of privacy.
fn no_extended_acl(file: &File) -> io::Result<()> {
    // SAFETY: the file retains a live descriptor for the whole call.
    let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        return if io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT) {
            Ok(())
        } else {
            Err(unavailable())
        };
    }
    // SAFETY: this non-null ACL was allocated by acl_get_fd_np and is freed once.
    unsafe { acl_free(acl) };
    Err(unavailable())
}

fn supported_mount(directory: &File) -> io::Result<()> {
    let mut stat = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: the directory retains its FD; stat is writable, aligned storage.
    if unsafe { libc::fstatfs(directory.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return Err(unavailable());
    }
    // SAFETY: a successful fstatfs initializes the output.
    let stat = unsafe { stat.assume_init() };
    if stat.f_flags & libc::MNT_LOCAL as u32 == 0
        || stat.f_flags & libc::MNT_IGNORE_OWNERSHIP as u32 != 0
        || !stat.f_fstypename.map(|c| c as u8).starts_with(b"apfs\0")
    {
        return Err(unavailable());
    }
    Ok(())
}

fn private(file: &File, directory: bool) -> io::Result<fs::Metadata> {
    let metadata = file.metadata()?;
    let (mode, valid_type) = if directory {
        (0o700, metadata.is_dir())
    } else {
        (0o600, metadata.is_file() && metadata.nlink() == 1)
    };
    // SAFETY: geteuid has no pointer arguments or preconditions.
    if metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o7777 != mode
        || !valid_type
    {
        return Err(unavailable());
    }
    no_extended_acl(file)?;
    Ok(metadata)
}

fn identity(metadata: &fs::Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

/// Lookup only a single basename relative to the retained directory, never
/// follow a dangling symlink or accept arbitrary caller path components.
fn entry(directory: &File, name: &CString) -> io::Result<Option<(u64, u64)>> {
    let mut stat = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: live directory FD, NUL-terminated basename and valid output storage.
    if unsafe {
        libc::fstatat(
            directory.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return if io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT) {
            Ok(None)
        } else {
            Err(unavailable())
        };
    }
    // SAFETY: successful fstatat initialized the output.
    let stat = unsafe { stat.assume_init() };
    Ok(Some((stat.st_dev as u64, stat.st_ino as u64)))
}

/// An empty, private staging file and its retained destination directory.
/// Preparation can fail before capture consumption; dropping it cancels the
/// staged write. No packet or filesystem path is sent to a provider.
pub(crate) struct PreparedExport {
    parent: PathBuf,
    directory: File,
    target: CString,
    stage: CString,
    file: File,
    published: bool,
}

impl PreparedExport {
    pub(crate) fn prepare(target: &Path) -> io::Result<Self> {
        let parent = target
            .parent()
            .filter(|_| target.is_absolute())
            .ok_or_else(unavailable)?;
        let name = target.file_name().ok_or_else(unavailable)?;
        // Path::file_name normalizes trailing slash and dot components. Reject
        // those rather than silently selecting a different destination.
        if target.as_os_str().as_bytes().rsplit(|&b| b == b'/').next() != Some(name.as_bytes()) {
            return Err(unavailable());
        }
        let target = CString::new(name.as_bytes()).map_err(|_| unavailable())?;
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(parent)?;
        supported_mount(&directory)?;
        private(&directory, true)?;
        if entry(&directory, &target)?.is_some() {
            return Err(unavailable());
        }
        let stage = CString::new(format!(".orkworks-capture-{}.tmp", uuid::Uuid::new_v4()))
            .map_err(|_| unavailable())?;
        if stage == target {
            return Err(unavailable());
        }
        // SAFETY: live directory FD and single NUL-terminated basename. The
        // exclusive create opens an empty regular file, not an existing entry.
        let fd = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                stage.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::c_int,
            )
        };
        if fd < 0 {
            return Err(unavailable());
        }
        // SAFETY: successful exclusive open returned a new owned descriptor.
        let file = unsafe { File::from_raw_fd(fd) };
        let prepared = Self {
            parent: parent.to_owned(),
            directory,
            target,
            stage,
            file,
            published: false,
        };
        prepared.verify(0)?;
        Ok(prepared)
    }

    fn verify(&self, expected_len: u64) -> io::Result<()> {
        supported_mount(&self.directory)?;
        let directory = private(&self.directory, true)?;
        let current = fs::symlink_metadata(&self.parent)?;
        if !current.is_dir() || identity(&directory) != identity(&current) {
            return Err(unavailable());
        }
        let file = private(&self.file, false)?;
        if file.len() != expected_len
            || entry(&self.directory, &self.stage)? != Some(identity(&file))
        {
            return Err(unavailable());
        }
        Ok(())
    }

    /// Write exact bounded bytes only after preflight; authorize synchronously
    /// at the last local boundary before the final identity check and atomic
    /// no-replace publication. The caller is responsible for the separate
    /// one-shot packet consumption. This is not isolation from another
    /// process with the owner's own account privileges.
    pub(crate) fn publish(
        mut self,
        bytes: &[u8],
        authorize: impl FnOnce() -> bool,
    ) -> io::Result<()> {
        if bytes.is_empty() || bytes.len() > super::MAX_PACKET_BYTES {
            return Err(unavailable());
        }
        self.verify(0)?;
        if entry(&self.directory, &self.target)?.is_some() {
            return Err(unavailable());
        }
        self.file.write_all(bytes)?;
        self.file.sync_all()?;
        self.verify(bytes.len() as u64)?;
        if !authorize() {
            return Err(unavailable());
        }
        // Authorization can involve caller work. Reject observable stage
        // or directory changes during that decision before attempting rename.
        self.verify(bytes.len() as u64)?;
        // SAFETY: both names are single NUL-terminated basenames under the
        // same retained private directory. RENAME_EXCL refuses every occupied
        // destination atomically, including symlinks; there is no fallback.
        if unsafe {
            libc::renameatx_np(
                self.directory.as_raw_fd(),
                self.stage.as_ptr(),
                self.directory.as_raw_fd(),
                self.target.as_ptr(),
                libc::RENAME_EXCL,
            )
        } != 0
        {
            return Err(unavailable());
        }
        self.published = true;
        Ok(())
    }
}

impl Drop for PreparedExport {
    fn drop(&mut self) {
        if self.published {
            return;
        }
        // Best effort truncate the exact open staging inode even if a later
        // permission change prevents unlinking it. Not secure erasure; sudden
        // process/power loss is outside this destructor's guarantee.
        let _ = self.file.set_len(0);
        if let Ok(metadata) = self.file.metadata() {
            if entry(&self.directory, &self.stage).ok().flatten() == Some(identity(&metadata)) {
                // SAFETY: live directory FD and the original staging basename.
                unsafe { libc::unlinkat(self.directory.as_raw_fd(), self.stage.as_ptr(), 0) };
            }
        }
    }
}

#[cfg(test)]
mod tests;
