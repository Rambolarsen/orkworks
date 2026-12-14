use crate::process_job::ProcessJob;
use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::io;
use std::marker::PhantomData;
use std::mem::{size_of, size_of_val};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    DuplicateHandle, GetHandleInformation, DUPLICATE_SAME_ACCESS, ERROR_ACCESS_DENIED,
    ERROR_INSUFFICIENT_BUFFER, HANDLE_FLAG_INHERIT, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Globalization::{
    CompareStringOrdinal, CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, GetExitCodeProcess,
    InitializeProcThreadAttributeList, ResumeThread, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
    PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

pub(in super::super) struct NativeLaunch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    #[cfg(feature = "windows-brain-qualification")]
    pub batch: Option<FixtureBatch>,
}

#[cfg(feature = "windows-brain-qualification")]
#[derive(Clone, Copy)]
pub(in super::super) enum FixtureBatch {
    Codex,
    Claude,
}

#[cfg(feature = "windows-brain-qualification")]
impl FixtureBatch {
    pub(super) fn filename(self) -> &'static str {
        match self {
            Self::Codex => "codex.cmd",
            Self::Claude => "claude.bat",
        }
    }

    fn command_line(self, program: &[u16]) -> io::Result<Vec<u16>> {
        let mut command = command_line(program, &[])?;
        command.pop(); // Append the fixed interpreter operands before the terminator.
        command.extend(r" /D /V:OFF /C .\".encode_utf16());
        command.extend(self.filename().encode_utf16());
        command.push(0);
        Ok(command)
    }
}

struct Leader {
    process: OwnedHandle,
    thread: OwnedHandle,
}

pub(super) struct NativeProcess {
    leader: Option<Leader>,
    helper: Option<Leader>,
    isolated: bool,
    job: ProcessJob,
    assigned: bool,
    resume_attempted: bool,
}

impl NativeProcess {
    pub(super) fn new() -> io::Result<Self> {
        Ok(Self {
            leader: None,
            helper: None,
            isolated: false,
            job: ProcessJob::new()?,
            assigned: false,
            resume_attempted: false,
        })
    }

    pub(super) fn create(launch: &NativeLaunch, stdio: [&OwnedHandle; 3]) -> io::Result<Self> {
        verify_inheritance(stdio, true)?;
        let mut process = Self::new()?;
        process.leader = Some(spawn_suspended(
            launch,
            Some(stdio.map(AsRawHandle::as_raw_handle)),
            None,
            None,
        )?);
        Ok(process)
    }

