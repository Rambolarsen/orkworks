use crate::process_job::ProcessJob;
use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::io;
use std::mem::{size_of, size_of_val};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    GetHandleInformation, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, HANDLE_FLAG_INHERIT,
    WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Globalization::{
    CompareStringOrdinal, CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, ResumeThread, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

pub(in super::super) struct NativeLaunch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
}

struct Leader {
    process: OwnedHandle,
    thread: OwnedHandle,
}

pub(super) struct NativeProcess {
    leader: Option<Leader>,
    job: ProcessJob,
    assigned: bool,
    resume_attempted: bool,
}

impl NativeProcess {
    pub(super) fn create(launch: &NativeLaunch, stdio: [&OwnedHandle; 3]) -> io::Result<Self> {
        if !launch.program.is_absolute()
            || !launch
                .program
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
            || !launch.cwd.is_absolute()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected an absolute executable and working directory",
            ));
        }
        let mut program = wide(launch.program.as_os_str())?;
        let mut command = command_line(&program, &launch.args)?;
        program.push(0);
        let mut cwd = wide(launch.cwd.as_os_str())?;
        cwd.push(0);
        let environment = environment_block(&launch.env)?;
        let [stdin, stdout, stderr] = stdio.map(AsRawHandle::as_raw_handle);
        let handles = [stdin, stdout, stderr];
        let mut attributes = HandleList::new(&handles)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = stdin;
        startup.StartupInfo.hStdOutput = stdout;
        startup.StartupInfo.hStdError = stderr;
        startup.lpAttributeList = attributes.as_mut_ptr();

        let job = ProcessJob::new()?;
        let mut child = PROCESS_INFORMATION::default();
        // SAFETY: all UTF-16 inputs are terminated, command is writable, and the
        // live attribute list permits exactly the three owned standard handles.
        // STARTUPINFOEXW starts with STARTUPINFOW and child is writable.
        if unsafe {
            CreateProcessW(
                program.as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                1,
                CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
                environment.as_ptr().cast(),
                cwd.as_ptr(),
                std::ptr::from_ref(&startup).cast(),
                &mut child,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful creation transfers both original kernel handles.
        let leader = unsafe {
            Leader {
                process: OwnedHandle::from_raw_handle(child.hProcess),
                thread: OwnedHandle::from_raw_handle(child.hThread),
            }
        };
        Ok(Self {
            leader: Some(leader),
            job,
            assigned: false,
            resume_attempted: false,
        })
    }

    pub(super) fn assign_job(&mut self) -> io::Result<()> {
        if self.assigned {
            return Err(io::Error::other("candidate Job already assigned"));
        }
        let leader = self
            .leader
            .as_ref()
            .ok_or_else(|| io::Error::other("candidate leader already closed"))?;
        self.job.assign_suspended_for_candidate(&leader.process)?;
        self.assigned = true;
        Ok(())
    }

    pub(super) fn handle(&self) -> RawHandle {
        self.leader
            .as_ref()
            .expect("candidate launch still owns its leader")
            .process
            .as_raw_handle()
    }

    pub(super) fn resume(&mut self) -> io::Result<()> {
        if !self.assigned {
            return Err(io::Error::other("candidate Job has not been assigned"));
        }
        let leader = self
            .leader
            .as_ref()
            .ok_or_else(|| io::Error::other("candidate leader already closed"))?;
        if std::mem::replace(&mut self.resume_attempted, true) {
            return Err(io::Error::other("candidate resume already attempted"));
        }
        // SAFETY: this live thread handle came from CREATE_SUSPENDED above.
        match unsafe { ResumeThread(leader.thread.as_raw_handle()) } {
            1 => Ok(()),
            u32::MAX => Err(io::Error::last_os_error()),
            _ => Err(io::Error::other(
                "unexpected candidate thread suspension state",
            )),
        }
    }

    pub(super) fn exit_code(&self) -> io::Result<Option<u32>> {
        let process = self.handle();
        // SAFETY: the candidate still owns this live process handle.
        match unsafe { WaitForSingleObject(process, 0) } {
            WAIT_TIMEOUT => Ok(None),
            WAIT_FAILED => Err(io::Error::last_os_error()),
            WAIT_OBJECT_0 => {
                let mut code = 0;
                // SAFETY: the original process handle is live and code is writable.
                if unsafe { GetExitCodeProcess(process, &mut code) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(Some(code))
            }
            _ => Err(io::Error::other("unexpected candidate leader wait result")),
        }
    }

    pub(super) fn terminate(&self) -> io::Result<()> {
        if self.assigned {
            return self.job.terminate();
        }
        let Some(leader) = &self.leader else {
            return Ok(());
        };
        // SAFETY: this is the exact original candidate process handle.
        if unsafe { TerminateProcess(leader.process.as_raw_handle(), 1) } != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        // TerminateProcess can report access denied if the leader already exited.
        if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32)
            && matches!(self.exit_code(), Ok(Some(_)))
        {
            return Ok(());
        }
        Err(error)
    }

    /// Close both original handles after the owner has observed leader exit.
    pub(super) fn close_leader(&mut self) {
        self.leader = None;
    }

    pub(super) fn active_processes(&self) -> io::Result<u32> {
        self.job.active_processes()
    }
}

