//! Harmless executable and observation hooks for the real registered Brain route.
use super::{wrapper, CliOutcome, Pending, POLL};
use crate::providers::native_inference::{NativeProfile, RegisteredCodexBinding};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MODEL: &str = "gpt-5.4";
const CLAUDE_MODEL: &str = "claude-sonnet-4-6";
const DIRECT_LAUNCH: &str = "--windows-brain-direct-path-qualification";
const MODE: &str = ".brain-launch-qualification-mode";
const LAUNCH: &str = "--windows-brain-registered-qualification";
const DESCENDANT: &str = "--windows-brain-qualification-descendant";
const STARTED: &str = ".brain-launch-qualification-started.json";
const DESCENDANT_STARTED: &str = ".brain-launch-qualification-descendant.json";
const QUERY: &str = ".brain-launch-qualification-query.json";
const RELEASE: &str = ".brain-launch-qualification-release";
const SETTLED: &str = ".brain-launch-qualification-settled.json";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Descendant,
    Cancel,
    Query,
}

impl Mode {
    fn read(workspace: &Path) -> io::Result<Self> {
        match fs::read_to_string(workspace.join(MODE))?.as_str() {
            "descendant" => Ok(Self::Descendant),
            "cancel" => Ok(Self::Cancel),
            "query" => Ok(Self::Query),
            _ => Err(io::Error::other(
                "unknown registered Brain qualification mode",
            )),
        }
    }
}

pub(crate) fn registered_fixture_enabled() -> bool {
    let mut args = std::env::args_os().skip(1);
    args.next().as_deref() == Some(OsStr::new(LAUNCH)) && args.next().is_none()
}

pub(in crate::taskmaster::brain_analysis) fn inherited_fixture_enabled() -> bool {
    std::env::args_os().nth(1).as_deref().is_some_and(|flag| {
        flag == OsStr::new(DIRECT_LAUNCH) || flag == OsStr::new(wrapper::LAUNCH)
    })
}

pub(super) fn wrapper_fixture_enabled() -> bool {
    std::env::args_os().nth(1).as_deref() == Some(OsStr::new(wrapper::LAUNCH))
}

fn inherited_fixture_path(profile: NativeProfile) -> io::Result<PathBuf> {
    let name = if wrapper_fixture_enabled() {
        wrapper::filename(profile)?
    } else {
        match profile {
            NativeProfile::Codex => "codex.exe",
            NativeProfile::Claude => "claude.exe",
            NativeProfile::Ollama => {
                return Err(io::Error::other("inherited qualification requires a CLI"))
            }
        }
    };
    let mut args = std::env::args_os().skip(2);
    let root = args
        .next()
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    let Some(root) = root.filter(|_| args.next().is_none()) else {
        return Err(io::Error::other(
            "missing disposable inherited fixture PATH",
        ));
    };
    Ok(root.join(name))
}

fn verify_inherited_fixture_path(
    profile: NativeProfile,
    executable: &super::ResolvedCliExecutable,
) -> io::Result<()> {
    let expected = inherited_fixture_path(profile)?;
    if executable.registered_codex.is_some()
        || executable.invocation_path() != expected
        || fs::symlink_metadata(&expected)?.file_type().is_symlink()
    {
        return Err(io::Error::other(
            "ordinary lookup did not select the expected inherited fixture",
        ));
    }
    Ok(())
}

pub(in crate::taskmaster::brain_analysis) fn inherited_fixture_selection(
    profile: NativeProfile,
) -> Result<super::ResolvedCliExecutable, String> {
    let executable = crate::taskmaster::brain_analysis::resolve_cli_executable(profile)?;
    verify_inherited_fixture_path(profile, &executable).map_err(|error| error.to_string())?;
    Ok(executable)
}

