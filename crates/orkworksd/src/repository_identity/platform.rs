//! Native handle-backed directory identity, durable atomic publication, and
//! retained advisory locking primitives (ADR 0080 / #810 Task 1).
//!
//! Supported platforms and local filesystems are explicitly allowlisted after
//! handle-backed qualification. All unverified platforms (including Windows
//! until separately qualified) and unverified/network/pseudo filesystems fail
//! closed with `RepositoryIdentityError::Unsupported` (`identity_unsupported`),
//! never falling back to path-only identity.

use super::{DirectoryObjectIdentity, PathIdentity, RepositoryIdentityError};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(any(target_os = "macos", target_os = "linux"))]
use fs2::FileExt;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::fs::{self, OpenOptions};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::io::Write;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::os::unix::ffi::OsStrExt;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::os::unix::io::AsRawFd;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::time::Instant;

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) const UNIX_MECHANISM_VERSION: u64 = 1;

#[cfg(any(target_os = "macos", target_os = "linux"))]
const LOCK_POLL_INTERVAL: Duration = Duration::from_millis(5);

#[cfg(any(target_os = "linux", test))]
pub(super) const LINUX_EXT4_SUPER_MAGIC: u64 = 0xEF53;

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct OpenedDirectoryIdentity {
    handle: File,
    canonical_path: PathBuf,
    path_identity: PathIdentity,
    object_identity: DirectoryObjectIdentity,
    filesystem_type: String,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    raw_dev: u64,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    raw_ino: u64,
}

#[allow(dead_code)]
impl OpenedDirectoryIdentity {
    pub(crate) fn canonical_path(&self) -> &Path {
        &self.canonical_path
    }

    pub(crate) fn path_identity(&self) -> &PathIdentity {
        &self.path_identity
    }

    pub(crate) fn object_identity(&self) -> &DirectoryObjectIdentity {
        &self.object_identity
    }

    pub(crate) fn filesystem_type(&self) -> &str {
        &self.filesystem_type
    }

    /// Re-verifies that the retained handle is still linked and that the
    /// canonical path still resolves to the exact same opened directory object.
    pub(crate) fn verify_handle_live(&self) -> Result<(), RepositoryIdentityError> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let (handle_dev, handle_ino) = fstat_live_directory(self.handle.as_raw_fd())?;
            if handle_dev != self.raw_dev || handle_ino != self.raw_ino {
                return Err(RepositoryIdentityError::Invalid {
                    reason: "retained directory handle identity changed unexpectedly".into(),
                });
            }
            let current_path_file =
                open_directory_nofollow(&self.canonical_path).map_err(|err| match err {
                    RepositoryIdentityError::Io { source, .. }
                        if source.kind() == std::io::ErrorKind::NotFound =>
                    {
                        RepositoryIdentityError::Invalid {
                            reason: "canonical directory path no longer exists".into(),
                        }
                    }
                    other => other,
                })?;
            let (path_dev, path_ino) = fstat_live_directory(current_path_file.as_raw_fd())?;
            if path_dev != self.raw_dev || path_ino != self.raw_ino {
                return Err(RepositoryIdentityError::Invalid {
                    reason: "canonical directory path no longer resolves to the retained object"
                        .into(),
                });
            }
            Ok(())
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            Err(unsupported_platform())
        }
    }
}

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct RetainedRegistryLock {
    file: File,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    raw_dev: u64,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    raw_ino: u64,
}

#[allow(dead_code)]
impl RetainedRegistryLock {
    /// Acquires an exclusive advisory lock on a retained lock file inode within
    /// `timeout`. The lock file is never unlinked on release and locks are
    /// never broken by age.
    pub(crate) fn acquire(
        lock_path: &Path,
        timeout: Duration,
    ) -> Result<Self, RepositoryIdentityError> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let (parent, file_name) = split_validated_parent_and_name(lock_path, "registry lock")?;
            // Ensure the lock file resides on a qualified local filesystem and
            // bind all operations to the verified canonical parent directory.
            let parent_identity = open_directory_identity(parent)?;
            let canonical_lock_path = parent_identity.canonical_path().join(file_name);

