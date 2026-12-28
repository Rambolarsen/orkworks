use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

#[cfg(all(windows, target_arch = "x86_64"))]
mod cleanup_namespace;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use cleanup_namespace::{
    pin_metadata_root, pin_sessions_for_create, pin_windows_directory_path, CleanupNamespace,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DirectoryIdentity {
    #[cfg(unix)]
    Unix { device: u64, inode: u64 },
    #[cfg(any(windows, test))]
    Windows { volume: u32, file_index: u64 },
    #[cfg(not(any(unix, windows)))]
    Unsupported,
}

/// Canonical path plus native directory identity captured for one open
/// attempt. Keeping the handle open lets the caller revalidate the same
/// directory object after an Electron-side path check and retain that actual
/// adopted object for later privacy qualification.
#[derive(Debug)]
pub(crate) struct WorkspaceIdentity {
    requested_path: PathBuf,
    canonical_path: PathBuf,
    directory_identity: DirectoryIdentity,
    _directory: File,
}

impl WorkspaceIdentity {
    pub(crate) fn resolve(path: &Path) -> io::Result<Self> {
        let canonical_path = std::fs::canonicalize(path)?;
        let directory = open_directory(&canonical_path)?;
        let metadata = directory.metadata()?;
        if !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "workspace identity is not a directory",
            ));
        }
        Ok(Self {
            requested_path: path.to_path_buf(),
            canonical_path,
            directory_identity: native_directory_identity(&directory, &metadata)?,
            _directory: directory,
        })
    }

    pub(crate) fn canonical_path(&self) -> &Path {
        &self.canonical_path
    }

    pub(crate) fn directory_stamp(&self) -> io::Result<crate::held_dir::Stamp> {
        crate::held_dir::stamp(&self._directory)
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(crate) fn directory(&self) -> &File {
        &self._directory
    }

    /// Stable privacy binding: path, platform object identity and directory
    /// creation time. If birth time is unavailable, do not reuse a grant.
    pub(crate) fn privacy_fingerprint(&self) -> io::Result<String> {
        self.revalidate()?;
        let created = self
            ._directory
            .metadata()?
            .created()?
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(io::Error::other)?;
        let mut hash = Sha256::new();
        hash.update(b"orkworks-privacy-workspace-v1\0");
        let path = self.canonical_path.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "Workspace identity is not UTF-8",
            )
        })?;
        hash.update(path.as_bytes());
        hash.update([0]);
        match self.directory_identity {
            #[cfg(unix)]
            DirectoryIdentity::Unix { device, inode } => {
                hash.update(b"unix");
                hash.update(device.to_le_bytes());
                hash.update(inode.to_le_bytes());
            }
            #[cfg(any(windows, test))]
            DirectoryIdentity::Windows { volume, file_index } => {
                hash.update(b"windows");
                hash.update(volume.to_le_bytes());
                hash.update(file_index.to_le_bytes());
            }
            #[cfg(not(any(unix, windows)))]
            DirectoryIdentity::Unsupported => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Workspace identity unavailable",
                ));
            }
        }
        hash.update(created.as_secs().to_le_bytes());
        hash.update(created.subsec_nanos().to_le_bytes());
        Ok(hex::encode(hash.finalize()))
    }

    pub(crate) fn revalidate(&self) -> io::Result<()> {
        let retained_metadata = self._directory.metadata()?;
        if !retained_metadata.is_dir()
            || native_directory_identity(&self._directory, &retained_metadata)?
                != self.directory_identity
        {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "retained workspace directory changed",
            ));
        }
        let current = Self::resolve(&self.requested_path)?;
        if current == *self {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                "workspace path now resolves to a different directory",
            ))
        }
    }
}

impl PartialEq for WorkspaceIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.canonical_path == other.canonical_path
            && self.directory_identity == other.directory_identity
    }
}

impl Eq for WorkspaceIdentity {}

#[cfg(windows)]
fn open_directory(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

#[cfg(not(windows))]
fn open_directory(path: &Path) -> io::Result<File> {
    File::open(path)
}

fn native_directory_identity(
    directory: &File,
    metadata: &std::fs::Metadata,
) -> io::Result<DirectoryIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = directory;
        return Ok(DirectoryIdentity::Unix {
            device: metadata.dev(),
            inode: metadata.ino(),
        });
    }
    #[cfg(windows)]
    {
        let _ = metadata;
        let information = windows_file_information(directory)?;
        let file_index =
            (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow);
        return windows_directory_identity(
            Some(information.dwVolumeSerialNumber),
            Some(file_index),
        );
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = metadata;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "native workspace identity is unavailable",
        ))
    }
}