pub(in crate::taskmaster::brain_analysis) fn inherited_fixture_launch(
    workspace: &Path,
    profile: NativeProfile,
    model: &str,
    effort: Option<&str>,
    executable: &super::ResolvedCliExecutable,
    timeout: Duration,
) -> io::Result<Pending> {
    let correct_model = match profile {
        NativeProfile::Codex => model == MODEL,
        NativeProfile::Claude => model == CLAUDE_MODEL,
        NativeProfile::Ollama => false,
    };
    if !correct_model || effort.is_some() || Mode::read(workspace)? != Mode::Descendant {
        return Err(io::Error::other(
            "unsupported inherited Brain fixture configuration",
        ));
    }
    verify_inherited_fixture_path(profile, executable)?;
    if wrapper_fixture_enabled() {
        return Pending::reserve_prepared(
            RegisteredTrace {
                workspace: workspace.to_path_buf(),
                mode: Mode::Descendant,
                direct_pin: None,
                wrapper: Some(wrapper::WrapperFixture::open(profile, executable)?),
            },
            timeout,
        );
    }
    // This pin authenticates the suspended fixture independently of the
    // normal, unregistered disclosure identity. Pin before comparing bytes
    // so the executable cannot change between the comparison and resume.
    let pin =
        RegisteredCodexBinding::fixture_with_selection(executable.invocation_path(), move || {
            inherited_fixture_enabled() && inherited_fixture_selection(profile).is_ok()
        })?;
    if fs::read(pin.program())? != fs::read(std::env::current_exe()?)? {
        return Err(io::Error::other(
            "unexpected executable in the direct qualification PATH",
        ));
    }
    Pending::reserve_prepared(
        RegisteredTrace {
            workspace: workspace.to_path_buf(),
            mode: Mode::Descendant,
            direct_pin: Some(pin),
            wrapper: None,
        },
        timeout,
    )
}

pub(in crate::taskmaster::brain_analysis) fn registered_fixture_selection(
    profile: NativeProfile,
) -> Result<super::ResolvedCliExecutable, String> {
    if profile != NativeProfile::Codex {
        return Err("Windows qualification requires the synthetic Codex route".into());
    }
    registered_fixture_binding()
        .map(super::ResolvedCliExecutable::from_registered_codex)
        .map_err(|error| error.to_string())
}

pub(crate) fn registered_fixture_binding() -> io::Result<RegisteredCodexBinding> {
    if !registered_fixture_enabled() {
        return Err(io::Error::other(
            "registered Brain qualification was not selected",
        ));
    }
    let workspace = std::env::current_dir()?;
    RegisteredCodexBinding::fixture_with_selection(&std::env::current_exe()?, move || {
        registered_fixture_enabled()
            && !workspace
                .join(".brain-launch-qualification-selection-stale")
                .is_file()
    })
}

pub(in crate::taskmaster::brain_analysis::windows_candidate) fn registered_fixture_trace(
    workspace: &Path,
    model: &str,
    effort: Option<&str>,
) -> io::Result<RegisteredTrace> {
    if model != MODEL || effort.is_some() {
        return Err(io::Error::other(
            "registered Brain qualification requires gpt-5.4 with default effort",
        ));
    }
    Ok(RegisteredTrace {
        workspace: workspace.to_path_buf(),
        mode: Mode::read(workspace)?,
        direct_pin: None,
        wrapper: None,
    })
}

pub(in crate::taskmaster::brain_analysis::windows_candidate) struct RegisteredTrace {
    pub(in crate::taskmaster::brain_analysis::windows_candidate) workspace: PathBuf,
    mode: Mode,
    pub(in crate::taskmaster::brain_analysis::windows_candidate) direct_pin:
        Option<RegisteredCodexBinding>,
    pub(in crate::taskmaster::brain_analysis::windows_candidate) wrapper:
        Option<wrapper::WrapperFixture>,
}

impl RegisteredTrace {
    pub(in crate::taskmaster::brain_analysis::windows_candidate) fn pause_before_resume(
        &self,
        deadline: Instant,
    ) -> io::Result<()> {
        if !self
            .workspace
            .join(".brain-launch-qualification-selection-gate")
            .is_file()
        {
            return Ok(());
        }
        write_evidence(
            &self
                .workspace
                .join(".brain-launch-qualification-suspended.json"),
            serde_json::json!({ "awaitingSelectionCheck": true }),
        )?;
        let deadline = deadline.min(Instant::now() + Duration::from_secs(8));
        while !self
            .workspace
            .join(".brain-launch-qualification-release-selection-check")
            .is_file()
        {
            if Instant::now() >= deadline {
                return Err(io::Error::other("fixture selection probe was not released"));
            }
            std::thread::sleep(POLL);
        }
        Ok(())
    }