            let file = OpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
                .open(&canonical_lock_path)
                .map_err(|source| map_lock_open_error("open_registry_lock", source))?;

            let stat_pre = fstat_raw(file.as_raw_fd())?;
            if (stat_pre.st_mode & libc::S_IFMT) != libc::S_IFREG {
                return Err(RepositoryIdentityError::Invalid {
                    reason: "registry lock path must be a regular file".into(),
                });
            }
            if stat_pre.st_dev as u64 != parent_identity.raw_dev {
                return Err(RepositoryIdentityError::Invalid {
                    reason: "registry lock file does not reside on the qualified parent device"
                        .into(),
                });
            }

            let deadline = Instant::now() + timeout;
            loop {
                match file.try_lock_exclusive() {
                    Ok(()) => {
                        parent_identity.verify_handle_live()?;
                        let stat_locked = fstat_raw(file.as_raw_fd())?;
                        if stat_locked.st_nlink == 0
                            || stat_locked.st_dev as u64 != parent_identity.raw_dev
                        {
                            return Err(RepositoryIdentityError::Invalid {
                                reason: "retained registry lock inode was unlinked or drifted"
                                    .into(),
                            });
                        }
                        let path_check = OpenOptions::new()
                            .read(true)
                            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
                            .open(&canonical_lock_path)
                            .map_err(|source| {
                                if source.kind() == std::io::ErrorKind::NotFound {
                                    RepositoryIdentityError::Invalid {
                                        reason:
                                            "registry lock path was unlinked before lock confirmation"
                                                .into(),
                                    }
                                } else {
                                    map_lock_open_error("verify_registry_lock_path", source)
                                }
                            })?;
                        let stat_path = fstat_raw(path_check.as_raw_fd())?;
                        if stat_path.st_dev != stat_locked.st_dev
                            || stat_path.st_ino != stat_locked.st_ino
                        {
                            return Err(RepositoryIdentityError::Invalid {
                                reason: "registry lock path was replaced before lock confirmation"
                                    .into(),
                            });
                        }
                        return Ok(Self {
                            file,
                            raw_dev: stat_locked.st_dev as u64,
                            raw_ino: stat_locked.st_ino as u64,
                        });
                    }
                    Err(err) if is_lock_would_block(&err) => {
                        let now = Instant::now();
                        if now >= deadline {
                            return Err(RepositoryIdentityError::LockTimeout { timeout });
                        }
                        let remaining = deadline.saturating_duration_since(now);
                        std::thread::sleep(remaining.min(LOCK_POLL_INTERVAL));
                    }
                    Err(source) => {
                        return Err(RepositoryIdentityError::Io {
                            operation: "lock_registry_file",
                            source,
                        });
                    }
                }
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = (lock_path, timeout);
            Err(unsupported_platform())
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn device_and_inode(&self) -> (u64, u64) {
        (self.raw_dev, self.raw_ino)
    }
}

/// Opens `path` as a directory handle and captures its canonical handle-backed
/// path and native directory-object identity on qualified platforms/filesystems.
#[allow(dead_code)]
pub(crate) fn open_directory_identity(
    path: &Path,
) -> Result<OpenedDirectoryIdentity, RepositoryIdentityError> {
    if path.as_os_str().is_empty() {
        return Err(RepositoryIdentityError::Invalid {
            reason: "directory path must not be empty".into(),
        });
    }

    #[cfg(target_os = "macos")]
    {
        open_directory_identity_macos(path)
    }
    #[cfg(target_os = "linux")]
    {
        open_directory_identity_linux(path)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Err(unsupported_platform())
    }
}

/// Publishes `bytes` atomically and durably to `target_path` on qualified
/// platforms/filesystems (temp file write + `sync_all` + atomic `rename` +
/// verified parent directory handle `sync_all`).
#[allow(dead_code)]
pub(crate) fn publish_registry_bytes(
    target_path: &Path,
    bytes: &[u8],
) -> Result<(), RepositoryIdentityError> {
    publish_registry_bytes_internal(target_path, bytes, || Ok(()), || Ok(()))
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
pub(super) fn publish_registry_bytes_with_hooks<F1, F2>(
    target_path: &Path,
    bytes: &[u8],
    before_rename: F1,
    after_rename: F2,
) -> Result<(), RepositoryIdentityError>
where
    F1: FnOnce() -> Result<(), RepositoryIdentityError>,
    F2: FnOnce() -> Result<(), RepositoryIdentityError>,
{
    publish_registry_bytes_internal(target_path, bytes, before_rename, after_rename)
}

#[allow(dead_code)]
fn publish_registry_bytes_internal<F1, F2>(
    target_path: &Path,
    bytes: &[u8],
    before_rename: F1,
    after_rename: F2,
) -> Result<(), RepositoryIdentityError>
where
    F1: FnOnce() -> Result<(), RepositoryIdentityError>,
    F2: FnOnce() -> Result<(), RepositoryIdentityError>,
{
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let (parent, file_name) = split_validated_parent_and_name(target_path, "registry target")?;

        // Fail closed if the target directory is not on a qualified local filesystem,
        // and bind staging/rename/directory-sync to the verified canonical parent handle.
        let parent_identity = open_directory_identity(parent)?;
        let canonical_parent = parent_identity.canonical_path();
        let canonical_target = canonical_parent.join(file_name);

        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|err| RepositoryIdentityError::Io {
            operation: "generate_temp_suffix",
            source: std::io::Error::other(err.to_string()),
        })?;
        let temp_name = format!(".{file_name}.{}.tmp", hex::encode(random));
        let temp_path = canonical_parent.join(temp_name);

        let mut temp_file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&temp_path)
            .map_err(|source| RepositoryIdentityError::Io {
                operation: "create_temp_registry",
                source,
            })?;

