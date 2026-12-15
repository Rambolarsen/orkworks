//! Private Windows Brain qualification entry. Only test and non-distributable qualification builds expose it.

use super::*;
use std::sync::mpsc;
use std::time::Instant;
use tokio::sync::oneshot;

#[cfg(feature = "windows-brain-qualification")]
mod packaged;
mod pipes;
mod process;
#[cfg(feature = "windows-brain-qualification")]
pub(super) use packaged::{
    inherited_fixture_enabled, inherited_fixture_launch, inherited_fixture_selection,
    registered_fixture_selection,
};
#[cfg(feature = "windows-brain-qualification")]
pub(crate) use packaged::{
    registered_fixture_binding, registered_fixture_enabled, run_packaged_child,
    start_packaged_fixture,
};
use pipes::NativePipes;
pub(super) use process::NativeLaunch;
use process::NativeProcess;

static OWNED: AtomicBool = AtomicBool::new(false);
const POLL: Duration = Duration::from_millis(10);

#[cfg(test)]
pub(super) struct Pause<T> {
    pub(super) started: oneshot::Sender<T>,
    pub(super) resume: mpsc::Receiver<()>,
}

#[cfg(test)]
impl<T> Pause<T> {
    fn wait(self, observation: T) {
        let _ = self.started.send(observation);
        let _ = self.resume.recv_timeout(Duration::from_secs(20));
    }
}

#[derive(Default)]
pub(super) struct Hooks {
    #[cfg(test)]
    pub(super) before_start: Option<Pause<()>>,
    #[cfg(test)]
    pub(super) before_resume: Option<Pause<u32>>,
    #[cfg(test)]
    pub(super) after_resume: Option<Pause<()>>,
    #[cfg(test)]
    pub(super) fail_assignment: bool,
    #[cfg(test)]
    pub(super) panic_after_create: bool,
    #[cfg(test)]
    pub(super) fail_resume: bool,
    pub(super) fail_wait: bool,
    pub(super) hold_job_query: Option<JobQueryGate>,
    pub(super) remaining_job_members: Option<oneshot::Sender<u32>>,
    pub(super) settled: Option<oneshot::Sender<(u32, u32)>>,
}

pub(super) struct JobQueryGate {
    pub(super) hold: Arc<AtomicBool>,
    pub(super) refused: Option<oneshot::Sender<()>>,
}

#[cfg(test)]
pub(super) struct FixtureLaunch {
    pub(super) launch: NativeLaunch,
    pub(super) hooks: Hooks,
}

struct Permit;

impl Permit {
    fn try_acquire() -> std::io::Result<Self> {
        OWNED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| {
                std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "Windows Brain candidate is busy",
                )
            })
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        OWNED.store(false, Ordering::Release);
    }
}

enum LaunchSource {
    #[cfg(test)]
    Override(FixtureLaunch),
    Prepared {
        #[cfg(feature = "windows-brain-qualification")]
        trace: Option<packaged::RegisteredTrace>,
    },
}

pub(super) struct Pending {
    submit: mpsc::Sender<Work>,
    result: oneshot::Receiver<(CliOutcome, ActiveRunGuard)>,
}

struct Work {
    custody: ActiveRunGuard,
    prepared: PreparedCliInvocation,
    executable: ResolvedCliExecutable,
    privacy: PrivacySpawnContext,
}

impl Pending {
    #[cfg(test)]
    pub(super) fn reserve(fixture: FixtureLaunch, timeout: Duration) -> std::io::Result<Self> {
        Self::reserve_owner(LaunchSource::Override(fixture), timeout)
    }

    #[cfg(feature = "windows-brain-qualification")]
    fn reserve_prepared(
        trace: packaged::RegisteredTrace,
        timeout: Duration,
    ) -> std::io::Result<Self> {
        Self::reserve_owner(LaunchSource::Prepared { trace: Some(trace) }, timeout)
    }

    pub(super) fn reserve_registered(
        timeout: Duration,
        #[cfg(feature = "windows-brain-qualification")] fixture: (&Path, &str, Option<&str>),
    ) -> std::io::Result<Self> {
        #[cfg(feature = "windows-brain-qualification")]
        let trace = registered_fixture_enabled()
            .then(|| packaged::registered_fixture_trace(fixture.0, fixture.1, fixture.2))
            .transpose()?;
        Self::reserve_owner(
            LaunchSource::Prepared {
                #[cfg(feature = "windows-brain-qualification")]
                trace,
            },
            timeout,
        )
    }

