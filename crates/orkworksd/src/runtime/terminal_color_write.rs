use super::terminal_color::TerminalColorBinding;
use super::terminal_color_queries::ColorQuery;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};

pub(super) struct FixedColorReply([u8; 25]);

impl FixedColorReply {
    pub(super) fn for_query(binding: TerminalColorBinding, query: ColorQuery) -> Option<Self> {
        let [foreground, background] = binding.reply_palette?.colors(binding.mode);
        let (digit, channels) = match query {
            ColorQuery::Foreground => (b'0', foreground),
            ColorQuery::Background => (b'1', background),
        };
        let mut reply = *b"\x1b]10;rgb:0000/0000/0000\x1b\\";
        reply[3] = digit;
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for (channel, offset) in channels.into_iter().zip([9, 14, 19]) {
            let hi = HEX[usize::from(channel >> 4)];
            let lo = HEX[usize::from(channel & 0x0f)];
            reply[offset..offset + 4].copy_from_slice(&[hi, lo, hi, lo]);
        }
        Some(Self(reply))
    }
}

/// Preparation changes the shared open file description for this PTY only.
/// Its owner must keep all reader and ordinary writer I/O compatible with
/// nonblocking operation for the lifetime of the runtime.
pub(super) struct NonblockingPty(OwnedFd);

impl NonblockingPty {
    pub(super) fn prepare(master: BorrowedFd<'_>) -> io::Result<Self> {
        let fd = master.try_clone_to_owned()?;
        let flags = status_flags(fd.as_fd())?;
        // SAFETY: fd remains owned throughout the call.
        if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(fd))
    }

    /// Make one bounded attempt. Full acceptance by the OS does not prove
    /// child receipt. A short write, EAGAIN or interruption is never retried.
    pub(super) fn try_reply(
        &mut self,
        reply: &FixedColorReply,
        still_eligible: impl FnOnce() -> bool,
    ) -> bool {
        if !status_flags(self.0.as_fd()).is_ok_and(|flags| flags & libc::O_NONBLOCK != 0)
            || !is_raw_no_echo(self.0.as_fd())
            || !still_eligible()
        {
            return false;
        }
        // SAFETY: The owned nonblocking PTY remains open, and the fixed
        // buffer contains reply.0.len() initialized bytes for the whole call.
        let written =
            unsafe { libc::write(self.0.as_raw_fd(), reply.0.as_ptr().cast(), reply.0.len()) };
        written == reply.0.len() as isize
    }
}

fn status_flags(fd: BorrowedFd<'_>) -> io::Result<libc::c_int> {
    // SAFETY: BorrowedFd keeps the descriptor open through F_GETFL.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(flags)
}