        let write_result = (|| -> Result<(), RepositoryIdentityError> {
            temp_file
                .write_all(bytes)
                .map_err(|source| RepositoryIdentityError::Io {
                    operation: "write_temp_registry",
                    source,
                })?;
            temp_file
                .sync_all()
                .map_err(|source| RepositoryIdentityError::Io {
                    operation: "sync_temp_registry",
                    source,
                })?;
            Ok(())
        })();
        drop(temp_file);

        if let Err(err) = write_result {
            let _ = fs::remove_file(&temp_path);
            return Err(err);
        }

        if let Err(err) = parent_identity.verify_handle_live() {
            let _ = fs::remove_file(&temp_path);
            return Err(err);
        }

        if let Err(err) = before_rename() {
            let _ = fs::remove_file(&temp_path);
            return Err(err);
        }

        if let Err(source) = fs::rename(&temp_path, &canonical_target) {
            let _ = fs::remove_file(&temp_path);
            return Err(RepositoryIdentityError::Io {
                operation: "rename_registry",
                source,
            });
        }

        parent_identity
            .handle
            .sync_all()
            .map_err(|source| RepositoryIdentityError::Io {
                operation: "sync_registry_directory",
                source,
            })?;

        after_rename()?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (target_path, bytes, before_rename, after_rename);
        Err(unsupported_platform())
    }
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn validate_macos_filesystem(
    flags: u32,
    fstype_name: &str,
) -> Result<&'static str, RepositoryIdentityError> {
    #[cfg(target_os = "macos")]
    const MNT_LOCAL_FLAG: u32 = libc::MNT_LOCAL as u32;
    #[cfg(not(target_os = "macos"))]
    const MNT_LOCAL_FLAG: u32 = 0x0000_1000;

    if (flags & MNT_LOCAL_FLAG) == 0 {
        return Err(RepositoryIdentityError::Unsupported {
            reason: format!(
                "macOS filesystem '{fstype_name}' is not marked MNT_LOCAL (flags=0x{flags:x})"
            ),
        });
    }
    match fstype_name {
        "apfs" => Ok("apfs"),
        other => Err(RepositoryIdentityError::Unsupported {
            reason: format!(
                "macOS local filesystem '{other}' is not qualified for stable directory object identity"
            ),
        }),
    }
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn validate_linux_filesystem(
    fs_magic: u64,
    mount_fstype: Option<&str>,
) -> Result<&'static str, RepositoryIdentityError> {
    match (fs_magic, mount_fstype) {
        (LINUX_EXT4_SUPER_MAGIC, Some("ext4")) => Ok("ext4"),
        (LINUX_EXT4_SUPER_MAGIC, Some(other)) => Err(RepositoryIdentityError::Unsupported {
            reason: format!(
                "Linux filesystem '{other}' shares magic 0x{fs_magic:x} with ext4 and is not qualified"
            ),
        }),
        (LINUX_EXT4_SUPER_MAGIC, None) => Err(RepositoryIdentityError::Unsupported {
            reason: format!(
                "Linux filesystem magic 0x{fs_magic:x} could not be confirmed as ext4 via mountinfo"
            ),
        }),
        (other, _) => Err(RepositoryIdentityError::Unsupported {
            reason: format!(
                "Linux filesystem magic 0x{other:x} is not qualified for durable directory object identity"
            ),
        }),
    }
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn parse_fdinfo_mount_id(fdinfo: &str) -> Option<u64> {
    let mut found = None;
    for line in fdinfo.lines() {
        if let Some(rest) = line.strip_prefix("mnt_id:") {
            let parsed = rest.trim().parse::<u64>().ok()?;
            if found.is_some() {
                return None;
            }
            found = Some(parsed);
        }
    }
    found
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn parse_mountinfo_fstype(
    mountinfo: &str,
    expected_mount_id: u64,
    expected_major_minor: (u32, u32),
) -> Option<&str> {
    let expected_dev = format!("{}:{}", expected_major_minor.0, expected_major_minor.1);
    let mut matched = None;
    for line in mountinfo.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let mut left_fields = left.split_ascii_whitespace();
        let Some(mount_id) = left_fields.next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        let Some(_parent_id) = left_fields.next() else {
            continue;
        };
        let Some(major_minor) = left_fields.next() else {
            continue;
        };
        if mount_id == expected_mount_id && major_minor == expected_dev {
            let fstype = right.split_ascii_whitespace().next()?;
            if matched.is_some() {
                return None;
            }
            matched = Some(fstype);
        }
    }
    matched
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn unsupported_platform() -> RepositoryIdentityError {
    RepositoryIdentityError::Unsupported {
        reason: "repository identity native handle and durable publication primitives are not yet qualified on this platform".into(),
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn split_validated_parent_and_name<'a>(
    path: &'a Path,
    label: &str,
) -> Result<(&'a Path, &'a str), RepositoryIdentityError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| RepositoryIdentityError::Invalid {
            reason: format!("{label} path must have a parent directory"),
        })?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| {
            !name.is_empty()
                && *name != "."
                && *name != ".."
                && !name.contains('/')
                && !name.contains('\0')
        })
        .ok_or_else(|| RepositoryIdentityError::Invalid {
            reason: format!("{label} path must have a valid file name"),
        })?;
    Ok((parent, file_name))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn is_lock_would_block(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::WouldBlock
        || matches!(
            err.raw_os_error(),
            Some(code) if code == libc::EWOULDBLOCK || code == libc::EAGAIN
        )
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn open_directory_follow(path: &Path) -> Result<File, RepositoryIdentityError> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(path)
        .map_err(|source| map_directory_open_error("open_directory", source, false))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn open_directory_nofollow(path: &Path) -> Result<File, RepositoryIdentityError> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(|source| map_directory_open_error("reopen_canonical_directory", source, true))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn map_lock_open_error(operation: &'static str, source: std::io::Error) -> RepositoryIdentityError {
    if source.raw_os_error() == Some(libc::ELOOP) {
        return RepositoryIdentityError::Invalid {
            reason: "registry lock path must not be a symbolic link".into(),
        };
    }
    RepositoryIdentityError::Io { operation, source }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn map_directory_open_error(
    operation: &'static str,
    source: std::io::Error,
    nofollow: bool,
) -> RepositoryIdentityError {
    if source.raw_os_error() == Some(libc::ENOTDIR) {
        return RepositoryIdentityError::Invalid {
            reason: "target path is not a directory".into(),
        };
    }
    if nofollow && source.raw_os_error() == Some(libc::ELOOP) {
        return RepositoryIdentityError::Invalid {
            reason: "canonical directory path was replaced by a symbolic link".into(),
        };
    }
    RepositoryIdentityError::Io { operation, source }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn fstat_raw(fd: std::os::unix::io::RawFd) -> Result<libc::stat, RepositoryIdentityError> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: `fd` is a valid open descriptor owned by the caller and `stat`
    // points to properly aligned writable memory for `libc::stat`.
    let rc = unsafe { libc::fstat(fd, stat.as_mut_ptr()) };
    if rc != 0 {
        return Err(RepositoryIdentityError::Io {
            operation: "fstat",
            source: std::io::Error::last_os_error(),
        });
    }
    // SAFETY: `fstat` succeeded and initialized `stat`.
    Ok(unsafe { stat.assume_init() })
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn fstat_live_directory(
    fd: std::os::unix::io::RawFd,
) -> Result<(u64, u64), RepositoryIdentityError> {
    let stat = fstat_raw(fd)?;
    if (stat.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(RepositoryIdentityError::Invalid {
            reason: "opened handle is not a directory".into(),
        });
    }
    if stat.st_nlink == 0 {
        return Err(RepositoryIdentityError::Invalid {
            reason: "opened directory handle has been unlinked".into(),
        });
    }
    Ok((stat.st_dev as u64, stat.st_ino as u64))
}

#[cfg(target_os = "macos")]
fn open_directory_identity_macos(
    path: &Path,
) -> Result<OpenedDirectoryIdentity, RepositoryIdentityError> {
    let file = open_directory_follow(path)?;
    let fd = file.as_raw_fd();
    let (raw_dev, raw_ino) = fstat_live_directory(fd)?;

    let mut statfs_buf = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `fd` is a valid open directory descriptor and `statfs_buf` is
    // aligned writable memory for `libc::statfs`.
    let rc = unsafe { libc::fstatfs(fd, statfs_buf.as_mut_ptr()) };
    if rc != 0 {
        return Err(RepositoryIdentityError::Io {
            operation: "fstatfs",
            source: std::io::Error::last_os_error(),
        });
    }
    // SAFETY: `fstatfs` succeeded and initialized `statfs_buf`.
    let statfs_buf = unsafe { statfs_buf.assume_init() };
    let fstype_len = statfs_buf
        .f_fstypename
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(statfs_buf.f_fstypename.len());
    let fstype_bytes: Vec<u8> = statfs_buf.f_fstypename[..fstype_len]
        .iter()
        .map(|&b| b as u8)
        .collect();
    let fstype_str = std::str::from_utf8(&fstype_bytes).unwrap_or("non-utf8");
    let qualified_fs = validate_macos_filesystem(statfs_buf.f_flags, fstype_str)?;

    let mut path_buf = [0u8; libc::PATH_MAX as usize];
    // SAFETY: `fd` is an open file descriptor and `path_buf` has `PATH_MAX`
    // bytes as required by macOS `fcntl(F_GETPATH)`.
    let getpath_rc = unsafe { libc::fcntl(fd, libc::F_GETPATH, path_buf.as_mut_ptr()) };
    if getpath_rc == -1 {
        return Err(RepositoryIdentityError::Io {
            operation: "fcntl_f_getpath",
            source: std::io::Error::last_os_error(),
        });
    }
    let path_len = path_buf.iter().position(|&byte| byte == 0).ok_or_else(|| {
        RepositoryIdentityError::Invalid {
            reason: "F_GETPATH returned unterminated buffer".into(),
        }
    })?;
    let canonical_bytes = &path_buf[..path_len];
    let path_identity = PathIdentity::from_unix_bytes(canonical_bytes)?;
    let canonical_path = PathBuf::from(std::ffi::OsStr::from_bytes(canonical_bytes));

    // Confirm the handle-derived canonical path resolves without symlinks back
    // to the exact same directory object.
    let verified = open_directory_nofollow(&canonical_path)?;
    let (v_dev, v_ino) = fstat_live_directory(verified.as_raw_fd())?;
    if v_dev != raw_dev || v_ino != raw_ino {
        return Err(RepositoryIdentityError::Invalid {
            reason: "canonical directory path changed during handle verification".into(),
        });
    }

    let object_identity = DirectoryObjectIdentity::new(
        "unix",
        UNIX_MECHANISM_VERSION,
        raw_dev.to_string(),
        raw_ino.to_string(),
    )?;

    Ok(OpenedDirectoryIdentity {
        handle: file,
        canonical_path,
        path_identity,
        object_identity,
        filesystem_type: qualified_fs.to_string(),
        raw_dev,
        raw_ino,
    })
}

#[cfg(target_os = "linux")]
fn open_directory_identity_linux(
    path: &Path,
) -> Result<OpenedDirectoryIdentity, RepositoryIdentityError> {
    let file = open_directory_follow(path)?;
    let fd = file.as_raw_fd();
    let stat = fstat_raw(fd)?;
    if (stat.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(RepositoryIdentityError::Invalid {
            reason: "opened handle is not a directory".into(),
        });
    }
    if stat.st_nlink == 0 {
        return Err(RepositoryIdentityError::Invalid {
            reason: "opened directory handle has been unlinked".into(),
        });
    }
    let raw_dev = stat.st_dev as u64;
    let raw_ino = stat.st_ino as u64;

    let mut statfs_buf = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `fd` is a valid open directory descriptor and `statfs_buf` is
    // aligned writable memory for `libc::statfs`.
    let rc = unsafe { libc::fstatfs(fd, statfs_buf.as_mut_ptr()) };
    if rc != 0 {
        return Err(RepositoryIdentityError::Io {
            operation: "fstatfs",
            source: std::io::Error::last_os_error(),
        });
    }
    // SAFETY: `fstatfs` succeeded and initialized `statfs_buf`.
    let statfs_buf = unsafe { statfs_buf.assume_init() };
    let normalized_magic = u64::from(statfs_buf.f_type as u32);
    let fdinfo = fs::read_to_string(format!("/proc/self/fdinfo/{fd}")).map_err(|source| {
        RepositoryIdentityError::Io {
            operation: "read_proc_fdinfo",
            source,
        }
    })?;
    let mountinfo = fs::read_to_string("/proc/self/mountinfo").map_err(|source| {
        RepositoryIdentityError::Io {
            operation: "read_proc_mountinfo",
            source,
        }
    })?;
    let major_minor = (
        libc::major(stat.st_dev) as u32,
        libc::minor(stat.st_dev) as u32,
    );
    let mount_fstype = parse_fdinfo_mount_id(&fdinfo)
        .and_then(|mount_id| parse_mountinfo_fstype(&mountinfo, mount_id, major_minor));
    let qualified_fs = validate_linux_filesystem(normalized_magic, mount_fstype)?;

    let proc_link = PathBuf::from(format!("/proc/self/fd/{fd}"));
    let resolved = fs::read_link(&proc_link).map_err(|source| RepositoryIdentityError::Io {
        operation: "readlink_proc_fd",
        source,
    })?;
    let canonical_bytes = resolved.as_os_str().as_bytes();
    let path_identity = PathIdentity::from_unix_bytes(canonical_bytes)?;

    // Re-open without following symlinks and require an exact device/inode
    // match; this rejects unlinked `(deleted)` paths and races.
    let verified = open_directory_nofollow(&resolved)?;
    let (v_dev, v_ino) = fstat_live_directory(verified.as_raw_fd())?;
    if v_dev != raw_dev || v_ino != raw_ino {
        return Err(RepositoryIdentityError::Invalid {
            reason: "canonical directory path changed or unlinked during handle verification"
                .into(),
        });
    }

    let object_identity = DirectoryObjectIdentity::new(
        "unix",
        UNIX_MECHANISM_VERSION,
        raw_dev.to_string(),
        raw_ino.to_string(),
    )?;

    Ok(OpenedDirectoryIdentity {
        handle: file,
        canonical_path: resolved,
        path_identity,
        object_identity,
        filesystem_type: qualified_fs.to_string(),
        raw_dev,
        raw_ino,
    })
}

#[cfg(test)]
#[path = "platform_tests.rs"]
pub(super) mod tests;

#[cfg(all(test, target_os = "windows", target_arch = "x86_64"))]
#[path = "platform_windows_tests.rs"]
mod windows_tests;
