//! Harmless lifecycle stand-in linked into the non-distributable sidecar.
use super::*;
use std::io;
use std::os::windows::io::AsRawHandle;

mod forced_recovery;
mod registered;
pub(super) mod wrapper;
pub(in crate::taskmaster::brain_analysis) use registered::{
    inherited_fixture_enabled, inherited_fixture_launch, inherited_fixture_selection,
    registered_fixture_selection,
};
pub(crate) use registered::{registered_fixture_binding, registered_fixture_enabled};
pub(super) use registered::{registered_fixture_trace, RegisteredTrace};

const CHILD_ARGUMENT: &str = "--windows-brain-qualification-child";
const CHILD_MARKER: &str = "brain-child-ready";

pub(crate) fn run_packaged_child() -> bool {
    let mut args = std::env::args_os().skip(1);
    let flag = args.next();
    if registered::run_registered_child(flag.as_deref()) {
        return true;
    }
    if flag.as_deref() == Some(std::ffi::OsStr::new(forced_recovery::ARGUMENT))
        && args.next().is_none()
    {
        if let Err(error) = forced_recovery::observe() {
            eprintln!("Windows Brain recovery witness failed: {error}");
            std::process::exit(1);
        }
        return true;
    }
    if flag.as_deref() != Some(std::ffi::OsStr::new(CHILD_ARGUMENT)) || args.next().is_some() {
        return false;
    }
    use std::io::Write as _;
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(CHILD_MARKER)
        .and_then(|mut file| file.write_all(b"ready"))
        .expect("publish harmless qualification child marker");
    std::thread::sleep(Duration::from_secs(30));
    true
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PackagedRun {
    run_id: String,
    report_path: PathBuf,
    pid: u32,
    job_members: u32,
    recovery_receipt_path: Option<PathBuf>,
}

pub(crate) async fn start_packaged_fixture(
    state: Arc<AppState>,
    hold_job_query: bool,
    supervise_forced_stop: bool,
) -> io::Result<PackagedRun> {
    let permit = Permit::try_acquire()?;
    let workspace =
        capture_workspace(&state).ok_or_else(|| io::Error::other("select a workspace"))?;
    let scratch = if supervise_forced_stop {
        tempfile::Builder::new()
            .prefix("forced-brain-")
            .tempdir_in(&workspace.workspace_path)?
    } else {
        tempfile::tempdir()?
    };
    let program = std::env::current_exe()?;
    let mut command = Command::new(&program);
    crate::providers::set_inference_environment(&mut command);
    let launch = NativeLaunch {
        #[cfg(feature = "windows-brain-qualification")]
        batch: None,
        program,
        args: vec![CHILD_ARGUMENT.into()],
        cwd: scratch.path().to_path_buf(),
        env: command
            .get_envs()
            .filter_map(|(key, value)| value.map(|value| (key.to_owned(), value.to_owned())))
            .collect(),
    };
    let custody = register_stand_in(state, &workspace)?;
    let (ready, wait) = oneshot::channel();
    std::thread::Builder::new()
        .name("packaged-brain-lifecycle-owner".into())
        .spawn(move || {
            let _permit = permit;
            // Overlapped pipe operation storage belongs to this owner thread
            // from allocation through cancellation and final I/O completion.
            let (mut native, mut pipes) = match NativeProcess::new().and_then(|native| {
                NativePipes::new_isolated(Vec::new(), 1024, 1024).map(|pipes| (native, pipes))
            }) {
                Ok(resources) => resources,
                Err(error) => {
                    let _ = ready.send(Err(error));
                    return;
                }
            };
            let (result, keep_receiver) = oneshot::channel();
            let deadline = Instant::now() + Duration::from_secs(25);
            let active = &custody.active;
            let readiness = (|| {
                // Like the candidate start, cancellation is ordered with the
                // actual resume. The harmless fixture has no privacy route.
                let control = active
                    .control
                    .lock()
                    .map_err(|_| io::Error::other("Brain run control unavailable"))?;
                if control.cancelled {
                    return Err(io::Error::other("qualification run cancelled before start"));
                }
                native.spawn_isolated(&launch, pipes.child_handles(), |_, _| Ok(()))?;
                pipes.close_child_ends();
                native.assign_job()?;
                let recovery_receipt_path = supervise_forced_stop
                    .then(|| forced_recovery::retain_before_resume(&native, &launch))
                    .transpose()?;
                native.resume()?;
                drop(control);
                wait_for_child(&launch.cwd, &native, &mut pipes, active)?;
                // SAFETY: the owner still holds this exact native process handle.
                let pid =
                    unsafe { windows_sys::Win32::System::Threading::GetProcessId(native.handle()) };
                if pid == 0 {
                    return Err(io::Error::last_os_error());
                }
                // assign_job verified this exact worker's membership while
                // suspended. Readiness needs a live, nonempty Job. Native
                // settlement separately requires every member to be gone.
                let job_members = native.active_processes()?;
                if job_members == 0 {
                    return Err(io::Error::other(
                        "live qualification worker has an empty Job",
                    ));
                }
                Ok(PackagedRun {
                    run_id: active.run.id.clone(),
                    report_path: active.metadata_root.join("brain-analysis.json"),
                    pid,
                    job_members,
                    recovery_receipt_path,
                })
            })();
            let failure = readiness.as_ref().err().map(|error| {
                native_failure(
                    "start packaged witness",
                    io::Error::other(error.to_string()),
                )
            });
            let _ = ready.send(readiness);
            pipes.close_child_ends();
            let _ = settle(
                native,
                pipes,
                active,
                &result,
                deadline,
                failure,
                Hooks {
                    hold_job_query: hold_job_query.then(|| JobQueryGate {
                        hold: Arc::new(AtomicBool::new(true)),
                        refused: None,
                    }),
                    ..Default::default()
                },
                None,
            );
            // Keep both channel and temp root alive until checked settlement.
            drop(keep_receiver);
            drop(scratch);
            drop(custody);
        })?;
    wait.await.map_err(io::Error::other)?
}

fn register_stand_in(
    state: Arc<AppState>,
    workspace: &WorkspaceCapture,
) -> io::Result<ActiveRunGuard> {
    let manager = &state.brain_analysis;
    let mut registry = manager
        .runs
        .try_lock()
        .map_err(|_| io::Error::other("Brain registry busy"))?;
    if registry.lifecycle_blocks_run(&workspace.workspace_path, &workspace.metadata_root)
        || registry.has_unsettled_run(&workspace.workspace_path, &workspace.metadata_root)
        || registry.retention_lane_matches(&workspace.workspace_path, &workspace.metadata_root)
    {
        return Err(io::Error::other("Brain lifecycle admission is unavailable"));
    }
    let run = BrainAnalysisRunRecord {
        id: format!("packaged-witness-{}", uuid::Uuid::new_v4()),
        state: BrainAnalysisRunState::Running,
        is_manual: true,
        provider: "qualification".into(),
        model: "harmless-windows-child".into(),
        reasoning_effort: None,
        started_at: now_iso(),
        completed_at: None,
        error: None,
        blocked_reason: None,
        snapshot_id: None,
        focus_concept_id: None,
        focus_snapshot_id: None,
        outcome_note: None,
        published_recommendation_ids: Vec::new(),
    };
    let active = Arc::new(ActiveRun::new(
        run.clone(),
        workspace.workspace_path.clone(),
        workspace.workspace_instance_id,
        workspace.metadata_root.clone(),
        workspace.lease.clone(),
    ));
    let selected = state
        .workspace
        .lock()
        .map_err(|_| io::Error::other("workspace unavailable"))?;
    let lease = selected
        .as_ref()
        .filter(|selected| active.matches_workspace(Some(selected)))
        .and_then(|workspace| workspace.lease.clone())
        .ok_or_else(|| io::Error::other("workspace changed before qualification admission"))?;
    BrainAnalysisStore::open(&workspace.metadata_root)
        .save_run(run)
        .map_err(io::Error::other)?;
    registry.preview_generation = registry.preview_generation.saturating_add(1);
    registry
        .active
        .insert(workspace.workspace_key.clone(), active.clone());
    registry.in_flight.push(active.clone());
    drop(selected);
    drop(registry);
    Ok(ActiveRunGuard {
        state,
        workspace_key: workspace.workspace_key.clone(),
        active,
        lease: Some(lease),
    })
}

fn wait_for_child(
    root: &Path,
    process: &NativeProcess,
    pipes: &mut NativePipes,
    active: &ActiveRun,
) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !active.is_cancelled() && Instant::now() < deadline {
        if let Some(code) = process.exit_code()? {
            let output_deadline = Instant::now() + Duration::from_millis(200);
            while Instant::now() < output_deadline {
                if let Some((_, stderr)) = pipes.poll()? {
                    return Err(io::Error::other(format!(
                        "qualification child exited before readiness with {code:#010x}: {}",
                        String::from_utf8_lossy(&stderr).trim()
                    )));
                }
                std::thread::sleep(POLL);
            }
            return Err(io::Error::other(format!(
                "qualification child exited before readiness with {code:#010x}"
            )));
        }
        match fs::read(root.join(CHILD_MARKER)) {
            Ok(marker) if marker == b"ready" => return Ok(()),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        std::thread::sleep(POLL);
    }
    Err(io::Error::other("qualification child did not remain live"))
}
