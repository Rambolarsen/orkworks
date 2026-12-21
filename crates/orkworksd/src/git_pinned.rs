//! Qualification-only macOS launch path. The signed installation and
//! replacement exclusion gates in ADR 0155 are still required for release.
use super::SCAN_TIMEOUT;
use sha2::{Digest, Sha256};
use std::{
    ffi::CString,
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    os::{
        fd::AsRawFd,
        unix::{ffi::OsStrExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Instant,
};

const PARENT: &str = "Contents/Helpers/OrkWorksSidecar.app/Contents/MacOS/orkworksd";
const MAX_BYTES: u64 = 128 * 1024 * 1024;
const UNAVAILABLE: &str = "scanner unavailable.";
// Admission and shutdown share one atomic so shutdown cannot miss a permit.
static ACTIVE_SCANS: AtomicUsize = AtomicUsize::new(0);
const CLOSING: usize = 1 << 16;

fn closing() -> bool {
    ACTIVE_SCANS.load(Ordering::Acquire) >= CLOSING
}

pub(crate) fn shutdown_scanner() {
    ACTIVE_SCANS.fetch_or(CLOSING, Ordering::AcqRel);
    let start = Instant::now();
    while ACTIVE_SCANS.load(Ordering::Acquire) != CLOSING
        && start.elapsed() < std::time::Duration::from_millis(500)
    {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn verified(parent: &Path, pin: &str) -> Option<PathBuf> {
    let mut expected = [0; 32];
    hex::decode_to_slice(pin, &mut expected).ok()?;
    if !parent.is_absolute() || !parent.ends_with(PARENT) {
        return None;
    }
    let bundle = parent
        .ancestors()
        .nth(Path::new(PARENT).components().count())?;
    if bundle.extension()? != "app" || parent.canonicalize().ok()? != parent {
        return None;
    }
    let path = bundle.join("Contents/Helpers/OrkWorksGitScanner");
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.mode() & 0o111 == 0
        || meta.len() == 0
        || meta.len() > MAX_BYTES
    {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
        .ok()?;
    let same = |m: fs::Metadata| {
        m.is_file()
            && m.nlink() == 1
            && m.dev() == meta.dev()
            && m.ino() == meta.ino()
            && m.len() == meta.len()
            && m.mode() == meta.mode()
    };
    if !same(file.metadata().ok()?) {
        return None;
    }
    let mut hasher = Sha256::new();
    let size = io::copy(&mut file.take(MAX_BYTES + 1), &mut hasher).ok()?;
    if size != meta.len()
        || <[u8; 32]>::from(hasher.finalize()) != expected
        || !same(path.symlink_metadata().ok()?)
        || path.canonicalize().ok()? != path
    {
        return None;
    }
    Some(path)
}

// Keep the complete lifecycle off the caller, including a potentially
// blocked waitpid after SIGKILL. The permit lives until reaping finishes.
fn bounded_launch<F>(start: Instant, launch: F) -> Result<super::GitContext, &'static str>
where
    F: FnOnce() -> Result<Worker, &'static str> + Send + 'static,
{
    struct Permit;
    impl Drop for Permit {
        fn drop(&mut self) {
            ACTIVE_SCANS.fetch_sub(1, Ordering::Release);
        }
    }
    ACTIVE_SCANS
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < 4).then_some(n + 1)
        })
        .map_err(|_| UNAVAILABLE)?;
    let permit = Permit;
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .spawn(move || {
            let _permit = permit;
            let result = launch()
                .and_then(|child| child.collect(start))
                .and_then(|bytes| super::parse_scan(&bytes));
            let _ = sender.send(result);
        })
        .map_err(|_| UNAVAILABLE)?;
    receiver
        .recv_timeout(SCAN_TIMEOUT.saturating_sub(start.elapsed()))
        .map_err(|_| TIMEOUT)?
}

const TIMEOUT: &str = "scan timed out; retry later.";

struct Worker {
    pid: libc::pid_t,
    output: UnixStream,
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.pid > 0 {
            // SAFETY: only this owner waits for the child. Clear the pid on
            // successful wait so a later drop cannot signal a recycled pid.
            unsafe {
                libc::kill(self.pid, libc::SIGKILL);
                while libc::waitpid(self.pid, std::ptr::null_mut(), 0) == -1
                    && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
                {
                }
            }
        }
    }
}

impl Worker {
    fn collect(mut self, start: Instant) -> Result<Vec<u8>, &'static str> {
        if closing() || start.elapsed() >= SCAN_TIMEOUT {
            return Err(TIMEOUT);
        }
        // SAFETY: this pid is the suspended child returned by spawn.
        if unsafe { libc::kill(self.pid, libc::SIGCONT) } != 0 {
            return Err(UNAVAILABLE);
        }
        loop {
            if closing() || start.elapsed() >= SCAN_TIMEOUT {
                return Err(TIMEOUT);
            }
            let mut status = 0;
            // SAFETY: status is writable and no other thread waits on this pid.
            let result = unsafe { libc::waitpid(self.pid, &mut status, libc::WNOHANG) };
            if result == self.pid {
                self.pid = 0;
                if !libc::WIFEXITED(status) || libc::WEXITSTATUS(status) != 0 {
                    return Err("scanner failed.");
                }
                break;
            }
            if result < 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::ECHILD) {
                    self.pid = 0;
                }
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(UNAVAILABLE);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // A descendant might still hold stdout. Reject incomplete output.
        let mut bytes = Vec::new();
        (&self.output)
            .take(65537)
            .read_to_end(&mut bytes)
            .map_err(|_| UNAVAILABLE)?;
        Ok(bytes)
    }
}