    fn reserve_owner(source: LaunchSource, timeout: Duration) -> std::io::Result<Self> {
        let deadline = Instant::now() + timeout;
        let permit = Permit::try_acquire()?;
        let (submit, pending) = mpsc::channel::<Work>();
        let (complete, result) = oneshot::channel();
        std::thread::Builder::new()
            .name("brain-windows-native-owner".into())
            .spawn(move || {
                let owner_permit = permit;
                if let Ok(mut work) = pending.recv() {
                    // Deadline includes registration, prompt preparation, and submission.
                    let outcome = execute(&mut work, source, &complete, deadline);
                    drop(owner_permit);
                    let _ = complete.send((outcome, work.custody));
                }
            })?;
        Ok(Self { submit, result })
    }

    pub(super) async fn run(
        self,
        custody: ActiveRunGuard,
        prepared: PreparedCliInvocation,
        executable: ResolvedCliExecutable,
        privacy: PrivacySpawnContext,
    ) -> Option<(CliOutcome, ActiveRunGuard)> {
        self.submit
            .send(Work {
                custody,
                prepared,
                executable,
                privacy,
            })
            .ok()?;
        self.result.await.ok()
    }
}

fn execute(
    work: &mut Work,
    source: LaunchSource,
    result: &oneshot::Sender<(CliOutcome, ActiveRunGuard)>,
    deadline: Instant,
) -> CliOutcome {
    #[cfg(feature = "windows-brain-qualification")]
    let mut registered_trace = None;
    let (launch, mut hooks) = match source {
        #[cfg(test)]
        LaunchSource::Override(FixtureLaunch { launch, hooks }) => (launch, hooks),
        LaunchSource::Prepared {
            #[cfg(feature = "windows-brain-qualification")]
            trace,
        } => {
            #[cfg(feature = "windows-brain-qualification")]
            {
                registered_trace = trace;
            }
            let command = &work.prepared.command;
            let Some(cwd) = command.get_current_dir() else {
                return CliOutcome::Failed(
                    "Prepared Windows Brain invocation has no working directory".into(),
                );
            };
            let launch = NativeLaunch {
                program: command.get_program().into(),
                args: command.get_args().map(ToOwned::to_owned).collect(),
                cwd: cwd.to_path_buf(),
                #[cfg(feature = "windows-brain-qualification")]
                batch: None,
                env: command
                    .get_envs()
                    .filter_map(|(key, value)| {
                        value.map(|value| (key.to_owned(), value.to_owned()))
                    })
                    .collect(),
            };
            (launch, Hooks::default())
        }
    };
    if launch.program != work.executable.launch_executable() {
        return CliOutcome::Failed(
            "Candidate fixture differs from the registered executable".into(),
        );
    }
    #[cfg(feature = "windows-brain-qualification")]
    let mut launch = launch;
    #[cfg(feature = "windows-brain-qualification")]
    if let Some(wrapper) = registered_trace
        .as_ref()
        .and_then(|trace| trace.wrapper.as_ref())
    {
        if let Err(error) = wrapper.prepare(&mut launch) {
            return native_failure("prepare Brain batch fixture", error);
        }
    }
    #[cfg(test)]
    if let Some(pause) = hooks.before_start.take() {
        pause.wait(());
    }
    let input = std::mem::take(&mut work.prepared.prompt).into_bytes();
    let mut pipes =
        match NativePipes::new_isolated(input, MAX_CLI_STDOUT_BYTES, MAX_CLI_STDERR_BYTES) {
            Ok(pipes) => pipes,
            Err(error) => return native_failure("create Brain candidate pipes", error),
        };

    let active = &work.custody.active;
    let privacy = &work.privacy;
    let runtime = privacy
        .state
        .brain_analysis
        .open_runtime(&privacy.runtime_root);
    let mut child = None;
    #[cfg(test)]
    let _assignment_failure = hooks
        .fail_assignment
        .then(crate::process_job::fail_assignment_for_test);
    let start = privacy
        .receipt
        .check_route_executable_current(&privacy.state, &runtime)
        .and_then(|()| {
            privacy
                .receipt
                .admit_process_spawn(&privacy.state, &runtime, || {
                    let control = active
                        .control
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    // Keep ownership in the caller across any panic and return through
                    // the admission closure without unwinding its shared locks.
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        check_start(control.cancelled, result.is_closed(), deadline)?;
                        child = Some(NativeProcess::new().map_err(|error| {
                            native_failure("create Brain candidate Job", error)
                        })?);
                        child
                            .as_mut()
                            .unwrap()
                            .spawn_isolated(&launch, pipes.child_handles(), |_, _| Ok(()))
                            .map_err(|error| {
                                native_failure("create suspended Brain candidate", error)
                            })?;
                        pipes.close_child_ends();
                        #[cfg(test)]
                        assert!(
                            !hooks.panic_after_create,
                            "injected panic after native creation"
                        );
                        let child = child.as_mut().unwrap();
                        child
                            .assign_job()
                            .map_err(|error| native_failure("assign Brain candidate Job", error))?;
                        #[cfg(test)]
                        if let Some(pause) = hooks.before_resume.take() {
                            let members = child.active_processes().map_err(|error| {
                                native_failure("observe suspended Brain candidate", error)
                            })?;
                            pause.wait(members);
                        }
                        let binding = work.executable.registered_codex.as_ref();
                        #[cfg(feature = "windows-brain-qualification")]
                        let binding = if let Some(trace) = registered_trace.as_ref() {
                            trace.pause_before_resume(deadline).map_err(|error| {
                                native_failure("pause for Brain fixture selection check", error)
                            })?;
                            if let Some(wrapper) = trace.wrapper.as_ref() {
                                wrapper.verify_worker().map_err(|error| {
                                    native_failure("verify Brain batch fixture worker", error)
                                })?;
                                Some(&wrapper.interpreter)
                            } else {
                                binding.or(trace.direct_pin.as_ref())
                            }
                        } else {
                            binding
                        };
                        let binding = binding.ok_or_else(|| {
                            CliOutcome::Failed(
                                "Candidate requires the exact pinned fixture image".into(),
                            )
                        })?;
                        // SAFETY: The owner holds the original suspended process handle.
                        unsafe { binding.verify_child_handle(child.handle()) }.map_err(
                            |error| native_failure("verify Brain candidate image", error),
                        )?;
                        check_start(control.cancelled, result.is_closed(), deadline)?;
                        #[cfg(test)]
                        if hooks.fail_resume {
                            return Err(CliOutcome::Failed(
                                "Injected Brain candidate resume failure".into(),
                            ));
                        }
                        child
                            .resume()
                            .map_err(|error| native_failure("resume Brain candidate", error))
                    }))
                    .unwrap_or_else(|_| {
                        Err(CliOutcome::Failed(
                            "Brain candidate panicked before handoff".into(),
                        ))
                    })
                })
        });
    pipes.close_child_ends();

    let failure = match start {
        Ok(Ok(())) => {
            #[cfg(test)]
            if let Some(pause) = hooks.after_resume.take() {
                pause.wait(());
            }
            #[cfg(feature = "windows-brain-qualification")]
            if let Some(trace) = registered_trace
                .as_ref()
                .filter(|trace| trace.wrapper.is_some())
            {
                let child = child.as_ref().expect("resumed interpreter must be owned");
                // SAFETY: The original interpreter remains owned. The admission
                // closure has returned, so file I/O does not delay its resume.
                unsafe { packaged::wrapper::record_interpreter(child.handle(), &trace.workspace) }
                    .err()
                    .map(|error| native_failure("record Brain batch fixture interpreter", error))
            } else {
                None
            }
            #[cfg(not(feature = "windows-brain-qualification"))]
            None
        }
        Ok(Err(failure)) => Some(failure),
        Err(reason) => Some(CliOutcome::BlockedPrivacy(reason)),
    };
    if let Some(child) = child {
        settle(
            child,
            pipes,
            active,
            result,
            deadline,
            failure,
            hooks,
            #[cfg(feature = "windows-brain-qualification")]
            registered_trace,
        )
    } else {
        failure.expect("a successful start must own the native child")
    }
}

