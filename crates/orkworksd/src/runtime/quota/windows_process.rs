//! Invocation-owned Windows stdio quota exchanges.
use super::QuotaWindow;
use crate::probe_process::windows_pipe::{capture_pipe, input_pipe};
use crate::process_job::ProcessJob;
use std::future::Future;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio::net::windows::named_pipe::NamedPipeServer;
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

struct JobChild {
    child: Child,
    job: Option<ProcessJob>,
}

impl JobChild {
    fn stop(&mut self) -> bool {
        let Some(job) = self.job.take() else {
            return false;
        };
        let accepted = job.terminate().is_ok();
        // Also cover an owned suspended child whose assignment failed.
        let _ = self.child.kill();
        drop(job);
        accepted
    }
}

impl Drop for JobChild {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(crate) fn inherit_windows_environment(command: &mut Command) {
    for key in [
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "APPDATA",
        "LOCALAPPDATA",
        "SYSTEMROOT",
        "WINDIR",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
}

pub(crate) async fn exchange<F, Fut>(
    mut command: Command,
    timeout: Duration,
    read: F,
) -> Option<Vec<QuotaWindow>>
where
    F: FnOnce(NamedPipeServer, NamedPipeServer) -> Fut,
    Fut: Future<Output = Option<Vec<QuotaWindow>>>,
{
    let (input, child_input) = input_pipe().ok()?;
    let (output, child_output) = capture_pipe().ok()?;
    let job = ProcessJob::new().ok()?;
    command
        .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
        .stdin(child_input)
        .stdout(child_output)
        .stderr(Stdio::null());
    let child = command.spawn().ok()?;
    let mut owner = JobChild {
        child,
        job: Some(job),
    };
    // Close configured parent-side copies before the protocol exchange.
    drop(command);
    owner.job.as_ref()?.attach_and_resume(&owner.child).ok()?;

    let result = tokio::time::timeout(timeout, async {
        input.connect().await.ok()?;
        output.connect().await.ok()?;
        read(output, input).await
    })
    .await
    .ok()
    .flatten();
    if owner.stop() {
        result
    } else {
        None
    }
}
