//! Source-only ordinary JSON file effects for ADR 0130. This is not an
//! admission grant: callers must hold the original domain and inner
//! synchronization across each operation, then invalidate on uncertain I/O.
//! Replacement preserves basic POSIX mode and owner/group, not a certificate
//! of extended ACLs or other metadata; admission must qualify the profile.
use super::deletion::Anchor;
use crate::workspace_runtime::WorkspaceLease;
use std::{
    ffi::{CStr, CString},
    fs::{self, File},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

#[derive(Clone, Copy)]
pub(super) enum Entry<'a> {
    Counter,
    Segment(&'a str),
}

impl Entry<'_> {
    fn segment_name(self) -> io::Result<CString> {
        match self {
            Self::Segment(_) => self.name(),
            Self::Counter => Err(invalid("only observation segments support this operation")),
        }
    }

    fn name(self) -> io::Result<CString> {
        match self {
            Self::Counter => Ok(c"sequence".to_owned()),
            Self::Segment(id)
                if !id.is_empty()
                    && id.len() <= 256
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)) =>
            {
                CString::new(format!("{id}.ndjson")).map_err(io::Error::other)
            }
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid observation identity",
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct PhysicalIdentity {
    pub(super) root: (u64, u64),
    pub(super) directory: (u64, u64),
}

pub(super) struct OrdinaryIo {
    root: PathBuf,
    lease: Arc<WorkspaceLease>,
    anchor: Anchor,
    identity: PhysicalIdentity,
}

impl OrdinaryIo {
    pub(super) fn open(root: &Path, lease: Arc<WorkspaceLease>) -> io::Result<Self> {
        let root = fs::canonicalize(root)?;
        let anchor = Anchor::open(&root)?;
        Self::from_anchor(root, lease, anchor)
    }

    fn from_anchor(root: PathBuf, lease: Arc<WorkspaceLease>, anchor: Anchor) -> io::Result<Self> {
        anchor.checked_current_directory(&root, &lease)?;
        let (root_id, directory) = anchor.physical_identity()?;
        Ok(Self {
            root,
            lease,
            anchor,
            identity: PhysicalIdentity {
                root: root_id,
                directory,
            },
        })
    }

    pub(super) fn identity(&self) -> PhysicalIdentity {
        self.identity
    }

    pub(super) fn canonical_root(&self) -> &Path {
        &self.root
    }

    fn directory(&self) -> io::Result<File> {
        self.anchor
            .checked_current_directory(&self.root, &self.lease)
    }

    pub(super) fn validate(&self) -> io::Result<()> {
        self.directory().map(|_| ())
    }

    /// Ordinary qualification cannot select a SQL metadata root. Probe the
    /// two existing legacy preflight markers on the retained root, not a
    /// path followed after admission. Any observed entry/type or uncertain
    /// absence refuses; marker contents are never opened.
    pub(super) fn reject_sql_markers(&self, deadline: Instant) -> io::Result<()> {
        check_starting_deadline(deadline)?;
        let root = self.anchor.checked_current_root(&self.root, &self.lease)?;
        reject_markers(&root, deadline)?;
        self.validate()?;
        check_starting_deadline(deadline)
    }

    /// Recheck the exact issued value and physical/SQL-root currentness,
    /// without requiring the first counter inode to remain immutable.
    pub(super) fn verify_counter(&self, expected: u64, deadline: Instant) -> io::Result<()> {
        self.reject_sql_markers(deadline)?;
        let dir = self.directory()?;
        let check = || check_starting_deadline(deadline);
        let bytes = read_checked(&dir, c"sequence", 64, None, Some(&check))?;
        self.reject_sql_markers(deadline)?;
        if bytes != expected.to_string().as_bytes() {
            return Err(invalid("ordinary observation counter changed"));
        }
        check()
    }

    pub(super) fn read(&self, entry: Entry<'_>, limit: usize) -> io::Result<Vec<u8>> {
        let name = entry.name()?;
        let dir = self.directory()?;
        let bytes = read_checked(&dir, &name, limit, None, None)?;
        self.validate()?;
        Ok(bytes)
    }

    pub(super) fn append(&self, entry: Entry<'_>, bytes: &[u8]) -> io::Result<()> {
        let name = entry.segment_name()?;
        let dir = self.directory()?;
        let previous = inspect(&dir, &name)?;
        append_at(&dir, &name, previous, bytes, || Ok(()))?;
        self.validate()
    }

    pub(super) fn replace(&self, entry: Entry<'_>, bytes: &[u8]) -> io::Result<()> {
        let name = entry.name()?;
        let dir = self.directory()?;
        let previous = inspect(&dir, &name)?;
        let mut scratch = Scratch::create(&dir, previous)?;
        scratch.file.write_all(bytes)?;
        scratch.publish(&name, previous)?;
        self.validate()
    }

    pub(super) fn truncate(&self, entry: Entry<'_>, length: u64) -> io::Result<()> {
        let name = entry.segment_name()?;
        let dir = self.directory()?;
        truncate_at(&dir, &name, length, None, || Ok(()))?;
        self.validate()
    }

    pub(super) fn remove(&self, entry: Entry<'_>) -> io::Result<()> {
        let name = entry.segment_name()?;
        let dir = self.directory()?;
        match open_at(&dir, &name, libc::O_RDONLY) {
            Ok(original) => {
                let expected = stamp(&original)?;
                remove_expected(&dir, &name, &original, expected)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        dir.sync_all()?;
        verify(&dir, &name, None)?;
        self.validate()
    }
}

fn truncate_at(
    dir: &File,
    name: &CStr,
    length: u64,
    expected: Option<Stamp>,
    before_effect: impl FnOnce() -> io::Result<()>,
) -> io::Result<Stamp> {
    let file = open_at(dir, name, libc::O_WRONLY)?;
    let before = stamp(&file)?;
    if expected.is_some_and(|expected| expected != before) {
        return Err(invalid("observation changed since planned recovery"));
    }
    verify(dir, name, Some(before))?;
    if length > before.len {
        return Err(invalid("observation recovery cannot extend a file"));
    }
    before_effect()?;
    verify(dir, name, Some(before))?;
    file.set_len(length)?;
    #[cfg(test)]
    if expected.is_some() {
        RECOVERY_TRUNCATE_SYNC_HOOK.with(|hook| {
            let callback = hook.borrow_mut().take();
            callback.map_or(Ok(()), |callback| callback())
        })?;
    }
    file.sync_all()?;
    let after = stamp(&file)?;
    if after.len != length {
        return Err(invalid("observation changed during truncation"));
    }
    verify(dir, name, Some(after))?;
    Ok(after)
}
#[cfg(test)]
thread_local! {
    pub(in crate::workflow_observations) static RECOVERY_TRUNCATE_SYNC_HOOK:
        std::cell::RefCell<Option<Box<dyn FnOnce() -> io::Result<()>>>> = std::cell::RefCell::new(None);
}

fn reject_markers(root: &File, deadline: Instant) -> io::Result<()> {
    check_starting_deadline(deadline)?;
    for name in [c"format.json", c"session-store"] {
        let result = classify_existing(root, name);
        check_starting_deadline(deadline)?;
        match result {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "SQL observation evidence requires checked opening",
                ))
            }
        }
    }
    Ok(())
}