// Security.framework may stall. Keep the permit until it returns, but drop
// the suspended worker inside the scope before joining a late validator.
fn validate_suspended(
    child: Worker,
    start: Instant,
    check: impl FnOnce(libc::pid_t) -> bool + Send,
) -> Result<Worker, &'static str> {
    std::thread::scope(move |scope| {
        let pid = child.pid;
        let (send, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .spawn_scoped(scope, move || {
                let _ = send.send(check(pid));
            })
            .map_err(|_| UNAVAILABLE)?;
        loop {
            let remaining = SCAN_TIMEOUT.saturating_sub(start.elapsed());
            if closing() || remaining.is_zero() {
                drop(child);
                return Err(TIMEOUT);
            }
            match receive.recv_timeout(remaining.min(std::time::Duration::from_millis(10))) {
                Ok(true) => return Ok(child), // collect rechecks shutdown and deadline
                Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => return Err(UNAVAILABLE),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            }
        }
    })
}

#[cfg(not(test))]
fn matches_identity(pid: libc::pid_t, pin: &std::ffi::CStr) -> bool {
    extern "C" {
        fn orkworks_scanner_identity(pid: libc::pid_t, pin: *const libc::c_char) -> i32;
    }
    // SAFETY: the pin is NUL-terminated and live for this synchronous call.
    // Only a successful dynamic code check authorizes resuming the child.
    unsafe { orkworks_scanner_identity(pid, pin.as_ptr()) == 0 }
}

#[cfg(not(test))]
pub(super) fn scan(cwd: &Path) -> Result<super::GitContext, &'static str> {
    let start = Instant::now();
    if !cwd.is_absolute() {
        return Err(UNAVAILABLE);
    }
    let pin = option_env!("ORKWORKS_GIT_SCANNER_SHA256").ok_or(UNAVAILABLE)?;
    let identity = option_env!("ORKWORKS_GIT_SCANNER_CDHASH").ok_or(UNAVAILABLE)?;
    let identity = CString::new(identity).map_err(|_| UNAVAILABLE)?;
    let cwd = cwd.to_owned();
    bounded_launch(start, move || {
        let parent = std::env::current_exe().map_err(|_| UNAVAILABLE)?;
        let path = verified(&parent, pin).ok_or(UNAVAILABLE)?;
        if closing() || start.elapsed() >= SCAN_TIMEOUT {
            return Err(TIMEOUT);
        }
        let child = spawn(&path, &cwd)?;
        validate_suspended(child, start, move |pid| matches_identity(pid, &identity))
    })
}

// Darwin exposes this action from macOS 10.15. libc does not bind it.
extern "C" {
    fn posix_spawn_file_actions_addchdir_np(
        actions: *mut libc::posix_spawn_file_actions_t,
        path: *const libc::c_char,
    ) -> libc::c_int;
}

