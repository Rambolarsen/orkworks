//! Source-only bounded raw inventory, not a continuity or admission grant.
//! A future caller must serialize all managed effects under its checked
//! owner/cache. Stamps detect observed changes, not arbitrary namespace edits.
use super::*;
use std::time::Instant;

#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub(super) entries: usize,
    pub(super) segments: usize,
    pub(super) total_bytes: usize,
    pub(super) segment_bytes: usize,
    pub(super) counter_bytes: usize,
}

impl Limits {
    // Match the existing checked observation reader inventory envelope and
    // ordinary segment bound. Counter bytes are copied, never inferred.
    pub(super) const DEFAULT: Self = Self {
        entries: 4097,
        segments: 4096,
        total_bytes: 64 * 1024 * 1024,
        segment_bytes: crate::workflow_observations::MAX_SEGMENT_BYTES as usize,
        counter_bytes: 64,
    };
}

pub(in crate::workflow_observations) struct Inventory {
    pub(in crate::workflow_observations) counter: Option<Vec<u8>>,
    pub(in crate::workflow_observations) segments: Vec<(String, Vec<u8>)>,
}

impl OrdinaryIo {
    /// Copies the existing ordinary representation under bounded IO. Missing
    /// counter is explicit (even for an empty directory). Strict decoding and
    /// ownership/reconstruction are separate prerequisites.
    pub(in crate::workflow_observations) fn inventory(
        &self,
        deadline: Instant,
    ) -> io::Result<Inventory> {
        self.scan_inventory(deadline, Limits::DEFAULT, Ok)
    }

    #[cfg(test)]
    pub(super) fn inventory_with_limits(
        &self,
        deadline: Instant,
        limits: Limits,
    ) -> io::Result<Inventory> {
        self.scan_inventory(deadline, limits, Ok)
    }

    /// Keep the original manifest alive through bounded, pure decoding.
    /// The candidate is not returned until all original entry stamps,
    /// namespace and physical/lease binding have been rechecked.
    pub(in crate::workflow_observations) fn with_verified_inventory<T>(
        &self,
        deadline: Instant,
        decode: impl FnOnce(Inventory) -> io::Result<T>,
    ) -> io::Result<T> {
        self.scan_inventory(deadline, Limits::DEFAULT, decode)
    }

    fn scan_inventory<T>(
        &self,
        deadline: Instant,
        limits: Limits,
        decode: impl FnOnce(Inventory) -> io::Result<T>,
    ) -> io::Result<T> {
        let deadline = deadline.min(Instant::now() + crate::workflow_observations::OPERATION_BOUND);
        check(deadline)?;
        let dir = self.directory()?;
        check(deadline)?;
        let manifest = Manifest::capture(&dir, deadline, limits)?;
        let inventory = manifest.read_files(&dir, deadline)?;
        check(deadline)?;
        let result = decode(inventory)?;
        manifest.verify(&dir, deadline)?;
        self.validate()?;
        check(deadline)?;
        Ok(result)
    }
}

