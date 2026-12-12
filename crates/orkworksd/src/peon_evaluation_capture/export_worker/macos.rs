use super::super::{private_export::PreparedExport, MAX_PACKET_BYTES};
use std::{
    fs::File,
    io::{self, Read, Write},
    mem::{size_of, MaybeUninit},
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::fs::MetadataExt,
    },
    path::Path,
    time::{Duration, Instant},
};

const PATH_LIMIT: usize = 4096;
const INPUT_DEADLINE: Duration = Duration::from_secs(30);

fn unavailable() -> io::Error {
    io::Error::other("Private capture export unavailable")
}

/// Accept real pipes and the connected AF_UNIX stream socketpairs that
/// Node/libuv uses for stdio; never read ordinary files or an interactive TTY.
fn private_stream(file: &File) -> io::Result<()> {
    let mode = file.metadata()?.mode() & libc::S_IFMT as u32;
    if mode == libc::S_IFIFO as u32 {
        return Ok(());
    }
    if mode != libc::S_IFSOCK as u32 {
        return Err(unavailable());
    }
    let mut kind: libc::c_int = 0;
    let mut kind_len = size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: live socket fd, valid writable c_int and size.
    if unsafe {
        libc::getsockopt(
            file.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_TYPE,
            (&mut kind as *mut libc::c_int).cast(),
            &mut kind_len,
        )
    } != 0
        || kind_len as usize != size_of::<libc::c_int>()
        || kind != libc::SOCK_STREAM
    {
        return Err(unavailable());
    }
    let mut address = MaybeUninit::<libc::sockaddr_storage>::zeroed();
    let mut length = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    // SAFETY: valid live socket fd and aligned, initialized-size sockaddr buffer.
    if unsafe { libc::getpeername(file.as_raw_fd(), address.as_mut_ptr().cast(), &mut length) } != 0
        || length < 2
    {
        return Err(unavailable());
    }
    // SAFETY: zeroed storage was initialized and getpeername succeeded.
    if unsafe { address.assume_init() }.ss_family as libc::c_int != libc::AF_UNIX {
        return Err(unavailable());
    }
    Ok(())
}

fn duplicate_stream(fd: RawFd) -> io::Result<File> {
    // SAFETY: dup checks the inherited fd and returns a newly owned fd on success.
    let fd = unsafe { libc::dup(fd) };
    if fd < 0 {
        return Err(unavailable());
    }
    // SAFETY: the successful dup is adopted exactly once.
    let file = unsafe { File::from_raw_fd(fd) };
    private_stream(&file)?;
    Ok(file)
}

/// A single absolute deadline across path, packet, commit and EOF, even
/// when the parent writes a partial frame or remains alive without progress.
struct TimedInput {
    file: File,
    deadline: Instant,
}

impl Read for TimedInput {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        loop {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let mut poll = libc::pollfd {
                fd: self.file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let millis = remaining
                .as_millis()
                .saturating_add(1)
                .min(i32::MAX as u128) as i32;
            // SAFETY: one initialized pollfd for a live descriptor.
            let ready = unsafe { libc::poll(&mut poll, 1, millis) };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if ready == 0 {
                continue;
            }
            if Instant::now() >= self.deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if poll.revents & libc::POLLNVAL != 0 {
                return Err(unavailable());
            }
            // The helper is the only reader; poll readiness/HUP permits a
            // bounded read (or EOF) without buffering another full frame.
            return self.file.read(bytes);
        }
    }
}

fn read_frame(input: &mut impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut header = [0u8; 4];
    input.read_exact(&mut header)?;
    let length = u32::from_be_bytes(header) as usize;
    if length == 0 || length > limit {
        return Err(unavailable());
    }
    let mut bytes = vec![0; length];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn marker(output: &mut impl Write, byte: u8) -> io::Result<()> {
    output.write_all(&[byte])?;
    output.flush()
}

fn execute(input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    let target = String::from_utf8(read_frame(input, PATH_LIMIT)?).map_err(|_| unavailable())?;
    let prepared = PreparedExport::prepare(Path::new(&target))?;
    // Legacy clients expect P and close the pipe here, before packet transfer.
    marker(output, b'Q')?;

    let packet = read_frame(input, MAX_PACKET_BYTES)?;
    if std::str::from_utf8(&packet).is_err()
        || !serde_json::from_slice::<serde_json::Value>(&packet)
            .is_ok_and(|value| value.is_object())
    {
        return Err(unavailable());
    }
    prepared.publish(&packet, || {
        // The writer has verified its empty stage. R acknowledges the packet
        // in memory. No packet write without an explicit C followed by EOF.
        let mut commit = [0];
        marker(output, b'R').is_ok()
            && input.read_exact(&mut commit).is_ok()
            && commit[0] == b'C'
            && input.read(&mut commit).is_ok_and(|received| received == 0)
    })
}

fn serve(input: &mut impl Read, output: &mut impl Write) -> bool {
    match execute(input, output) {
        Ok(()) => {
            // Publication already happened. A vanished acknowledgement must
            // not send F or imply the owner copy can be retried.
            marker(output, b'S').is_ok()
        }
        Err(_) => {
            let _ = marker(output, b'F');
            false
        }
    }
}

pub(super) fn run() -> bool {
    let deadline = Instant::now() + INPUT_DEADLINE;
    let (Ok(file), Ok(mut output)) = (
        duplicate_stream(libc::STDIN_FILENO),
        duplicate_stream(libc::STDOUT_FILENO),
    ) else {
        return false;
    };
    serve(&mut TimedInput { file, deadline }, &mut output)
}

#[cfg(test)]
mod tests;