fn is_raw_no_echo(fd: BorrowedFd<'_>) -> bool {
    let mut mode = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: tcgetattr takes a live descriptor and writable termios storage.
    if unsafe { libc::tcgetattr(fd.as_raw_fd(), mode.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: tcgetattr returned success and initialized the storage.
    let mode = unsafe { mode.assume_init() };
    // Darwin's cfmakeraw sets IGNBRK. Ignoring a break condition cannot
    // transform the fixed ASCII reply bytes.
    let input = libc::BRKINT
        | libc::PARMRK
        | libc::ISTRIP
        | libc::INLCR
        | libc::IGNCR
        | libc::ICRNL
        | libc::IXON
        | libc::IXOFF;
    let local = libc::ECHO | libc::ECHONL | libc::ICANON | libc::ISIG | libc::IEXTEN;
    mode.c_iflag & input == 0
        && mode.c_lflag & local == 0
        && mode.c_cflag & (libc::CSIZE | libc::PARENB) == libc::CS8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::terminal_color::{TerminalColorMode, TerminalColorReplyPalette};
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
    use std::time::{Duration, Instant};

    const REPLY: &[u8; 25] = b"\x1b]11;rgb:f7f7/f8f8/f9f9\x1b\\";

    fn pty() -> (File, File) {
        let mut master = -1;
        let mut slave = -1;
        // SAFETY: The outputs refer to writable integers; null requests default
        // tty options and no pathname. On success both descriptors are owned.
        let result = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        assert_eq!(result, 0, "{}", io::Error::last_os_error());
        // SAFETY: openpty succeeded and returned two independent owned handles.
        unsafe {
            (
                File::from(OwnedFd::from_raw_fd(master)),
                File::from(OwnedFd::from_raw_fd(slave)),
            )
        }
    }

    fn set_line_discipline(fd: BorrowedFd<'_>, raw: bool, echo: bool) {
        // SAFETY: The buffer is initialized by tcgetattr on success.
        let mut storage = std::mem::MaybeUninit::<libc::termios>::uninit();
        assert_eq!(
            unsafe { libc::tcgetattr(fd.as_raw_fd(), storage.as_mut_ptr()) },
            0
        );
        // SAFETY: tcgetattr returned success.
        let mut mode = unsafe { storage.assume_init() };
        if raw {
            // SAFETY: mode is an initialized termios structure.
            unsafe { libc::cfmakeraw(&mut mode) };
            mode.c_cc[libc::VMIN] = 1;
            mode.c_cc[libc::VTIME] = 0;
        } else {
            mode.c_lflag |= libc::ICANON;
        }
        if echo {
            mode.c_lflag |= libc::ECHO;
        }
        // SAFETY: fd is live and mode remains valid for the call.
        assert_eq!(
            unsafe { libc::tcsetattr(fd.as_raw_fd(), libc::TCSANOW, &mode) },
            0
        );
    }

    fn set_nonblocking(fd: BorrowedFd<'_>, nonblocking: bool) {
        let flags = status_flags(fd).unwrap();
        let flags = if nonblocking {
            flags | libc::O_NONBLOCK
        } else {
            flags & !libc::O_NONBLOCK
        };
        // SAFETY: fd remains open through the call.
        assert_eq!(
            unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags) },
            0
        );
    }

    fn read_bytes<const N: usize>(pty: &mut File) -> [u8; N] {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut bytes = [0; N];
        let mut offset = 0;
        while offset < bytes.len() {
            assert!(Instant::now() < deadline, "timed out reading raw PTY bytes");
            match pty.read(&mut bytes[offset..]) {
                Ok(count) if count > 0 => offset += count,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                result => panic!("unexpected PTY read: {result:?}"),
            }
        }
        bytes
    }

    fn make_reply(mode: TerminalColorMode, query: ColorQuery) -> FixedColorReply {
        FixedColorReply::for_query(
            TerminalColorBinding {
                mode,
                reply_palette: Some(TerminalColorReplyPalette::PhosphorV1),
            },
            query,
        )
        .unwrap()
    }

    #[test]
    fn terminal_color_native_writer_formats_only_the_bound_palette() {
        for (mode, query, expected) in [
            (
                TerminalColorMode::Light,
                ColorQuery::Foreground,
                b"\x1b]10;rgb:1f1f/2323/2828\x1b\\",
            ),
            (TerminalColorMode::Light, ColorQuery::Background, REPLY),
            (
                TerminalColorMode::Dark,
                ColorQuery::Foreground,
                b"\x1b]10;rgb:c9c9/cece/d6d6\x1b\\",
            ),
            (
                TerminalColorMode::Dark,
                ColorQuery::Background,
                b"\x1b]11;rgb:1111/1313/1919\x1b\\",
            ),
        ] {
            assert_eq!(&make_reply(mode, query).0, expected);
        }
        assert!(FixedColorReply::for_query(
            TerminalColorBinding {
                mode: TerminalColorMode::Dark,
                reply_palette: None,
            },
            ColorQuery::Background
        )
        .is_none());
    }

    #[test]
    fn terminal_color_native_writer_rechecks_line_discipline_at_dispatch() {
        let (mut master, mut slave) = pty();
        let mut reader = master.try_clone().unwrap();
        let mut writer = NonblockingPty::prepare(master.as_fd()).unwrap();
        assert_ne!(status_flags(reader.as_fd()).unwrap() & libc::O_NONBLOCK, 0);
        set_nonblocking(slave.as_fd(), true);
        set_line_discipline(slave.as_fd(), true, false);
        slave.write_all(b"output").unwrap();
        assert_eq!(&read_bytes(&mut reader), b"output");
        master.write_all(b"typed").unwrap();
        assert_eq!(&read_bytes(&mut slave), b"typed");
        let reply = make_reply(TerminalColorMode::Light, ColorQuery::Background);
        assert!(!writer.try_reply(&reply, || false));
        let mut unexpected = [0];
        assert_eq!(
            slave.read(&mut unexpected).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert!(writer.try_reply(&reply, || true));
        assert_eq!(&read_bytes(&mut slave), REPLY);

        // The same PTY changes discipline between fresh queries.
        set_line_discipline(slave.as_fd(), false, true);
        assert!(
            !writer.try_reply(&reply, || true),
            "canonical input must receive no reply"
        );
        set_line_discipline(slave.as_fd(), true, true);
        assert!(
            !writer.try_reply(&reply, || true),
            "echoing input must receive no reply"
        );
        set_line_discipline(slave.as_fd(), true, false);
        let resumed = make_reply(TerminalColorMode::Dark, ColorQuery::Foreground);
        assert!(writer.try_reply(&resumed, || true));
        assert_eq!(&read_bytes(&mut slave), &resumed.0);
        set_nonblocking(master.as_fd(), false);
        assert!(
            !writer.try_reply(&reply, || true),
            "a blocking master must receive no reply"
        );
    }

    #[test]
    fn terminal_color_native_writer_drops_immediately_when_master_is_saturated() {
        let (mut master, slave) = pty();
        let mut writer = NonblockingPty::prepare(master.as_fd()).unwrap();
        assert_ne!(status_flags(master.as_fd()).unwrap() & libc::O_NONBLOCK, 0);
        set_line_discipline(slave.as_fd(), true, false);
        let (finished, completion) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let limit = Instant::now() + Duration::from_secs(2);
            let mut last_progress = Instant::now();
            loop {
                assert!(Instant::now() < limit, "test must saturate the PTY");
                match master.write(&[b'x']) {
                    Ok(1) => last_progress = Instant::now(),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        // The kernel can still move queued bytes into the slave
                        // receive buffer even with no reader draining it.
                        if last_progress.elapsed() >= Duration::from_millis(20) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    result => panic!("unexpected saturation result: {result:?}"),
                }
            }
            let reply = make_reply(TerminalColorMode::Light, ColorQuery::Background);
            assert!(!writer.try_reply(&reply, || true));
            let _ = finished.send(());
        });
        // A regression must fail the test even if the write never returns.
        // The test can report the timeout and close its slave independently.
        assert_ne!(
            completion.recv_timeout(Duration::from_secs(3)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout),
            "PTY writer blocked instead of dropping a saturated reply"
        );
        worker.join().unwrap();
    }
}