impl Drop for NativeProcess {
    fn drop(&mut self) {
        // The Job has kill-on-close. An unassigned child needs a direct emergency
        // termination request. The owner must still perform checked settlement.
        if !self.assigned && self.leader.is_some() {
            let _ = self.terminate();
        }
    }
}

#[derive(Clone, Copy)]
#[repr(align(16))]
struct AttributeStorage {
    _bytes: [u8; 16],
}

struct HandleList<'a> {
    storage: Vec<AttributeStorage>,
    _handles: &'a [RawHandle; 3],
}

impl<'a> HandleList<'a> {
    fn new(handles: &'a [RawHandle; 3]) -> io::Result<Self> {
        if handles[0] == handles[1] || handles[0] == handles[2] || handles[1] == handles[2] {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected distinct candidate standard handles",
            ));
        }
        for &handle in handles {
            let mut flags = 0;
            // SAFETY: the supplied handle is borrowed from OwnedHandle; flags is writable.
            if unsafe { GetHandleInformation(handle, &mut flags) } == 0 {
                return Err(io::Error::last_os_error());
            }
            if flags & HANDLE_FLAG_INHERIT == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "candidate standard handle is not inheritable",
                ));
            }
        }

        let mut size = 0;
        // SAFETY: a null attribute list requests the required size for one attribute.
        let result = unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size) };
        let error = io::Error::last_os_error();
        if result != 0
            || size == 0
            || error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
        {
            return Err(error);
        }
        let mut storage = vec![
            AttributeStorage { _bytes: [0; 16] };
            size.div_ceil(size_of::<AttributeStorage>())
        ];
        // SAFETY: storage has Windows x64 heap alignment and at least the requested size.
        if unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), 1, 0, &mut size)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut list = Self {
            storage,
            _handles: handles,
        };
        // SAFETY: the list is initialized, and the handle-array borrow outlives it.
        if unsafe {
            UpdateProcThreadAttribute(
                list.as_mut_ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                size_of_val(handles),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(list)
    }

    fn as_mut_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_mut_ptr().cast()
    }
}

impl Drop for HandleList<'_> {
    fn drop(&mut self) {
        // SAFETY: the allocation holds a successfully initialized attribute list.
        unsafe { DeleteProcThreadAttributeList(self.as_mut_ptr()) };
    }
}

fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
    let value: Vec<_> = value.encode_wide().collect();
    if value.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "embedded NUL in Windows launch input",
        ));
    }
    Ok(value)
}