    pub(in crate::taskmaster::brain_analysis::windows_candidate) fn hold_after_leader_exit(
        &self,
        members: u32,
    ) -> bool {
        if (self.direct_pin.is_none() && self.wrapper.is_none())
            || self
                .workspace
                .join(".brain-launch-qualification-release-descendant")
                .is_file()
        {
            return false;
        }
        let path = self
            .workspace
            .join(".brain-launch-qualification-post-leader.json");
        if !path.is_file() {
            let _ = write_evidence(&path, serde_json::json!({ "activeJobMembers": members }));
        }
        true
    }

    pub(in crate::taskmaster::brain_analysis::windows_candidate) fn withhold_query(&self) -> bool {
        if self.mode == Mode::Descendant || self.workspace.join(RELEASE).is_file() {
            return false;
        }
        let path = self.workspace.join(QUERY);
        if !path.is_file() {
            let _ = write_evidence(&path, serde_json::json!({ "queryWithheld": true }));
        }
        true
    }

    pub(in crate::taskmaster::brain_analysis::windows_candidate) fn record_settlement(
        self,
        exit_code: u32,
        descendant_observed: bool,
        resume_attempted: bool,
        outcome: &CliOutcome,
    ) {
        let outcome_name = match outcome {
            CliOutcome::Completed { .. } => "completed",
            CliOutcome::Cancelled => "cancelled",
            CliOutcome::Failed(error) if error.contains("qualification Job query withheld") => {
                "job_query_failed"
            }
            _ => "unexpected_failure",
        };
        let _ = write_evidence(
            &self.workspace.join(SETTLED),
            serde_json::json!({
                "exitCode": exit_code,
                "activeJobMembers": 0,
                "pipesSettled": true,
                "helperSettled": true,
                "descendantObserved": descendant_observed,
                "nativeResumeAttempted": resume_attempted,
                "outcome": outcome_name
            }),
        );
    }
}

pub(super) fn run_registered_child(flag: Option<&OsStr>) -> bool {
    let outcome = match flag.and_then(OsStr::to_str) {
        Some("exec" | "-p") => {
            let args: Vec<_> = std::env::args_os().skip(1).collect();
            execute_harmless_cli(flag == Some(OsStr::new("-p")), &args)
        }
        Some(wrapper::WORKER) => wrapper::run_worker(),
        Some(DESCENDANT) => run_descendant(),
        _ => return false,
    };
    if let Err(error) = outcome {
        eprintln!("registered Windows Brain fixture failed: {error}");
        std::process::exit(1);
    }
    true
}