fn append_at(
    dir: &File,
    name: &CStr,
    previous: Option<Stamp>,
    bytes: &[u8],
    before_effect: impl Fn() -> io::Result<()>,
) -> io::Result<Stamp> {
    let flags = libc::O_WRONLY
        | libc::O_APPEND
        | if previous.is_none() {
            libc::O_CREAT | libc::O_EXCL
        } else {
            0
        };
    before_effect()?;
    let mut file = open_at(dir, name, flags)?;
    let before = stamp(&file)?;
    if previous.is_some_and(|old| old != before) || (previous.is_none() && before.len != 0) {
        return Err(invalid("observation changed before append"));
    }
    let length = before
        .len
        .checked_add(u64::try_from(bytes.len()).map_err(io::Error::other)?)
        .ok_or_else(|| invalid("observation length overflow"))?;
    before_effect()?;
    file.write_all(bytes)?;
    file.sync_all()?;
    let after = stamp(&file)?;
    if after.len != length {
        return Err(invalid("observation changed during append"));
    }
    if previous.is_none() {
        dir.sync_all()?;
    }
    verify(dir, name, Some(after))?;
    Ok(after)
}
fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    identity: (u64, u64),
    len: u64,
    mode: u32,
    uid: u32,
    gid: u32,
    modified: (i64, i64),
    changed: (i64, i64),
}
fn stamp(file: &File) -> io::Result<Stamp> {
    let m = file.metadata()?;
    if !m.is_file() || m.nlink() != 1 {
        return Err(invalid(
            "observation entry is not a singly linked regular file",
        ));
    }
    Ok(Stamp {
        identity: (m.dev(), m.ino()),
        len: m.len(),
        mode: m.mode() & 0o7777,
        uid: m.uid(),
        gid: m.gid(),
        modified: (m.mtime(), m.mtime_nsec()),
        changed: (m.ctime(), m.ctime_nsec()),
    })
}
fn classify_existing(dir: &File, name: &CStr) -> io::Result<(u64, u64)> {
    let mut metadata = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: the directory is retained, the name is one component, and the
    // metadata buffer is writable. Never follow a leaf link while classifying.
    if unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            metadata.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful fstatat initialized the complete struct.
    let metadata = unsafe { metadata.assume_init() };
    if metadata.st_mode & libc::S_IFMT != libc::S_IFREG || metadata.st_nlink != 1 {
        return Err(invalid(
            "observation entry is not a singly linked regular file",
        ));
    }
    Ok((metadata.st_dev as u64, metadata.st_ino as u64))
}
fn component_limit(dir: &File) -> io::Result<usize> {
    // SAFETY: retained directory descriptor and fixed component-limit selector.
    let limit = unsafe { libc::fpathconf(dir.as_raw_fd(), libc::_PC_NAME_MAX) };
    usize::try_from(limit)
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "observation filename limit unavailable",
            )
        })
}