#[cfg(windows)]
fn windows_file_information(
    file: &File,
) -> io::Result<windows_sys::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the file handle is live and the structure is writable for the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut information) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(information)
}

#[cfg(any(windows, test))]
fn windows_directory_identity(
    volume: Option<u32>,
    file_index: Option<u64>,
) -> io::Result<DirectoryIdentity> {
    Ok(DirectoryIdentity::Windows {
        volume: require_identity_part(volume, "workspace volume identity is unavailable")?,
        file_index: require_identity_part(file_index, "workspace file identity is unavailable")?,
    })
}

#[cfg(any(windows, test))]
fn require_identity_part<T>(value: Option<T>, message: &'static str) -> io::Result<T> {
    value.ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, message))
}

/// Validates that `path` refers to a singly linked, regular, non-symlink/non-reparse file.
pub(crate) fn ensure_single_link_regular_file(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(path)?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "path is not a regular non-symlink file",
            ));
        }
        if meta.nlink() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "path has multiple hard links",
            ));
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let info = windows_file_information(&file)?;
        if info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "path is not an ordinary non-reparse file",
            ));
        }
        if info.nNumberOfLinks != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "path has multiple hard links",
            ));
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "single-link file ownership validation is unsupported on this platform",
        ))
    }
}

/// Exclusive OS-level ownership of one workspace's metadata directory.
///
/// The lock file is intentionally retained on disk. File existence is not the
/// ownership signal; the advisory lock held by this open file is. That means a
/// crashed sidecar cannot leave a stale PID marker blocking the next owner.
pub(crate) struct WorkspaceLease {
    file: File,
    #[cfg(any(unix, windows))]
    cleanup_directory: Option<DirectoryIdentity>,
}

impl WorkspaceLease {
    /// Read-only, blocking validation of a captured directory against the exact
    /// workspace directory identity and advisory-lock inode. A copied path or
    /// hardlinked lock alone is not lease identity.
    #[cfg(unix)]
    pub(crate) fn validate_directory(&self, directory: &File) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::MetadataExt;
        let dir_meta = directory.metadata()?;
        if !dir_meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "workspace directory handle is not a directory",
            ));
        }
        let dir_identity = native_directory_identity(directory, &dir_meta)?;
        if self.cleanup_directory != Some(dir_identity) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "workspace directory does not match captured lease",
            ));
        }
        let expected = self.file.metadata()?;
        let name = std::ffi::CString::new(".sidecar.lock").unwrap();
        let mut found = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: live directory FD, fixed C basename, valid output pointer.
        // Observe the entry itself, never a symlink to the original lock.
        if unsafe {
            libc::fstatat(
                directory.as_raw_fd(),
                name.as_ptr(),
                found.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful fstatat initialized the complete stat structure.
        let found = unsafe { found.assume_init() };
        if expected.nlink() != 1
            || (found.st_nlink as u64) != 1
            || expected.dev() != found.st_dev as u64
            || expected.ino() != found.st_ino as u64
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "workspace directory does not match captured lease",
            ));
        }
        Ok(())
    }
    #[cfg(not(unix))]
    pub(crate) fn validate_directory(&self, directory: &File) -> io::Result<()> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            use crate::windows_fs;
            use windows_sys::Win32::Storage::FileSystem::{FILE_READ_ATTRIBUTES, SYNCHRONIZE};
            windows_fs::verify_kind(directory, true)?;
            let found = native_directory_identity(directory, &directory.metadata()?)?;
            // Refuses a link and a file with a second name.
            let lock = windows_fs::child(
                directory,
                std::ffi::OsStr::new(".sidecar.lock"),
                false,
                FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                None,
            )?;
            if self.cleanup_directory != Some(found)
                || windows_fs::file_identity(&lock)? != windows_fs::file_identity(&self.file)?
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "workspace directory does not match captured lease",
                ));
            }
            Ok(())
        }
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        {
            let _ = directory;
            Err(io::ErrorKind::Unsupported.into())
        }
    }

    /// Cross-platform validation that `root` matches the exact directory and
    /// `.sidecar.lock` identity owned by this lease.
    pub(crate) fn validate_root_directory(&self, root: &Path) -> io::Result<()> {
        #[cfg(unix)]
        {
            let dir = File::open(root)?;
            self.validate_directory(&dir)
        }
        #[cfg(windows)]
        {
            self.pin_cleanup_lock(root).map(|_| ())
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = root;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "workspace lease validation is unsupported on this platform",
            ))
        }
    }

    #[cfg(windows)]
    fn pin_cleanup_lock(&self, root: &Path) -> io::Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        };

        let current_root = WorkspaceIdentity::resolve(root)?;
        if self.cleanup_directory != Some(current_root.directory_identity) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "cleanup metadata directory does not match the active workspace lease",
            ));
        }
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(root.join(".sidecar.lock"))?;
        let actual = windows_file_information(&lock)?;
        let expected = windows_file_information(&self.file)?;
        if actual.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || actual.nNumberOfLinks != 1
            || expected.nNumberOfLinks != 1
            || (
                actual.dwVolumeSerialNumber,
                actual.nFileIndexHigh,
                actual.nFileIndexLow,
            ) != (
                expected.dwVolumeSerialNumber,
                expected.nFileIndexHigh,
                expected.nFileIndexLow,
            )
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "cleanup metadata directory does not match the active workspace lease",
            ));
        }
        Ok(lock)
    }

    pub(crate) fn acquire(global_dir: &std::path::Path) -> io::Result<Self> {
        std::fs::create_dir_all(global_dir)?;
        #[cfg(any(unix, windows))]
        let captured = WorkspaceIdentity::resolve(global_dir).ok();
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(global_dir.join(".sidecar.lock"))?;
        file.try_lock_exclusive().map_err(|error| {
            // fs2 reports native contention, which is not WouldBlock on every OS.
            let contention = fs2::lock_contended_error().raw_os_error();
            if error.kind() != io::ErrorKind::WouldBlock
                && contention.is_some()
                && error.raw_os_error() == contention
            {
                io::Error::new(io::ErrorKind::WouldBlock, error)
            } else {
                error
            }
        })?;
        Ok(Self {
            file,
            #[cfg(any(unix, windows))]
            cleanup_directory: captured
                .filter(|directory| directory.revalidate().is_ok())
                .map(|directory| directory.directory_identity),
        })
    }
}

