//! Harmless executable and observation hooks for the real registered Brain route.
use super::{CliOutcome, Pending, POLL};
use crate::providers::native_inference::{NativeProfile, RegisteredCodexBinding};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MODEL: &str = "gpt-5.4";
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
    RegisteredCodexBinding::fixture_with_selection(
        &std::env::current_exe()?,
        registered_fixture_enabled,
    )
}

pub(in crate::taskmaster::brain_analysis) fn registered_fixture_launch(
    workspace: &Path,
    model: &str,
    effort: Option<&str>,
    timeout: Duration,
) -> io::Result<Pending> {
    if model != MODEL || effort.is_some() {
        return Err(io::Error::other(
            "registered Brain qualification requires gpt-5.4 with default effort",
        ));
    }
    let mode = Mode::read(workspace)?;
    Pending::reserve_prepared(
        RegisteredTrace {
            workspace: workspace.to_path_buf(),
            mode,
        },
        timeout,
    )
}

pub(in crate::taskmaster::brain_analysis::windows_candidate) struct RegisteredTrace {
    workspace: PathBuf,
    mode: Mode,
}

impl RegisteredTrace {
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
                "outcome": outcome_name
            }),
        );
    }
}

pub(super) fn run_registered_child(flag: Option<&OsStr>) -> bool {
    let outcome = match flag.and_then(OsStr::to_str) {
        Some("exec") => execute_harmless_cli(),
        Some(DESCENDANT) => run_descendant(),
        _ => return false,
    };
    if let Err(error) = outcome {
        eprintln!("registered Windows Brain fixture failed: {error}");
        std::process::exit(1);
    }
    true
}

fn execute_harmless_cli() -> io::Result<()> {
    let workspace = std::env::current_dir()?;
    let mode = Mode::read(&workspace)?;
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let expected = [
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
    let schema_at = expected.len() - 3;
    let canonical_workspace = fs::canonicalize(&workspace)?;
    if args.len() != expected.len()
        || !args
            .iter()
            .zip(expected)
            .enumerate()
            .all(|(index, (actual, expected))| match index {
                6 => fs::canonicalize(actual).is_ok_and(|cwd| canonical_workspace == cwd),
                index if index == schema_at => Path::new(actual).is_file(),
                _ => actual == OsStr::new(expected),
            })
    {
        return Err(io::Error::other(
            "registered invocation arguments or working directory were not preserved",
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

fn write_evidence(path: &Path, value: serde_json::Value) -> io::Result<()> {
    let temp = path.with_extension("tmp");
    fs::write(&temp, value.to_string())?;
    fs::rename(temp, path)
}