fn validate_component_length(dir: &File, name: &CStr) -> io::Result<()> {
    if name.to_bytes().len() > component_limit(dir)? {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "observation filename exceeds directory limit",
        ));
    }
    Ok(())
}

fn check_starting_deadline(deadline: Instant) -> io::Result<()> {
    if Instant::now() >= deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "ordinary observation starting proof expired",
        ));
    }
    Ok(())
}

fn open_at(dir: &File, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    open_at_mode(dir, name, flags, 0o666)
}

fn open_at_mode(dir: &File, name: &CStr, flags: libc::c_int, mode: u32) -> io::Result<File> {
    validate_component_length(dir, name)?;
    // Reject unsupported existing entries before opening them. Exclusive
    // creation cannot open an existing operand; still check its new handle.
    let expected = if flags & libc::O_CREAT == 0 {
        Some(classify_existing(dir, name)?)
    } else if flags & libc::O_EXCL != 0 {
        None
    } else {
        return Err(invalid("observation creation must be exclusive"));
    };
    // SAFETY: retained directory descriptor and validated single component;
    // openat returns a new owned descriptor. Existing ordinary creation mode
    // is preserved (the process umask still applies).
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            mode,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful openat returned a fresh descriptor owned exactly once.
    let file = unsafe { File::from_raw_fd(fd) };
    let actual = stamp(&file)?;
    if expected.is_some_and(|identity| identity != actual.identity) {
        return Err(invalid("observation entry changed while opening"));
    }
    Ok(file)
}
// Optionally require the stamp from a previously enumerated inventory.
// A regular non-followed leaf is rechecked before and after copying bytes.
fn read_checked(
    dir: &File,
    name: &CStr,
    limit: usize,
    expected: Option<Stamp>,
    deadline_check: Option<&dyn Fn() -> io::Result<()>>,
) -> io::Result<Vec<u8>> {
    if let Some(check) = deadline_check {
        check()?;
    }
    let mut file = open_at(dir, name, libc::O_RDONLY)?;
    let original = stamp(&file)?;
    if expected.is_some_and(|expected| expected != original) {
        return Err(invalid("observation changed since inventory"));
    }
    let cap = u64::try_from(limit).map_err(io::Error::other)?;
    if original.len > cap {
        return Err(invalid("observation file exceeds read limit"));
    }
    let reserved = usize::try_from(original.len)
        .map_err(io::Error::other)?
        .checked_add(1)
        .ok_or_else(|| invalid("observation read allocation overflow"))?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(reserved)
        .map_err(io::Error::other)?;
    let mut limited = (&mut file).take(
        cap.checked_add(1)
            .ok_or_else(|| invalid("read limit overflow"))?,
    );
    if let Some(check) = deadline_check {
        CheckedRead {
            inner: limited,
            check,
        }
        .read_to_end(&mut bytes)?;
    } else {
        limited.read_to_end(&mut bytes)?;
    }
    if let Some(check) = deadline_check {
        check()?;
    }
    if bytes.len() > limit
        || stamp(&file)? != original
        || u64::try_from(bytes.len()).ok() != Some(original.len)
    {
        return Err(invalid("observation changed or exceeded read limit"));
    }
    verify(dir, name, Some(original))?;
    if let Some(check) = deadline_check {
        check()?;
    }
    Ok(bytes)
}