impl Drop for WorkspaceLease {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

pub(crate) fn iso_now() -> String {
    chrono::Utc::now().to_rfc3339()
}

pub(crate) fn parse_hook_observed_at(raw: &str) -> Result<chrono::DateTime<chrono::Utc>, ()> {
    let Some((_, fraction_and_z)) = raw.rsplit_once('.') else {
        return Err(());
    };
    let Some(fraction) = fraction_and_z.strip_suffix('Z') else {
        return Err(());
    };
    if fraction.len() != 6 || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(());
    }
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|timestamp| timestamp.with_timezone(&chrono::Utc))
        .map_err(|_| ())
}

pub(crate) fn workspace_hash(path: &std::path::Path) -> String {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    let result = hasher.finalize();
    hex::encode(&result[..8])
}

pub(crate) fn orkworks_workspaces_root() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".orkworks").join("workspaces"))
}

/// Native installation home for managed-worktree storage and associated
/// integration reporter paths. An exact high-level fixture child can bind
/// only these lookups to its immutable, parent-owned synthetic root.
pub(crate) fn worktree_and_reporter_home() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(home) = crate::test_support::isolated_git_fixture::installation_home() {
        return Some(home.to_path_buf());
    }
    dirs::home_dir()
}

pub(crate) fn orkworks_worktrees_root() -> Option<PathBuf> {
    worktree_and_reporter_home().map(|h| h.join(".orkworks").join("worktrees"))
}

pub(crate) fn orkworks_global_dir(workspace_path: &std::path::Path) -> Option<PathBuf> {
    orkworks_workspaces_root().map(|root| root.join(workspace_hash(workspace_path)))
}

/// Derive the real workspace storage key under a test-owned root, without
/// consulting or changing the process's native home directory.
#[cfg(test)]
pub(crate) fn fixture_workspace_metadata_dir(
    storage_root: &std::path::Path,
    workspace_path: &std::path::Path,
) -> PathBuf {
    storage_root.join(workspace_hash(workspace_path))
}

const ORIGIN_FILE_NAME: &str = "origin.json";

