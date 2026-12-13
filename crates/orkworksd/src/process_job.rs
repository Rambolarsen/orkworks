//! Own a suspended process tree before allowing configured code to run.
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::process::Child;
use windows_sys::Win32::Foundation::{
    INVALID_HANDLE_VALUE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::{
    Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    },
    JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    },
    Threading::{
        GetExitCodeProcess, OpenThread, ResumeThread, WaitForSingleObject, THREAD_SUSPEND_RESUME,
    },
};

pub(crate) struct ProcessJob(OwnedHandle);

impl ProcessJob {
    pub(crate) fn new() -> io::Result<Self> {
        // SAFETY: null attributes/name request a private, non-inheritable job.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful creation transfers one valid, owned handle.
        let job = Self(unsafe { OwnedHandle::from_raw_handle(handle) });
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the live job and correctly sized initialized limits remain valid throughout.
        if unsafe {
            SetInformationJobObject(
                job.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    pub(crate) fn attach_and_resume(&self, child: &Child) -> io::Result<()> {
        self.attach_and_resume_with(child, || Ok(()))
    }

    /// Run the ownership/identity gate after job assignment and thread lookup,
    /// immediately before the owned suspended thread can start executing.
    pub(crate) fn attach_and_resume_with(
        &self,
        child: &Child,
        before_resume: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        self.attach_and_resume_raw(child.as_raw_handle(), child.id(), before_resume)
    }

    /// Attach a suspended process handle/ID to this job, run the ownership gate,
    /// and resume its initial thread.
    pub(crate) fn attach_and_resume_raw(
        &self,
        process_handle: RawHandle,
        process_id: u32,
        before_resume: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        #[cfg(test)]
        #[cfg(test)]
        if ASSIGNMENT_FAILURE.with(|failure| failure.get()) {
            return Err(io::Error::from_raw_os_error(5)); // ERROR_ACCESS_DENIED
        }
        // SAFETY: both handles are live and owned, and child was spawned suspended.
        if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process_handle) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // Rust Child exposes the process handle, but not its initial thread.
        // Enumerate that suspended process's thread; no configured code has run yet.
        // SAFETY: TH32CS_SNAPTHREAD takes no pointers and ignores the process ID.
        let handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful snapshot creation returns one owned kernel handle.
        let threads = unsafe { OwnedHandle::from_raw_handle(handle) };
        let mut entry = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        // SAFETY: entry is writable with the required dwSize, and the snapshot is live.
        let mut found = unsafe { Thread32First(threads.as_raw_handle(), &mut entry) };
        while found != 0 {
            if entry.th32OwnerProcessID == process_id {
                // SAFETY: use only the thread belonging to our still-owned suspended child.
                let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
                if thread.is_null() {
                    return Err(io::Error::last_os_error());
                }
                // SAFETY: OpenThread returned a fresh owned handle.
                let thread = unsafe { OwnedHandle::from_raw_handle(thread) };
                before_resume()?;
                // SAFETY: this handle has THREAD_SUSPEND_RESUME access.
                return match unsafe { ResumeThread(thread.as_raw_handle()) } {
                    1 => Ok(()),
                    u32::MAX => Err(io::Error::last_os_error()),
                    _ => Err(io::Error::other(
                        "unexpected provider thread suspension state",
                    )),
                };
            }
            entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
            // SAFETY: entry and snapshot remain valid for enumeration.
            found = unsafe { Thread32Next(threads.as_raw_handle(), &mut entry) };
        }
        Err(io::Error::other("suspended provider thread unavailable"))
    }

    pub(crate) fn terminate(&self) -> io::Result<()> {
        // SAFETY: the owned job includes only this invocation's process tree.
        if unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    #[cfg(all(
        target_arch = "x86_64",
        any(test, feature = "windows-brain-qualification")
    ))]
    pub(crate) fn assign_suspended_for_candidate(&self, process: &OwnedHandle) -> io::Result<()> {
        #[cfg(test)]
        if ASSIGNMENT_FAILURE.with(|failure| failure.get()) {
            return Err(io::Error::from_raw_os_error(5)); // ERROR_ACCESS_DENIED
        }
        // SAFETY: both handles are live and owned, and the candidate is suspended.
        if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process.as_raw_handle()) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    #[cfg(all(
        target_arch = "x86_64",
        any(test, feature = "windows-brain-qualification")
    ))]
    pub(crate) fn candidate_handle(&self) -> RawHandle {
        self.0.as_raw_handle()
    }

    #[cfg(all(
        target_arch = "x86_64",
        any(test, feature = "windows-brain-qualification")
    ))]
    pub(crate) fn verify_candidate_membership(&self, process: &OwnedHandle) -> io::Result<()> {
        use windows_sys::Win32::System::JobObjects::IsProcessInJob;

        #[cfg(test)]
        if ASSIGNMENT_FAILURE.with(|failure| failure.get()) {
            return Err(io::Error::from_raw_os_error(5)); // ERROR_ACCESS_DENIED
        }
        let mut member = 0;
        // SAFETY: both original handles are live, and member is writable.
        if unsafe {
            IsProcessInJob(
                process.as_raw_handle(),
                self.candidate_handle(),
                &mut member,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if member == 0 {
            return Err(io::Error::other("suspended candidate is outside its Job"));
        }
        Ok(())
    }

    #[cfg(all(
        target_arch = "x86_64",
        any(test, feature = "windows-brain-qualification")
    ))]
    pub(crate) fn active_processes(&self) -> io::Result<u32> {
        active_processes_for_job(std::os::windows::io::AsHandle::as_handle(&self.0))
    }
}