// Cooperative work/deadline checks on every inventory read, including a
// retry after Interrupted. A synchronous filesystem syscall itself may stall;
// this does not claim a hard real-time bound. Ordinary single-entry reads
// keep their existing unguarded read-to-end behavior.
struct CheckedRead<'a, R> {
    inner: R,
    check: &'a dyn Fn() -> io::Result<()>,
}

impl<R: Read> Read for CheckedRead<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (self.check)()?;
        let count = buf.len().min(8192);
        if count == 0 {
            return Ok(0);
        }
        let result = self.inner.read(&mut buf[..count]);
        (self.check)()?;
        result
    }
}

fn inspect(dir: &File, name: &CStr) -> io::Result<Option<Stamp>> {
    match open_at(dir, name, libc::O_RDONLY) {
        Ok(file) => stamp(&file).map(Some),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
fn verify(dir: &File, name: &CStr, expected: Option<Stamp>) -> io::Result<()> {
    if inspect(dir, name)? != expected {
        return Err(invalid("observation entry changed"));
    }
    Ok(())
}
// The caller must serialize managed effects in the original exclusive domain.
// POSIX unlink is not a compare-and-swap on an inode; recheck the expected
// entry and retained handle, then reject an uncertain outcome.
fn remove_expected(dir: &File, name: &CStr, original: &File, expected: Stamp) -> io::Result<()> {
    if stamp(original)? != expected {
        return Err(invalid("observation changed before removal"));
    }
    verify(dir, name, Some(expected))?;
    unlink(dir, name)?;
    let after = original.metadata()?;
    if (after.dev(), after.ino()) != expected.identity || after.nlink() != 0 {
        return Err(invalid("expected observation removal is uncertain"));
    }
    Ok(())
}
fn unlink(dir: &File, name: &CStr) -> io::Result<()> {
    // SAFETY: live original directory and single component; flags 0 never
    // follows a link or removes a directory.
    if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

struct Scratch<'a> {
    dir: &'a File,
    name: CString,
    file: File,
    live: bool,
}
impl<'a> Scratch<'a> {
    fn create(dir: &'a File, previous: Option<Stamp>) -> io::Result<Self> {
        if previous.is_some_and(|old| old.mode & 0o7000 != 0) {
            return Err(invalid("unsupported special observation permission bits"));
        }
        // A replacement is never initially staged with broader POSIX mode
        // bits than its target. New entries retain ordinary creation mode.
        let mode = previous.map_or(0o666, |old| old.mode);
        let name = CString::new(format!(
            ".ordinary-observation-{}.tmp",
            uuid::Uuid::new_v4()
        ))
        .map_err(io::Error::other)?;
        let file = open_at_mode(
            dir,
            &name,
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
            mode,
        )?;
        let scratch = Self {
            dir,
            name,
            file,
            live: true,
        };
        let created = stamp(&scratch.file)?;
        if previous.is_some_and(|old| (old.uid, old.gid) != (created.uid, created.gid)) {
            return Err(invalid("observation replacement ownership differs"));
        }
        Ok(scratch)
    }

    fn publish(self, name: &CStr, previous: Option<Stamp>) -> io::Result<()> {
        self.publish_checked(name, previous, || Ok(())).map(|_| ())
    }

    fn publish_checked(
        mut self,
        name: &CStr,
        previous: Option<Stamp>,
        before_rename: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Stamp> {
        if let Some(old) = previous {
            self.file
                .set_permissions(fs::Permissions::from_mode(old.mode))?;
            let staged = stamp(&self.file)?;
            if (staged.mode, staged.uid, staged.gid) != (old.mode, old.uid, old.gid) {
                return Err(invalid(
                    "observation replacement permission or ownership differs",
                ));
            }
        }
        self.file.sync_all()?;
        verify(self.dir, &self.name, Some(stamp(&self.file)?))?;
        verify(self.dir, name, previous)?;
        // The checked caller may refuse after staging/sync but before the
        // irreversible effect. After rename, always attempt durable settlement.
        before_rename()?;
        // SAFETY: both names are validated components relative to the same
        // retained original directory; never route effects via a replaced root.
        if unsafe {
            libc::renameat(
                self.dir.as_raw_fd(),
                self.name.as_ptr(),
                self.dir.as_raw_fd(),
                name.as_ptr(),
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        self.live = false;
        // An error after rename is uncertain; callers must invalidate, not
        // retry from stale state or assume the original file was restored.
        self.dir.sync_all()?;
        let published = stamp(&self.file)?;
        verify(self.dir, name, Some(published))?;
        Ok(published)
    }
}
impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        if self.live {
            if let Ok(own) = stamp(&self.file) {
                let _ = remove_expected(self.dir, &self.name, &self.file, own);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, OrdinaryIo) {
        let root = tempfile::tempdir().unwrap();
        let lease = Arc::new(WorkspaceLease::acquire(root.path()).unwrap());
        fs::create_dir(root.path().join("workflow-observations")).unwrap();
        let io = OrdinaryIo::open(root.path(), lease).unwrap();
        io.replace(Entry::Counter, b"1").unwrap();
        (root, io)
    }

    #[test]
    fn held_directory_publication_never_adopts_a_replacement_directory() {
        let (root, io) = fixture();
        let dir = io.directory().unwrap();
        let previous = inspect(&dir, c"sequence").unwrap();
        let mut scratch = Scratch::create(&dir, previous).unwrap();
        scratch.file.write_all(b"2").unwrap();
        scratch.file.sync_all().unwrap();

        let directory = root.path().join("workflow-observations");
        let original = root.path().join("retired-observations");
        fs::rename(&directory, &original).unwrap();
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("sequence"), b"9").unwrap();

        // This is an already-held file-operation control, not a new current
        // admission. It can publish only in its original physical directory.
        scratch.publish(c"sequence", previous).unwrap();
        assert!(io.validate().is_err());
        assert_eq!(fs::read(original.join("sequence")).unwrap(), b"2");
        assert_eq!(fs::read(directory.join("sequence")).unwrap(), b"9");
    }

    #[test]
    fn preclassify_only_regular_single_link_operands() {
        let (root, io) = fixture();
        let directory = root.path().join("workflow-observations");
        let dir = io.directory().unwrap();
        let identity = classify_existing(&dir, c"sequence").unwrap();
        assert_eq!(
            identity,
            stamp(&open_at(&dir, c"sequence", libc::O_RDONLY).unwrap())
                .unwrap()
                .identity
        );
        fs::create_dir(directory.join("ordinary-directory.ndjson")).unwrap();
        assert!(classify_existing(&dir, c"ordinary-directory.ndjson").is_err());

        fs::hard_link(directory.join("sequence"), directory.join("linked.ndjson")).unwrap();
        assert!(classify_existing(&dir, c"linked.ndjson").is_err());
        assert!(classify_existing(&dir, c"sequence").is_err());
        let linked = Entry::Segment("linked");
        assert!(io.read(linked, 16).is_err());
        assert!(io.append(linked, b"2").is_err());
        assert!(io.replace(linked, b"2").is_err());
        assert!(io.truncate(linked, 0).is_err());
        assert!(io.remove(linked).is_err());
        assert_eq!(fs::read(directory.join("sequence")).unwrap(), b"1");
        assert_eq!(fs::read(directory.join("linked.ndjson")).unwrap(), b"1");
    }

    #[test]
    fn expected_deletion_refuses_changed_entry() {
        let (root, io) = fixture();
        let segment = Entry::Segment("synthetic-session");
        io.replace(segment, b"first").unwrap();
        let dir = io.directory().unwrap();
        let name = segment.name().unwrap();
        let original = open_at(&dir, &name, libc::O_RDONLY).unwrap();
        let expected = stamp(&original).unwrap();

        io.replace(segment, b"current").unwrap();
        assert!(remove_expected(&dir, &name, &original, expected).is_err());
        assert_eq!(io.read(segment, 16).unwrap(), b"current");
        assert_eq!(
            fs::read(
                root.path()
                    .join("workflow-observations/synthetic-session.ndjson")
            )
            .unwrap(),
            b"current"
        );
        io.remove(segment).unwrap();
        assert_eq!(
            io.read(segment, 16).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn refused_scratch_publication_preserves_current_contents() {
        let (root, io) = fixture();
        let dir = io.directory().unwrap();
        let previous = inspect(&dir, c"sequence").unwrap();
        let mut scratch = Scratch::create(&dir, previous).unwrap();
        scratch.file.write_all(b"2").unwrap();
        scratch.file.sync_all().unwrap();

        io.replace(Entry::Counter, b"3").unwrap();
        assert!(scratch.publish(c"sequence", previous).is_err());
        assert_eq!(io.read(Entry::Counter, 16).unwrap(), b"3");
        assert_eq!(
            fs::read_dir(root.path().join("workflow-observations"))
                .unwrap()
                .count(),
            1
        );
    }
}

mod inventory;
#[cfg(test)]
mod inventory_tests;

mod counter;

mod segment;
pub(super) use segment::PreparedSegment;

mod new_store;
pub(super) use new_store::{NewStoreRoot, ZeroProof};
#[cfg(test)]
pub(super) use new_store::{
    AFTER_NEW_DIRECTORY, AFTER_ZERO_FILE_SYNC, AFTER_ZERO_PUBLICATION, BEFORE_NEW_DIRECTORY,
};

#[cfg(test)]
pub(super) use segment::DELETION_SYNC_HOOK;

#[cfg(test)]
pub(super) use inventory::{
    AFTER_RECOVERY_PLAN, AFTER_RECOVERY_TRUNCATE, BEFORE_RECOVERY_TRUNCATE,
};