/// Records the canonical path a workspace metadata directory belongs to.
///
/// `workspace_hash` is one-way, so this is the only way to trace a directory
/// under `~/.orkworks/workspaces/` back to the path that produced it —
/// required so garbage collection (see `runtime::workspace_gc`) can tell a
/// stale directory (source path deleted, e.g. a removed worktree) from a
/// directory it simply doesn't recognize (no origin file: leave alone).
///
/// `PathBuf`'s `Serialize` impl requires valid UTF-8 and errors otherwise,
/// rather than the lossy conversion used elsewhere in this file for display
/// purposes — that distinction matters here because GC uses this value to
/// decide whether to delete a directory. A lossily re-encoded non-UTF-8 path
/// almost never matches the real filesystem entry, which would make a live
/// workspace look deleted and destroy its metadata. `write_origin_file_if_absent`
/// already treats a serialization failure as "don't write" (see below), so a
/// non-UTF-8 path simply never gets an origin file and stays in the existing,
/// already-safe "no origin file: leave alone" bucket instead of risking a
/// false deletion.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct WorkspaceOrigin {
    pub canonical_path: PathBuf,
}

/// Writes the origin file the first time a workspace directory is created.
/// A no-op if one already exists, so repeated opens of the same workspace
/// don't churn disk writes. Publishes via write-temp-then-rename so a crash
/// mid-write can never leave a truncated `origin.json` behind — GC treats an
/// unparseable origin file exactly like a missing one (see `read_origin_file`),
/// which would otherwise permanently strand that directory from cleanup.
pub(crate) fn write_origin_file_if_absent(global_dir: &Path, canonical_path: &Path) {
    let target = global_dir.join(ORIGIN_FILE_NAME);
    if target.exists() {
        return;
    }
    let origin = WorkspaceOrigin {
        canonical_path: canonical_path.to_path_buf(),
    };
    let Ok(contents) = serde_json::to_vec_pretty(&origin) else {
        return;
    };
    let tmp = global_dir.join(format!("{ORIGIN_FILE_NAME}.tmp"));
    let result = std::fs::write(&tmp, &contents).and_then(|()| std::fs::rename(&tmp, &target));
    if let Err(error) = result {
        let _ = std::fs::remove_file(&tmp);
        tracing::warn!(error_kind = ?error.kind(), "failed to write workspace origin file");
    }
}

