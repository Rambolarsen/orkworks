//! Only the fixed scripts in the disposable package can reach this launcher.
use super::super::process::FixtureBatch;
use super::{NativeLaunch, ResolvedCliExecutable, POLL};
use crate::providers::native_inference::{NativeProfile, RegisteredCodexBinding};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _};
use std::os::windows::{
    ffi::OsStringExt as _,
    fs::{MetadataExt as _, OpenOptionsExt as _},
    io::RawHandle,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    },
    System::Threading::GetProcessId,
};

pub(super) const LAUNCH: &str = "--windows-brain-wrapper-qualification";
pub(super) const WORKER: &str = "--windows-brain-wrapper-worker";
pub(super) const WORKER_FILE: &str = "brain-wrapper-worker.exe";
const INPUT: &str = "BRAIN_WRAPPER_QUALIFICATION_INPUT";
const CODEX_SCRIPT: &[u8] =
    b"@echo off\r\n.\\brain-wrapper-worker.exe --windows-brain-wrapper-worker codex\r\n";
const CLAUDE_SCRIPT: &[u8] =
    b"@echo off\r\n.\\brain-wrapper-worker.exe --windows-brain-wrapper-worker claude\r\n";

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
}

fn system_interpreter() -> io::Result<PathBuf> {
    let mut buffer = vec![0; 32_768];
    // SAFETY: The buffer is writable for the stated number of UTF-16 units.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(io::Error::other("Windows system directory unavailable"));
    }
    Ok(PathBuf::from(OsString::from_wide(&buffer[..length])).join("cmd.exe"))
}

fn batch_for(profile: NativeProfile) -> io::Result<FixtureBatch> {
    match profile {
        NativeProfile::Codex => Ok(FixtureBatch::Codex),
        NativeProfile::Claude => Ok(FixtureBatch::Claude),
        NativeProfile::Ollama => Err(io::Error::other("batch fixture requires a CLI")),
    }
}

pub(super) fn filename(profile: NativeProfile) -> io::Result<&'static str> {
    Ok(batch_for(profile)?.filename())
}

pub(in crate::taskmaster::brain_analysis::windows_candidate) struct WrapperFixture {
    batch: FixtureBatch,
    pub(in crate::taskmaster::brain_analysis::windows_candidate) interpreter:
        RegisteredCodexBinding,
    worker: RegisteredCodexBinding,
    directory: PathBuf,
    _script_namespace: Vec<File>,
    _script: File,
}