#[cfg(all(
    target_arch = "x86_64",
    any(test, feature = "windows-brain-qualification")
))]
pub(crate) fn active_processes_for_job(
    job: std::os::windows::io::BorrowedHandle<'_>,
) -> io::Result<u32> {
    use windows_sys::Win32::System::JobObjects::{
        JobObjectBasicAccountingInformation, QueryInformationJobObject,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    };

    let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
    // SAFETY: the Job handle is live and accounting points to a writable buffer of the required size.
    if unsafe {
        QueryInformationJobObject(
            job.as_raw_handle(),
            JobObjectBasicAccountingInformation,
            std::ptr::from_mut(&mut accounting).cast(),
            std::mem::size_of_val(&accounting) as u32,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(accounting.ActiveProcesses)
}

/// Observe whether the owned child has exited successfully without reaping it.
pub(crate) fn peek_exit(child: &Child) -> io::Result<Option<bool>> {
    // SAFETY: Child owns a live process handle for its entire lifetime.
    match unsafe { WaitForSingleObject(child.as_raw_handle(), 0) } {
        WAIT_TIMEOUT => Ok(None),
        WAIT_FAILED => Err(io::Error::last_os_error()),
        WAIT_OBJECT_0 => {
            let mut exit_code = 0;
            // SAFETY: the child process handle is live, signaled, and exit_code is writable.
            if unsafe { GetExitCodeProcess(child.as_raw_handle(), &mut exit_code) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Some(exit_code == 0))
        }
        _ => Err(io::Error::other("unexpected child process wait result")),
    }
}

// Native assignment denial cannot be forced portably with a valid owned child.
// Inject only that result; the fixture still spawns and cleans a real suspended child.
#[cfg(test)]
thread_local! { static ASSIGNMENT_FAILURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
#[cfg(test)]
pub(crate) fn fail_assignment_for_test() -> impl Drop {
    struct Guard(std::marker::PhantomData<std::rc::Rc<()>>);
    impl Drop for Guard {
        fn drop(&mut self) {
            ASSIGNMENT_FAILURE.with(|failure| failure.set(false));
        }
    }
    ASSIGNMENT_FAILURE.with(|failure| failure.set(true));
    Guard(std::marker::PhantomData)
}