fn command_line(program: &[u16], args: &[OsString]) -> io::Result<Vec<u16>> {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    if program.contains(&QUOTE) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "quote in Windows executable path",
        ));
    }

    // argv[0] takes the path literally with quotes for whitespace. The remaining
    // arguments follow Windows C startup quoting and backslash rules.
    let mut command = vec![QUOTE];
    command.extend_from_slice(program);
    command.push(QUOTE);
    for arg in args {
        command.extend([b' ' as u16, QUOTE]);
        let mut slashes = 0;
        for unit in wide(arg)? {
            if unit == SLASH {
                slashes += 1;
                continue;
            }
            let escaped = if unit == QUOTE { slashes + 1 } else { 0 };
            command.extend(std::iter::repeat_n(SLASH, slashes + escaped));
            command.push(unit);
            slashes = 0;
        }
        command.extend(std::iter::repeat_n(SLASH, slashes * 2));
        command.push(QUOTE);
    }
    command.push(0);
    Ok(command)
}

fn environment_block(vars: &[(OsString, OsString)]) -> io::Result<Vec<u16>> {
    const EQUALS: u16 = b'=' as u16;
    const COLON: u16 = b':' as u16;
    let mut sorted: Vec<(Vec<u16>, Vec<u16>)> = Vec::with_capacity(vars.len());
    'vars: for (name, value) in vars {
        let name = wide(name)?;
        // Windows can represent per-drive current directories as names like =C:.
        let drive = matches!(name.as_slice(), [EQUALS, letter, COLON] if u8::try_from(*letter).is_ok_and(|letter| letter.is_ascii_alphabetic()));
        if !drive && (name.is_empty() || name.contains(&EQUALS)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid Windows environment variable name",
            ));
        }
        let value = wide(value)?;

        // Binary insertion keeps ordinal order and lets later values replace an
        // earlier case-insensitive match, with any comparison failure propagated.
        let (mut start, mut end) = (0, sorted.len());
        while start < end {
            let mid = start + (end - start) / 2;
            match compare_names(&sorted[mid].0, &name)? {
                Ordering::Less => start = mid + 1,
                Ordering::Greater => end = mid,
                Ordering::Equal => {
                    sorted[mid] = (name, value);
                    continue 'vars;
                }
            }
        }
        sorted.insert(start, (name, value));
    }

    let mut block = Vec::new();
    for (name, value) in sorted {
        block.extend(name);
        block.push(EQUALS);
        block.extend(value);
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

fn compare_names(first: &[u16], second: &[u16]) -> io::Result<Ordering> {
    let first_len = i32::try_from(first.len()).map_err(io::Error::other)?;
    let second_len = i32::try_from(second.len()).map_err(io::Error::other)?;
    // SAFETY: each pointer refers to the corresponding number of readable UTF-16 units.
    match unsafe { CompareStringOrdinal(first.as_ptr(), first_len, second.as_ptr(), second_len, 1) }
    {
        CSTR_LESS_THAN => Ok(Ordering::Less),
        CSTR_EQUAL => Ok(Ordering::Equal),
        CSTR_GREATER_THAN => Ok(Ordering::Greater),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn command_line_preserves_windows_arguments() {
        let program: Vec<_> = r"C:\Program Files\分析.exe".encode_utf16().collect();
        let args = ["", "simple", "a\tb", r#"a\"b"#, "C:\\has space\\", "☃"].map(OsString::from);
        let actual = command_line(&program, &args).unwrap();
        let expected: Vec<_> =
            "\"C:\\Program Files\\分析.exe\" \"\" \"simple\" \"a\tb\" \"a\\\\\\\"b\" \"C:\\has space\\\\\" \"☃\"\0"
                .encode_utf16()
                .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn command_line_rejects_embedded_nul() {
        let program: Vec<_> = r"C:\fixture.exe".encode_utf16().collect();
        assert!(command_line(&program, &[OsString::from("bad\0arg")]).is_err());
    }

    #[test]
    fn explicit_environment_is_sorted_and_double_terminated() {
        let vars = [("z", "雪=85"), ("B", ""), ("a", "alpha")]
            .map(|(name, value)| (OsString::from(name), OsString::from(value)));
        let expected: Vec<_> = "a=alpha\0B=\0z=雪=85\0\0".encode_utf16().collect();
        assert_eq!(environment_block(&vars).unwrap(), expected);
        assert_eq!(environment_block(&[]).unwrap(), [0, 0]);
    }
}