impl WrapperFixture {
    pub(super) fn open(
        profile: NativeProfile,
        executable: &ResolvedCliExecutable,
    ) -> io::Result<Self> {
        let batch = batch_for(profile)?;
        let script = executable.invocation_path();
        let directory = script
            .parent()
            .ok_or_else(|| io::Error::other("batch fixture directory unavailable"))?;
        let namespace = crate::workspace_runtime::pin_windows_directory_path(directory)?;
        let expected = match batch {
            FixtureBatch::Codex => CODEX_SCRIPT,
            FixtureBatch::Claude => CLAUDE_SCRIPT,
        };
        let file = open_script(script, expected)?;
        let worker_path = directory.join(WORKER_FILE);
        if fs::symlink_metadata(&worker_path)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(io::Error::other("batch fixture worker is a reparse point"));
        }
        let worker = RegisteredCodexBinding::fixture_with_selection(&worker_path, || true)?;
        if fs::read(worker.program())? != fs::read(std::env::current_exe()?)? {
            return Err(io::Error::other("unexpected batch fixture worker image"));
        }
        let interpreter =
            RegisteredCodexBinding::fixture_with_selection(&system_interpreter()?, move || {
                super::registered::wrapper_fixture_enabled()
                    && super::registered::inherited_fixture_selection(profile).is_ok()
            })?;
        Ok(Self {
            batch,
            interpreter,
            worker,
            directory: directory.to_path_buf(),
            _script_namespace: namespace,
            _script: file,
        })
    }

    pub(in crate::taskmaster::brain_analysis::windows_candidate) fn prepare(
        &self,
        launch: &mut NativeLaunch,
    ) -> io::Result<()> {
        let arguments = launch
            .args
            .iter()
            .map(|arg| {
                arg.to_str()
                    .ok_or_else(|| io::Error::other("batch fixture argument is not Unicode"))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let input = serde_json::to_string(&(&launch.cwd, &arguments))?;
        // cmd.exe permits only bounded inherited values. Preserve the fixture
        // contract by declining oversize input before starting the interpreter.
        if input.encode_utf16().count() > 8_000 {
            return Err(io::Error::other(
                "batch fixture input exceeds the environment limit",
            ));
        }
        launch
            .env
            .retain(|(key, _)| !key.eq_ignore_ascii_case(INPUT));
        launch.env.push((INPUT.into(), input.into()));
        launch.program = self.interpreter.program().to_path_buf();
        launch.cwd.clone_from(&self.directory);
        launch.args.clear();
        launch.batch = Some(self.batch);
        Ok(())
    }

    pub(in crate::taskmaster::brain_analysis::windows_candidate) fn verify_worker(
        &self,
    ) -> io::Result<()> {
        self.worker.verify_pinned_source()
    }
}

pub(in crate::taskmaster::brain_analysis::windows_candidate) fn pause_before_resume(
    workspace: &Path,
    deadline: Instant,
) -> io::Result<()> {
    if !workspace
        .join(".brain-launch-qualification-shadow-gate")
        .is_file()
    {
        return Ok(());
    }
    super::registered::write_evidence(
        &workspace.join(".brain-launch-qualification-suspended.json"),
        serde_json::json!({ "awaitingSelectionCheck": true }),
    )?;
    let deadline = deadline.min(Instant::now() + Duration::from_secs(8));
    while !workspace
        .join(".brain-launch-qualification-release-shadow")
        .is_file()
    {
        if Instant::now() >= deadline {
            return Err(io::Error::other(
                "batch fixture selection probe was not released",
            ));
        }
        std::thread::sleep(POLL);
    }
    Ok(())
}

/// The native owner holds the original interpreter process handle.
pub(in crate::taskmaster::brain_analysis::windows_candidate) unsafe fn record_interpreter(
    handle: RawHandle,
    workspace: &Path,
) -> io::Result<()> {
    // SAFETY: The caller holds the original process handle with query access.
    let pid = unsafe { GetProcessId(handle) };
    if pid == 0 {
        return Err(io::Error::last_os_error());
    }
    super::registered::write_evidence(
        &workspace.join(".brain-launch-qualification-interpreter.json"),
        serde_json::json!({ "pid": pid }),
    )
}

fn open_script(path: &Path, expected: &[u8]) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || metadata.len() != expected.len() as u64
    {
        return Err(io::Error::other(
            "batch fixture script identity or size changed",
        ));
    }
    let mut bytes = Vec::with_capacity(expected.len());
    (&file)
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes != expected {
        return Err(io::Error::other("batch fixture script contents changed"));
    }
    Ok(file)
}

pub(super) fn run_worker() -> io::Result<()> {
    let mut args = std::env::args_os().skip(2);
    let claude = match args.next().as_deref().and_then(OsStr::to_str) {
        Some("codex") => false,
        Some("claude") => true,
        _ => return Err(io::Error::other("batch fixture requires a fixed profile")),
    };
    if args.next().is_some() {
        return Err(io::Error::other("unexpected batch fixture arguments"));
    }
    let input = std::env::var(INPUT).map_err(io::Error::other)?;
    let (workspace, arguments): (PathBuf, Vec<OsString>) =
        serde_json::from_str::<(PathBuf, Vec<String>)>(&input)
            .map(|(workspace, args)| (workspace, args.into_iter().map(Into::into).collect()))?;
    if !workspace.is_absolute() {
        return Err(io::Error::other("batch fixture workspace must be absolute"));
    }
    std::env::set_current_dir(workspace)?;
    super::registered::execute_harmless_cli(claude, &arguments)
}