fn check(deadline: Instant) -> io::Result<()> {
    if Instant::now() >= deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "ordinary observation inventory expired",
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DirectoryStamp {
    identity: (u64, u64),
    len: u64,
    links: u64,
    mode: u32,
    uid: u32,
    gid: u32,
    modified: (i64, i64),
    changed: (i64, i64),
}

fn directory_stamp(dir: &File) -> io::Result<DirectoryStamp> {
    let m = dir.metadata()?;
    if !m.is_dir() {
        return Err(invalid("observation inventory is not a directory"));
    }
    Ok(DirectoryStamp {
        identity: (m.dev(), m.ino()),
        len: m.len(),
        links: m.nlink(),
        mode: m.mode(),
        uid: m.uid(),
        gid: m.gid(),
        modified: (m.mtime(), m.mtime_nsec()),
        changed: (m.ctime(), m.ctime_nsec()),
    })
}

enum Kind {
    Counter,
    Segment(String),
}

impl Kind {
    fn from_name(name: &CStr) -> io::Result<Self> {
        if name == c"sequence" {
            return Ok(Self::Counter);
        }
        let session = name
            .to_str()
            .ok()
            .and_then(|name| name.strip_suffix(".ndjson"))
            .ok_or_else(|| invalid("unsupported observation inventory entry"))?;
        if Entry::Segment(session).name()?.as_c_str() != name {
            return Err(invalid("unsupported observation segment name"));
        }
        Ok(Self::Segment(session.to_owned()))
    }
}

struct FileEntry {
    name: CString,
    kind: Kind,
    original: Stamp,
    bytes: usize,
}

pub(super) struct Manifest {
    directory: DirectoryStamp,
    files: Vec<FileEntry>,
}

impl Manifest {
    pub(super) fn capture(dir: &File, deadline: Instant, limits: Limits) -> io::Result<Self> {
        Self::capture_with_policy(dir, deadline, limits, false)
    }

    // Inert non-target names are ignored only for tolerant recovery, never
    // for the strict starting proof. Every name still counts toward the
    // entry budget and directory-stamp verification.
    fn capture_recovery(dir: &File, deadline: Instant, limits: Limits) -> io::Result<Self> {
        Self::capture_with_policy(dir, deadline, limits, true)
    }

    fn capture_with_policy(
        dir: &File,
        deadline: Instant,
        limits: Limits,
        tolerant: bool,
    ) -> io::Result<Self> {
        use std::os::unix::ffi::OsStrExt;
        check(deadline)?;
        let directory = directory_stamp(dir)?;
        let mut entries = Names::new(dir)?;
        let mut files = Vec::new();
        let mut inspected = 0usize;
        let mut segments = 0usize;
        let mut total = 0usize;
        while let Some(name) = entries.next(deadline)? {
            if inspected >= limits.entries {
                return Err(invalid(
                    "ordinary observation inventory entry limit exceeded",
                ));
            }
            inspected += 1;
            if tolerant
                && name.as_c_str() != c"sequence"
                && Path::new(std::ffi::OsStr::from_bytes(name.to_bytes())).extension()
                    != Some(std::ffi::OsStr::new("ndjson"))
            {
                continue;
            }
            let kind = Kind::from_name(&name)?;
            let limit = match &kind {
                Kind::Counter => limits.counter_bytes,
                Kind::Segment(_) => {
                    segments = segments
                        .checked_add(1)
                        .filter(|n| *n <= limits.segments)
                        .ok_or_else(|| {
                            invalid("ordinary observation inventory segment limit exceeded")
                        })?;
                    limits.segment_bytes
                }
            };
            check(deadline)?;
            let original = inspect(dir, &name)?
                .ok_or_else(|| invalid("observation entry disappeared during inventory"))?;
            check(deadline)?;
            let bytes = usize::try_from(original.len).map_err(io::Error::other)?;
            if bytes > limit {
                return Err(invalid(
                    "ordinary observation inventory file limit exceeded",
                ));
            }
            total = total
                .checked_add(bytes)
                .filter(|n| *n <= limits.total_bytes)
                .ok_or_else(|| invalid("ordinary observation inventory byte limit exceeded"))?;
            files.push(FileEntry {
                name,
                kind,
                original,
                bytes,
            });
        }
        if directory_stamp(dir)? != directory {
            return Err(invalid("observation directory changed during inventory"));
        }
        files.sort_unstable_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
        if files.windows(2).any(|pair| pair[0].name == pair[1].name) {
            return Err(invalid("duplicate observation inventory entry"));
        }
        check(deadline)?;
        Ok(Self { directory, files })
    }

    fn check_directory(&self, dir: &File, deadline: Instant) -> io::Result<()> {
        check(deadline)?;
        if directory_stamp(dir)? != self.directory {
            return Err(invalid("observation directory changed since inventory"));
        }
        check(deadline)
    }

    // Internal phases are private to the adapter. No caller can consume a
    // copied partial manifest as proof before the final checks.
    pub(super) fn read_files(&self, dir: &File, deadline: Instant) -> io::Result<Inventory> {
        self.check_directory(dir, deadline)?;
        let mut result = Inventory {
            counter: None,
            segments: Vec::new(),
        };
        for file in &self.files {
            check(deadline)?;
            let bytes = read_checked(
                dir,
                &file.name,
                file.bytes,
                Some(file.original),
                Some(&|| check(deadline)),
            )?;
            check(deadline)?;
            match &file.kind {
                Kind::Counter => result.counter = Some(bytes),
                Kind::Segment(session) => result.segments.push((session.clone(), bytes)),
            }
        }
        self.check_directory(dir, deadline)?;
        Ok(result)
    }

    pub(super) fn verify(&self, dir: &File, deadline: Instant) -> io::Result<()> {
        self.check_directory(dir, deadline)?;
        for file in &self.files {
            check(deadline)?;
            verify(dir, &file.name, Some(file.original))?;
            check(deadline)?;
        }
        self.check_directory(dir, deadline)
    }
}

// fdopendir must consume a fresh directory file description; dup would
// share the original directory position across repeated scans.
struct Names(*mut libc::DIR);

impl Names {
    fn new(dir: &File) -> io::Result<Self> {
        // SAFETY: original directory is retained and "." is a fixed component;
        // successful openat creates an independent directory file description.
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                c".".as_ptr(),
                libc::O_RDONLY
                    | libc::O_DIRECTORY
                    | libc::O_NOFOLLOW
                    | libc::O_CLOEXEC
                    | libc::O_NONBLOCK,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fdopendir consumes the fresh descriptor only on success.
        let stream = unsafe { libc::fdopendir(fd) };
        if stream.is_null() {
            let error = io::Error::last_os_error();
            // SAFETY: the failed call did not consume fd.
            unsafe { libc::close(fd) };
            return Err(error);
        }
        Ok(Self(stream))
    }

    fn next(&mut self, deadline: Instant) -> io::Result<Option<CString>> {
        loop {
            check(deadline)?;
            // SAFETY: errno is thread-local; reset it to distinguish EOF.
            #[cfg(target_os = "linux")]
            unsafe {
                *libc::__errno_location() = 0;
            }
            #[cfg(target_os = "macos")]
            unsafe {
                *libc::__error() = 0;
            }
            // SAFETY: this stream is uniquely owned; copy the entry name before
            // the next call, and never retain the returned dirent pointer.
            let item = unsafe { libc::readdir(self.0) };
            if item.is_null() {
                let error = io::Error::last_os_error();
                return if error.raw_os_error() == Some(0) {
                    Ok(None)
                } else {
                    Err(error)
                };
            }
            // SAFETY: readdir supplies a live NUL-terminated name.
            let name = unsafe { CStr::from_ptr((*item).d_name.as_ptr()) };
            if name != c"." && name != c".." {
                return Ok(Some(name.to_owned()));
            }
        }
    }
}

impl Drop for Names {
    fn drop(&mut self) {
        // SAFETY: this object owns exactly one successful fdopendir stream.
        unsafe {
            libc::closedir(self.0);
        }
    }
}

#[cfg(test)]
#[test]
fn invalid_utf8_entry_is_refused_even_when_filesystem_cannot_create_it() {
    assert!(Kind::from_name(CStr::from_bytes_with_nul(b"\xff.ndjson\0").unwrap()).is_err());
}

mod recovery;
#[cfg(test)]
pub(in crate::workflow_observations) use recovery::{
    AFTER_RECOVERY_PLAN, AFTER_RECOVERY_TRUNCATE, BEFORE_RECOVERY_TRUNCATE,
};