    pub(super) fn spawn_isolated(
        &mut self,
        launch: &NativeLaunch,
        stdio: [&OwnedHandle; 3],
        observe_suspended: impl FnOnce(&OwnedHandle, &OwnedHandle) -> io::Result<()>,
    ) -> io::Result<()> {
        assert!(!self.isolated && self.leader.is_none());
        verify_inheritance(stdio, false)?;
        self.isolated = true;
        // Use the running test executable as a harmless image. The helper never resumes.
        let helper_launch = NativeLaunch {
            program: std::env::current_exe()?,
            args: Vec::new(),
            cwd: launch.cwd.clone(),
            env: Vec::new(),
            #[cfg(feature = "windows-brain-qualification")]
            batch: None,
        };
        self.helper = Some(spawn_suspended(
            &helper_launch,
            None,
            None,
            Some(self.job.candidate_handle()),
        )?);
        let helper = &self.helper.as_ref().unwrap().process;
        let parent = helper.as_raw_handle();
        let [stdin, stdout, stderr] = stdio;
        let handles = [
            duplicate_into_helper(stdin, helper)?,
            duplicate_into_helper(stdout, helper)?,
            duplicate_into_helper(stderr, helper)?,
        ];
        self.leader = Some(spawn_suspended(launch, Some(handles), Some(parent), None)?);
        let worker = &self.leader.as_ref().unwrap().process;
        observe_suspended(helper, worker)?;
        // The owner still retains the Job and both originals if either operation fails.
        request_exit(helper)?;
        if !wait_for_exit(helper, 1000)? {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "reap Brain candidate helper",
            ));
        }
        self.helper = None;
        Ok(())
    }

    pub(super) fn reap_helper(&mut self) -> io::Result<bool> {
        if let Some(helper) = &self.helper {
            if !wait_for_exit(&helper.process, 0)? {
                return Ok(false);
            }
            self.helper = None;
        }
        Ok(true)
    }

    pub(super) fn assign_job(&mut self) -> io::Result<()> {
        if self.assigned {
            return Err(io::Error::other("candidate Job already assigned"));
        }
        let leader = self
            .leader
            .as_ref()
            .ok_or_else(|| io::Error::other("candidate leader already closed"))?;
        if self.isolated {
            self.job.verify_candidate_membership(&leader.process)?;
        } else {
            self.job.assign_suspended_for_candidate(&leader.process)?;
        }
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

    #[cfg(feature = "windows-brain-qualification")]
    pub(super) fn duplicate_supervisor_handles(
        &self,
        supervisor: &std::process::Child,
    ) -> io::Result<[usize; 3]> {
        if !self.assigned || self.resume_attempted {
            return Err(io::Error::other(
                "supervisor must take custody before resume",
            ));
        }
        // SAFETY: this process and the original Job, worker and supervisor handles
        // remain live through duplication. None of the duplicates is inheritable.
        let sidecar = unsafe { GetCurrentProcess() };
        let mut handles = [0; 3];
        for (source, destination) in [sidecar, self.job.candidate_handle(), self.handle()]
            .into_iter()
            .zip(&mut handles)
        {
            let mut remote = null_mut();
            // SAFETY: source refers to a live handle in this process, and
            // supervisor owns the exact destination process handle.
            if unsafe {
                DuplicateHandle(
                    sidecar,
                    source,
                    supervisor.as_raw_handle(),
                    &mut remote,
                    0,
                    0,
                    DUPLICATE_SAME_ACCESS,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            *destination = remote as usize;
        }
        Ok(handles)
    }

    #[cfg(feature = "windows-brain-qualification")]
    pub(super) fn resume_attempted(&self) -> bool {
        self.resume_attempted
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
        let Some(leader) = &self.leader else {
            return Ok(Some(1));
        };
        if !wait_for_exit(&leader.process, 0)? {
            return Ok(None);
        }
        let mut code = 0;
        // SAFETY: the original process handle is live and code is writable.
        if unsafe { GetExitCodeProcess(leader.process.as_raw_handle(), &mut code) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Some(code))
    }

    pub(super) fn terminate(&self) -> io::Result<()> {
        let leader = self.leader.as_ref().filter(|_| !self.assigned);
        let leader_result = leader.map_or(Ok(()), |leader| request_exit(&leader.process));
        let job_result = self.job.terminate();
        leader_result.and(job_result)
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

fn verify_inheritance(stdio: [&OwnedHandle; 3], inheritable: bool) -> io::Result<()> {
    for handle in stdio {
        let mut flags = 0;
        // SAFETY: the borrowed handle is live and flags is writable.
        if unsafe { GetHandleInformation(handle.as_raw_handle(), &mut flags) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if (flags & HANDLE_FLAG_INHERIT != 0) != inheritable {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unexpected pipe inheritability",
            ));
        }
    }
    Ok(())
}

fn duplicate_into_helper(source: &OwnedHandle, helper: &OwnedHandle) -> io::Result<RawHandle> {
    let mut remote = null_mut();
    // SAFETY: both borrowed handles are live. The duplicate belongs to the
    // helper's handle table and stays there until that process is terminated.
    if unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            source.as_raw_handle(),
            helper.as_raw_handle(),
            &mut remote,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(remote)
}

fn request_exit(process: &OwnedHandle) -> io::Result<()> {
    // SAFETY: this is the exact original process handle.
    if unsafe { TerminateProcess(process.as_raw_handle(), 1) } != 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) && wait_for_exit(process, 0)? {
        return Ok(());
    }
    Err(error)
}

fn wait_for_exit(process: &OwnedHandle, timeout_ms: u32) -> io::Result<bool> {
    // SAFETY: the original process handle is live for the wait.
    match unsafe { WaitForSingleObject(process.as_raw_handle(), timeout_ms) } {
        WAIT_TIMEOUT => Ok(false),
        WAIT_FAILED => Err(io::Error::last_os_error()),
        WAIT_OBJECT_0 => Ok(true),
        _ => Err(io::Error::other("unexpected candidate process wait result")),
    }
}

fn spawn_suspended(
    launch: &NativeLaunch,
    stdio: Option<[RawHandle; 3]>,
    parent: Option<RawHandle>,
    job: Option<RawHandle>,
) -> io::Result<Leader> {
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
    #[cfg(feature = "windows-brain-qualification")]
    let mut command = match launch.batch {
        Some(batch) => batch.command_line(&program)?,
        None => command_line(&program, &launch.args)?,
    };
    #[cfg(not(feature = "windows-brain-qualification"))]
    let mut command = command_line(&program, &launch.args)?;
    program.push(0);
    let mut cwd = wide(launch.cwd.as_os_str())?;
    cwd.push(0);
    let environment = environment_block(&launch.env)?;
    let jobs = job.map(|job| [job]);
    let count =
        u32::from(stdio.is_some()) + u32::from(parent.is_some()) + u32::from(jobs.is_some());
    let mut attributes = LaunchAttributes::new(count)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    if let Some(handles @ [stdin, stdout, stderr]) = stdio.as_ref() {
        if stdin == stdout || stdin == stderr || stdout == stderr {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected distinct standard handles",
            ));
        }
        attributes.add(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles)?;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = *stdin;
        startup.StartupInfo.hStdOutput = *stdout;
        startup.StartupInfo.hStdError = *stderr;
    }
    if let Some(parent) = &parent {
        attributes.add(PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, parent)?;
    }
    if let Some(jobs) = &jobs {
        attributes.add(PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs)?;
    }
    startup.lpAttributeList = attributes.as_mut_ptr();

    // The suspended helper and its worker use the explicit pipes. A
    // detached desktop cannot supply a console from the nominal parent.
    let console_flags = if parent.is_some() || job.is_some() {
        CREATE_NO_WINDOW
    } else {
        0
    };
    let mut child = PROCESS_INFORMATION::default();
    // SAFETY: launch buffers and attribute values outlive CreateProcessW.
    // The command line is writable and child receives the original handles.
    if unsafe {
        CreateProcessW(
            program.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            stdio.is_some().into(),
            CREATE_SUSPENDED
                | CREATE_UNICODE_ENVIRONMENT
                | EXTENDED_STARTUPINFO_PRESENT
                | console_flags,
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
    Ok(unsafe {
        Leader {
            process: OwnedHandle::from_raw_handle(child.hProcess),
            thread: OwnedHandle::from_raw_handle(child.hThread),
        }
    })
}

#[derive(Clone, Copy)]
#[repr(align(16))]
struct AttributeStorage {
    _bytes: [u8; 16],
}

struct LaunchAttributes<'a> {
    storage: Vec<AttributeStorage>,
    _values: PhantomData<&'a RawHandle>,
}

impl<'a> LaunchAttributes<'a> {
    fn new(count: u32) -> io::Result<Self> {
        let mut size = 0;
        // SAFETY: a null attribute list requests the size for count attributes.
        let result = unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size) };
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
        // SAFETY: the storage has Windows x64 heap alignment and at least the requested size.
        if unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), count, 0, &mut size)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            storage,
            _values: PhantomData,
        })
    }

    fn add<T>(&mut self, attribute: u32, value: &'a T) -> io::Result<()> {
        // SAFETY: this list is initialized; callers supply the correctly typed
        // value for each attribute. The borrowed value outlives this list.
        if unsafe {
            UpdateProcThreadAttribute(
                self.as_mut_ptr(),
                0,
                attribute as usize,
                std::ptr::from_ref(value).cast(),
                size_of_val(value),
                null_mut(),
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn as_mut_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_mut_ptr().cast()
    }
}

impl Drop for LaunchAttributes<'_> {
    fn drop(&mut self) {
        // SAFETY: this allocation holds a successfully initialized attribute list.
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