fn spawn(path: &Path, cwd: &Path) -> Result<Worker, &'static str> {
    use std::ptr::null_mut;
    let binary = CString::new(path.as_os_str().as_bytes()).map_err(|_| UNAVAILABLE)?;
    let arg = CString::new(super::SCAN_ARGUMENT).map_err(|_| UNAVAILABLE)?;
    let target = CString::new(cwd.as_os_str().as_bytes()).map_err(|_| UNAVAILABLE)?;
    let argv = [
        binary.as_ptr().cast_mut(),
        arg.as_ptr().cast_mut(),
        target.as_ptr().cast_mut(),
        null_mut(),
    ];
    let env = [c"PATH=/usr/bin:/bin".as_ptr().cast_mut(), null_mut()];
    let (output, writer) = UnixStream::pair().map_err(|_| UNAVAILABLE)?;
    output.set_nonblocking(true).map_err(|_| UNAVAILABLE)?;
    if writer.as_raw_fd() <= 2 {
        return Err(UNAVAILABLE);
    }
    let mut attr = null_mut();
    let mut actions = null_mut();
    let mut pid = 0;
    // SAFETY: args and descriptors stay live until spawn returns. Both
    // arrays are null-terminated. Destroy only initialized action/attr sets.
    unsafe {
        if libc::posix_spawnattr_init(&mut attr) != 0 {
            return Err(UNAVAILABLE);
        }
        if libc::posix_spawn_file_actions_init(&mut actions) != 0 {
            libc::posix_spawnattr_destroy(&mut attr);
            return Err(UNAVAILABLE);
        }
        let flags = libc::POSIX_SPAWN_CLOEXEC_DEFAULT | libc::POSIX_SPAWN_START_SUSPENDED;
        let ok = libc::posix_spawnattr_setflags(&mut attr, flags as i16) == 0
            && posix_spawn_file_actions_addchdir_np(&mut actions, c"/".as_ptr()) == 0
            && libc::posix_spawn_file_actions_addopen(
                &mut actions,
                0,
                c"/dev/null".as_ptr(),
                libc::O_RDONLY,
                0,
            ) == 0
            && libc::posix_spawn_file_actions_adddup2(&mut actions, writer.as_raw_fd(), 1) == 0
            && libc::posix_spawn_file_actions_addopen(
                &mut actions,
                2,
                c"/dev/null".as_ptr(),
                libc::O_WRONLY,
                0,
            ) == 0
            && libc::posix_spawn(
                &mut pid,
                binary.as_ptr(),
                &actions,
                &attr,
                argv.as_ptr(),
                env.as_ptr(),
            ) == 0;
        libc::posix_spawn_file_actions_destroy(&mut actions);
        libc::posix_spawnattr_destroy(&mut attr);
        if !ok || pid <= 0 {
            return Err(UNAVAILABLE);
        }
    }
    Ok(Worker { pid, output })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, time::Duration};

    #[test]
    fn stalled_identity_check_reaps_before_the_verdict() {
        let root = tempfile::tempdir().unwrap();
        let child = spawn(Path::new("/usr/bin/true"), root.path()).unwrap();
        let start = Instant::now() - SCAN_TIMEOUT + Duration::from_millis(100);
        let result = validate_suspended(child, start, |pid| {
            let until = Instant::now() + SCAN_TIMEOUT;
            // SAFETY: signal zero only tests existence of the fixture process.
            while unsafe { libc::kill(pid, 0) } == 0 {
                assert!(Instant::now() < until, "validator blocked child cleanup");
                std::thread::sleep(Duration::from_millis(10));
            }
            true
        });
        assert!(matches!(result, Err(TIMEOUT)));
    }

    #[test]
    fn delayed_launch_never_resumes_and_reaps_the_worker() {
        let root = tempfile::tempdir().unwrap();
        let worker = root.path().join("delayed");
        fs::write(&worker, "#!/bin/sh\n: > \"$2/ran\"\n").unwrap();
        fs::set_permissions(&worker, fs::Permissions::from_mode(0o700)).unwrap();
        let directory = root.path().to_owned();
        let (release, wait) = mpsc::channel();
        let (ready, pid) = mpsc::channel();
        let result = bounded_launch(Instant::now() - SCAN_TIMEOUT, move || {
            let child = spawn(&worker, &directory)?;
            ready.send(child.pid).unwrap();
            wait.recv().unwrap();
            Ok(child)
        });
        assert!(matches!(result, Err(TIMEOUT)));
        let child = pid.recv_timeout(SCAN_TIMEOUT).unwrap();
        release.send(()).unwrap();
        let until = Instant::now() + SCAN_TIMEOUT;
        // SAFETY: signal zero only tests existence of the fixture process.
        while unsafe { libc::kill(child, 0) } == 0 {
            assert!(Instant::now() < until, "late child was not reaped");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!root.path().join("ran").exists());
    }
}