pub(super) fn execute_harmless_cli(claude: bool, args: &[OsString]) -> io::Result<()> {
    let workspace = std::env::current_dir()?;
    let mode = Mode::read(&workspace)?;
    let expected_claude = [
        "-p",
        "--model",
        CLAUDE_MODEL,
        "--tools",
        "Read,Glob,Grep",
        "--permission-mode",
        "dontAsk",
        "--output-format",
        "json",
        "--json-schema",
        "",
        "--no-session-persistence",
    ];
    let expected_codex = [
        "exec",
        "--ephemeral",
        "--skip-git-repo-check",
        "--sandbox",
        "read-only",
        "-C",
        "",
        "--model",
        MODEL,
        "--color",
        "never",
        "--config",
        "approval_policy=\"never\"",
        "--config",
        "web_search=\"disabled\"",
        "--config",
        "mcp_servers={}",
        "--config",
        "features.apps=false",
        "--config",
        "features.plugins=false",
        "--config",
        "features.multi_agent=false",
        "--output-schema",
        "",
        "--json",
        "-",
    ];
    let expected: &[&str] = if claude {
        &expected_claude
    } else {
        &expected_codex
    };
    let canonical_workspace = fs::canonicalize(&workspace)?;
    let expected_len = args.len() == expected.len()
        || (claude
            && args.len() == expected.len() + 2
            && args[expected.len()] == "--add-dir"
            && Path::new(&args[expected.len() + 1]).is_dir());
    if !expected_len
        || !args
            .iter()
            .zip(expected)
            .enumerate()
            .all(|(index, (actual, expected_text))| match (claude, index) {
                (false, 6) => fs::canonicalize(actual).is_ok_and(|cwd| canonical_workspace == cwd),
                (false, index) if index == expected_codex.len() - 3 => Path::new(actual).is_file(),
                (true, index) if index > 0 && expected[index - 1] == "--json-schema" => {
                    serde_json::from_str::<serde_json::Value>(&actual.to_string_lossy()).is_ok()
                }
                _ => actual == OsStr::new(expected_text),
            })
    {
        return Err(io::Error::other(
            "Brain fixture arguments or working directory were not preserved",
        ));
    }
    if std::env::var("REGISTERED_BRAIN_QUALIFICATION_SENTINEL").as_deref() != Ok("retained")
        || std::env::vars_os().any(|(key, _)| {
            let key = key.to_string_lossy().to_ascii_uppercase();
            key.starts_with("ORKWORKS_") || matches!(key.as_str(), "ENV" | "BASH_ENV")
        })
    {
        return Err(io::Error::other(
            "registered invocation scrubbed environment was not preserved",
        ));
    }
    let mut prompt = String::new();
    io::stdin().lock().read_to_string(&mut prompt)?;
    if !prompt.starts_with("You are performing a read-only agent-readiness Brain analysis")
        || !prompt.contains("## Brain Readiness Rubric")
    {
        return Err(io::Error::other(
            "prepared prompt did not reach the registered fixture",
        ));
    }
    write_evidence(
        &workspace.join(STARTED),
        serde_json::json!({ "pid": std::process::id() }),
    )?;
    if mode == Mode::Cancel {
        std::thread::sleep(Duration::from_secs(30));
        return Err(io::Error::other(
            "registered cancel fixture was not terminated",
        ));
    }
    if mode == Mode::Descendant {
        start_descendant(&workspace)?;
        let image = std::env::current_exe()?;
        if workspace
            .join(".brain-launch-qualification-hold-leader")
            .is_file()
            || image.file_name().is_some_and(|name| {
                ["codex.exe", "claude.exe", wrapper::WORKER_FILE]
                    .iter()
                    .any(|expected| name.eq_ignore_ascii_case(expected))
            })
        {
            let deadline = Instant::now() + Duration::from_secs(12);
            while !workspace.join(RELEASE).is_file() {
                if Instant::now() >= deadline {
                    return Err(io::Error::other("inherited fixture was not released"));
                }
                std::thread::sleep(POLL);
            }
        }
    }
    let report = serde_json::json!({
        "summary": "Synthetic Windows Brain launch qualification.",
        "concepts": super::CONCEPT_IDS.iter().map(|id| serde_json::json!({
            "conceptId": id,
            "maturity": 1,
            "rationale": "The disposable repository contains a qualification guide.",
            "nextStep": "Keep the qualification guide with the fixture.",
            "evidencePaths": ["AGENTS.md"]
        })).collect::<Vec<_>>(),
        "recommendations": []
    });
    if claude {
        println!(
            "{}",
            serde_json::json!({"type":"result","subtype":"success","structured_output":report})
        );
        return Ok(());
    }
    println!(
        "{}",
        serde_json::json!({
            "type":"item.completed",
            "item":{"type":"agent_message","text":report.to_string()}
        })
    );
    println!("{}", serde_json::json!({"type":"turn.completed"}));
    Ok(())
}

fn start_descendant(workspace: &Path) -> io::Result<()> {
    // The test descendant retains the exact worker's stdout and stderr.
    let mut descendant = Command::new(std::env::current_exe()?)
        .arg(DESCENDANT)
        .current_dir(workspace)
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if descendant.try_wait()?.is_some() {
            return Err(io::Error::other("fixture descendant exited early"));
        }
        if workspace.join(DESCENDANT_STARTED).is_file() {
            return Ok(());
        }
        std::thread::sleep(POLL);
    }
    Err(io::Error::other(
        "fixture descendant did not retain the streams",
    ))
}

fn run_descendant() -> io::Result<()> {
    write_evidence(
        Path::new(DESCENDANT_STARTED),
        serde_json::json!({ "pid": std::process::id() }),
    )?;
    std::thread::sleep(Duration::from_secs(30));
    Err(io::Error::other("fixture descendant was not terminated"))
}

pub(super) fn write_evidence(path: &Path, value: serde_json::Value) -> io::Result<()> {
    let temp = path.with_extension("tmp");
    fs::write(&temp, value.to_string())?;
    fs::rename(temp, path)
}