fn check_start(cancelled: bool, abandoned: bool, deadline: Instant) -> Result<(), CliOutcome> {
    if cancelled || abandoned {
        Err(CliOutcome::Cancelled)
    } else if Instant::now() >= deadline {
        Err(CliOutcome::TimedOut)
    } else {
        Ok(())
    }
}

fn native_failure(operation: &str, error: std::io::Error) -> CliOutcome {
    CliOutcome::Failed(format!("Failed to {operation}: {error}"))
}

#[allow(clippy::too_many_arguments)]
fn settle(
    mut child: NativeProcess,
    mut pipes: NativePipes,
    active: &ActiveRun,
    result: &oneshot::Sender<(CliOutcome, ActiveRunGuard)>,
    deadline: Instant,
    mut failure: Option<CliOutcome>,
    mut hooks: Hooks,
    #[cfg(feature = "windows-brain-qualification")] mut registered_trace: Option<
        packaged::RegisteredTrace,
    >,
) -> CliOutcome {
    let mut exit_code = None;
    let mut output = None;
    let mut streams_settled = false;
    let mut termination_sent = false;
    let mut helper_settled = false;
    #[cfg(feature = "windows-brain-qualification")]
    let mut descendant_observed = false;
    loop {
        if failure.is_none() {
            failure = check_start(active.is_cancelled(), result.is_closed(), deadline).err();
        }

        if exit_code.is_none() {
            let status = if std::mem::take(&mut hooks.fail_wait) {
                Err(std::io::Error::other("injected candidate wait failure"))
            } else {
                child.exit_code()
            };
            match status {
                Ok(Some(code)) => {
                    exit_code = Some(code);
                    // Release our references before relying on Job accounting.
                    child.close_leader();
                }
                Ok(None) => {}
                Err(error) => {
                    failure
                        .get_or_insert_with(|| native_failure("wait for Brain candidate", error));
                }
            }
        }
        if !helper_settled {
            match child.reap_helper() {
                Ok(settled) => helper_settled = settled,
                Err(error) => {
                    failure.get_or_insert_with(|| {
                        native_failure("reap Brain candidate helper", error)
                    });
                }
            }
        }
        let mut job_count = None;
        if exit_code.is_some() {
            #[cfg(feature = "windows-brain-qualification")]
            let query_withheld = registered_trace
                .as_ref()
                .is_some_and(|trace| trace.withhold_query());
            #[cfg(not(feature = "windows-brain-qualification"))]
            let query_withheld = false;
            let active_processes = match &mut hooks.hold_job_query {
                _ if query_withheld => {
                    Err(std::io::Error::other("qualification Job query withheld"))
                }
                Some(gate) if gate.hold.load(Ordering::Acquire) => {
                    if let Some(refused) = gate.refused.take() {
                        let _ = refused.send(());
                    }
                    Err(std::io::Error::other("fixture Job query unavailable"))
                }
                _ => child.active_processes(),
            };
            match active_processes {
                Ok(count) => {
                    job_count = Some(count);
                    if count > 0 {
                        #[cfg(feature = "windows-brain-qualification")]
                        {
                            descendant_observed = true;
                        }
                        if let Some(observer) = hooks.remaining_job_members.take() {
                            let _ = observer.send(count);
                        }
                        #[cfg(feature = "windows-brain-qualification")]
                        if failure.is_none()
                            && registered_trace
                                .as_ref()
                                .is_some_and(|trace| trace.hold_after_leader_exit(count))
                        {
                            // The witness samples the real post-leader Job before
                            // allowing this owner to terminate the live descendant.
                            // Cancellation and the deadline still win on the next poll.
                            std::thread::sleep(POLL);
                            continue;
                        }
                    }
                }
                Err(error) => {
                    failure
                        .get_or_insert_with(|| native_failure("query Brain candidate Job", error));
                }
            }
        }

        // A Job member can retain a pipe after the leader exits.
        if !termination_sent && job_count != Some(0) && (failure.is_some() || exit_code.is_some()) {
            match child.terminate() {
                Ok(()) => termination_sent = true,
                Err(error) => {
                    failure
                        .get_or_insert_with(|| native_failure("terminate Brain candidate", error));
                }
            }
        }

        if !streams_settled {
            if failure.is_some() {
                match pipes.cancel_and_poll() {
                    Ok(settled) => streams_settled = settled,
                    Err(error) => {
                        failure.get_or_insert_with(|| {
                            native_failure("settle Brain candidate pipes", error)
                        });
                    }
                }
            } else {
                match pipes.poll() {
                    Ok(Some(captured)) => {
                        output = Some(captured);
                        streams_settled = true;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        failure = Some(native_failure("capture Brain candidate output", error))
                    }
                }
            }
        }

        if let (Some(exit_code), Some(0), true, true) =
            (exit_code, job_count, streams_settled, helper_settled)
        {
            let outcome = failure.unwrap_or_else(|| {
                let (stdout, stderr) = output.expect("normal settlement requires captured output");
                let stdout = String::from_utf8_lossy(&stdout).into_owned();
                let stderr = String::from_utf8_lossy(&stderr).into_owned();
                if let Err(outcome) =
                    check_start(active.is_cancelled(), result.is_closed(), deadline)
                {
                    return outcome;
                }
                CliOutcome::Completed {
                    exit_code: Some(exit_code as i32),
                    stdout,
                    stderr,
                }
            });
            #[cfg(feature = "windows-brain-qualification")]
            if let Some(trace) = registered_trace.take() {
                trace.record_settlement(
                    exit_code,
                    descendant_observed,
                    child.resume_attempted(),
                    &outcome,
                );
            }
            if let Some(settled) = hooks.settled.take() {
                let _ = settled.send((exit_code, 0));
            }
            return outcome;
        }
        std::thread::sleep(POLL);
    }
}