/// Reads a workspace directory's origin file, if it has one.
pub(crate) fn read_origin_file(global_dir: &Path) -> Option<WorkspaceOrigin> {
    let contents = std::fs::read(global_dir.join(ORIGIN_FILE_NAME)).ok()?;
    serde_json::from_slice(&contents).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_origin_file_if_absent_creates_a_readable_origin_file() {
        let dir = tempfile::tempdir().unwrap();
        let canonical_path = Path::new("/some/workspace/path");

        write_origin_file_if_absent(dir.path(), canonical_path);

        let origin = read_origin_file(dir.path()).unwrap();
        assert_eq!(origin.canonical_path, canonical_path);
    }

    #[test]
    fn write_origin_file_if_absent_does_not_clobber_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        write_origin_file_if_absent(dir.path(), Path::new("/first/path"));
        write_origin_file_if_absent(dir.path(), Path::new("/second/path"));

        let origin = read_origin_file(dir.path()).unwrap();
        assert_eq!(origin.canonical_path, Path::new("/first/path"));
    }

    #[test]
    fn write_origin_file_if_absent_leaves_no_temp_file_behind() {
        let dir = tempfile::tempdir().unwrap();
        write_origin_file_if_absent(dir.path(), Path::new("/some/path"));

        assert!(!dir.path().join("origin.json.tmp").exists());
    }

    #[test]
    fn read_origin_file_returns_none_when_absent() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_origin_file(dir.path()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn write_origin_file_if_absent_skips_a_non_utf8_path_instead_of_corrupting_it() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let non_utf8 = OsStr::from_bytes(b"/some/\xff\xfe/path");

        write_origin_file_if_absent(dir.path(), Path::new(non_utf8));

        // Serializing a non-UTF-8 PathBuf fails, so nothing is written — the
        // directory falls into the existing "no origin file" safety bucket
        // instead of getting a lossily-corrupted, GC-misleading record.
        assert!(read_origin_file(dir.path()).is_none());
        assert!(!dir.path().join("origin.json").exists());
    }

    #[test]
    fn workspace_lease_is_exclusive_and_reusable() {
        let dir = tempfile::tempdir().unwrap();
        let first = WorkspaceLease::acquire(dir.path()).unwrap();

        // Separate file open from the actual native advisory-lock attempt.
        // This is a synthetic root; the second open must succeed, and only
        // the nonblocking lock itself may report the library's contention code.
        let contender = OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.path().join(".sidecar.lock"))
            .expect("open the already-held synthetic lease file");
        let raw = contender
            .try_lock_exclusive()
            .expect_err("native advisory lock must remain exclusive");
        let expected_code = fs2::lock_contended_error().raw_os_error();
        assert!(expected_code.is_some());
        assert_eq!(raw.raw_os_error(), expected_code);
        drop(contender);

        let error = WorkspaceLease::acquire(dir.path())
            .err()
            .expect("another lease must not acquire the held workspace");
        assert_eq!(
            error.kind(),
            io::ErrorKind::WouldBlock,
            "native lock contention returned kind {:?}, raw error {:?}",
            error.kind(),
            error.raw_os_error()
        );

        drop(first);
        assert!(WorkspaceLease::acquire(dir.path()).is_ok());
    }

    #[test]
    fn workspace_lease_preserves_non_lock_io_failures() {
        let dir = tempfile::tempdir().unwrap();
        let not_directory = dir.path().join("file");
        std::fs::write(&not_directory, "synthetic").unwrap();
        let expected = std::fs::create_dir_all(&not_directory).unwrap_err();
        let error = WorkspaceLease::acquire(&not_directory)
            .err()
            .expect("a non-directory must not acquire a workspace lease");
        assert_ne!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(error.kind(), expected.kind());
        assert_eq!(error.raw_os_error(), expected.raw_os_error());
        assert_eq!(
            std::fs::read_to_string(&not_directory).unwrap(),
            "synthetic"
        );
    }

    #[cfg(unix)]
    #[test]
    fn equivalent_directory_aliases_share_one_identity() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let alias = root.path().join("alias");
        symlink(root.path(), &alias).unwrap();

        let direct = WorkspaceIdentity::resolve(root.path()).unwrap();
        let through_alias = WorkspaceIdentity::resolve(&alias).unwrap();

        assert_eq!(direct, through_alias);
        assert_eq!(workspace_hash(root.path()), workspace_hash(&alias));
    }

    #[test]
    fn distinct_git_worktrees_have_distinct_identities() {
        let root = tempfile::tempdir().unwrap();
        let repository = git2::Repository::init(root.path()).unwrap();
        std::fs::write(root.path().join("README"), "workspace").unwrap();
        let mut index = repository.index().unwrap();
        index.add_path(Path::new("README")).unwrap();
        let tree = repository.find_tree(index.write_tree().unwrap()).unwrap();
        let signature = git2::Signature::now("OrkWorks test", "test@example.invalid").unwrap();
        repository
            .commit(Some("HEAD"), &signature, &signature, "initial", &tree, &[])
            .unwrap();

        let worktree = root.path().join("linked");
        let _worktree = repository.worktree("linked", &worktree, None).unwrap();

        let first = WorkspaceIdentity::resolve(root.path()).unwrap();
        let second = WorkspaceIdentity::resolve(&worktree).unwrap();

        assert_ne!(first, second);
        assert_ne!(workspace_hash(root.path()), workspace_hash(&worktree));
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_replacement_invalidates_the_retained_identity() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let alias = root.path().join("workspace");
        symlink(first.path(), &alias).unwrap();

        let identity = WorkspaceIdentity::resolve(&alias).unwrap();
        std::fs::remove_file(&alias).unwrap();
        symlink(second.path(), &alias).unwrap();

        assert!(identity.revalidate().is_err());
    }

    #[test]
    fn hook_observed_at_requires_utc_microsecond_precision() {
        assert!(parse_hook_observed_at("2026-07-21T08:00:00.123456Z").is_ok());
        assert!(parse_hook_observed_at("2026-07-21T08:00:00Z").is_err());
        assert!(parse_hook_observed_at("2026-07-21T08:00:00.123Z").is_err());
        assert!(parse_hook_observed_at("2026-07-21T08:00:00.123456+00:00").is_err());
    }

    #[test]
    fn native_identity_rejects_missing_windows_identity_parts() {
        assert!(matches!(
            windows_directory_identity(Some(7), Some(11)),
            Ok(DirectoryIdentity::Windows {
                volume: 7,
                file_index: 11
            })
        ));
        let volume_error = windows_directory_identity(None, Some(11)).unwrap_err();
        assert_eq!(volume_error.kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            volume_error.to_string(),
            "workspace volume identity is unavailable"
        );
        let file_index_error = windows_directory_identity(Some(7), None).unwrap_err();
        assert_eq!(file_index_error.kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            file_index_error.to_string(),
            "workspace file identity is unavailable"
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_identity_reads_a_directory_handle_on_windows() {
        let root = tempfile::tempdir().unwrap();
        let identity = WorkspaceIdentity::resolve(root.path()).unwrap();

        assert!(matches!(
            identity.directory_identity,
            DirectoryIdentity::Windows {
                volume: _,
                file_index: _
            }
        ));
    }
}
