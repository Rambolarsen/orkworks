use std::path::Path;

use serde_json::{json, Map, Value};

use super::{
    portable_reporter_invocation, reconcile_all_platforms, FragmentState, JsonHookHandler,
    ReporterInvocation, ReporterPlatform, ToolHookContract,
};
use crate::harness::integration::{IntegrationActivation, IntegrationCoverage, IntegrationError};

const MARKER: &str = "orkworks:harness-integration:v2:antigravity";
/// Antigravity's `.agents/hooks.json` maps a hook *name* to a definition that
/// holds event arrays, so there is no shared top-level `hooks` object to
/// merge into: OrkWorks owns exactly one named definition.
const OWNED_DEFINITION: &str = "orkworks-harness-integration";
/// `SessionStart` and the first `PreInvocation` capture the conversation ID,
/// `PreInvocation` reports working, and a fully idle `Stop` reports idle.
/// `PreToolUse` is deliberately absent: its hook output carries a permission
/// `decision`, and an observer must never take part in permissions.
const EVENTS: [&str; 3] = ["SessionStart", "PreInvocation", "Stop"];

pub(crate) static HANDLER: JsonHookHandler = JsonHookHandler::new(
    ToolHookContract {
        harness_id: "antigravity",
        additional_reporter_assets: &[],
        tool_name: "Antigravity CLI",
        relative_path: ".agents/hooks.json",
        ownership_marker: MARKER,
        coverage: IntegrationCoverage::Limited,
        reports_attention: true,
        // Workspace hooks ran without a trust prompt in the 2026-11-20 live
        // fixture, unlike Codex's hash-pinned `/hooks` approval.
        activation: IntegrationActivation::Active,
        reports_plan_path: false,
    },
    probe,
    merge,
    remove,
    reconcile_all_platforms,
);

/// Quotes one argument for Windows `cmd.exe` / `CreateProcess` invocation.
///
/// Single quotes (`'...'`) are only delimiters inside an outer PowerShell
/// host; `cmd.exe /c` and `CommandLineToArgvW` pass them verbatim, breaking
/// `powershell.exe -File`, `-Marker`, and `-Event`. Double quotes work under
/// `cmd.exe /c`, `CreateProcess`, and outer PowerShell alike. Reject
/// shell characters that remain active inside double quotes, including
/// typographic double quotes in PowerShell and `!` with `cmd` delayed expansion.
/// Control characters and trailing backslashes are also unsupported.
fn windows_cmd_quote(value: &str) -> Result<String, IntegrationError> {
    if value.contains(['"', '%', '$', '`', '!', '\u{201c}', '\u{201d}', '\u{201e}'])
        || value.chars().any(char::is_control)
        || value.ends_with('\\')
    {
        return Err(IntegrationError::InvalidConfig(
            "Antigravity Windows hook argument contains an unsupported quoting character.".into(),
        ));
    }
    Ok(format!("\"{value}\""))
}

/// Same `$HOME`-relative POSIX command as Codex so a committed file is
/// byte-identical for every teammate (ADR 0036); Windows keeps the resolved
/// absolute path with double-quoted `cmd.exe`-safe arguments.
fn invocation_for_platform(
    platform: ReporterPlatform,
    reporter: &Path,
    event: &str,
) -> Result<ReporterInvocation, IntegrationError> {
    match platform {
        ReporterPlatform::Posix => {
            let mut invocation = portable_reporter_invocation(reporter, MARKER)?;
            invocation
                .shell_command
                .push_str(&format!(" --event {}", super::shell_quote(event)));
            Ok(invocation)
        }
        ReporterPlatform::WindowsPowerShell => {
            let path = reporter.to_string_lossy().into_owned();
            let shell_command = format!(
                "powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File {} -Marker {} -Event {}",
                windows_cmd_quote(&path)?,
                windows_cmd_quote(MARKER)?,
                windows_cmd_quote(event)?,
            );
            Ok(ReporterInvocation {
                program: "powershell.exe".into(),
                args: vec![
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-ExecutionPolicy".into(),
                    "Bypass".into(),
                    "-File".into(),
                    path,
                    "-Marker".into(),
                    MARKER.into(),
                    "-Event".into(),
                    event.into(),
                ],
                shell_command,
            })
        }
    }
}

fn invocation(reporter: &Path, event: &str) -> Result<ReporterInvocation, IntegrationError> {
    invocation_for_platform(ReporterPlatform::current(), reporter, event)
}

fn definition(
    document: &Map<String, Value>,
) -> Result<Option<&Map<String, Value>>, IntegrationError> {
    document.get(OWNED_DEFINITION).map_or(Ok(None), |value| {
        value.as_object().map(Some).ok_or_else(|| {
            IntegrationError::InvalidConfig("Antigravity hook definitions must be objects.".into())
        })
    })
}

fn handlers<'a>(
    definition: &'a Map<String, Value>,
    event: &str,
) -> Result<&'a [Value], IntegrationError> {
    definition.get(event).map_or(Ok(&[][..]), |value| {
        value.as_array().map(Vec::as_slice).ok_or_else(|| {
            IntegrationError::InvalidConfig(format!("Antigravity {event} hooks must be an array."))
        })
    })
}

/// The OrkWorks marker carried by one handler's command, if any.
fn owned_marker(handler: &Value) -> Option<&str> {
    handler
        .get("command")
        .and_then(Value::as_str)
        .and_then(super::codex::extract_marker)
}

fn probe(
    document: &Map<String, Value>,
    reporter: &Path,
) -> Result<FragmentState, IntegrationError> {
    let Some(definition) = definition(document)? else {
        return Ok(FragmentState::Absent);
    };
    let mut installed_events = 0;
    let mut saw_owned = false;
    for (key, value) in definition {
        // Only the three installed events plus the documented `enabled` flag
        // belong to an OrkWorks definition; anything else means a user shaped
        // this definition and replacing it would destroy their configuration.
        if key != "enabled" && !EVENTS.contains(&key.as_str()) {
            return Ok(FragmentState::Ambiguous);
        }
        if key == "enabled" && !value.is_boolean() {
            return Ok(FragmentState::Ambiguous);
        }
    }
    let expected_available = reporter.try_exists().unwrap_or(false);
    for event in EVENTS {
        let event_handlers = handlers(definition, event)?;
        let mut owned_in_event = 0;
        for handler in event_handlers {
            match owned_marker(handler) {
                Some(MARKER) => {
                    owned_in_event += 1;
                    saw_owned = true;
                    let exact = expected_available
                        && handler.get("type").and_then(Value::as_str) == Some("command")
                        && handler
                            .as_object()
                            .is_some_and(|handler| handler.len() == 2)
                        && handler.get("command").and_then(Value::as_str)
                            == Some(invocation(reporter, event)?.shell_command.as_str());
                    installed_events += usize::from(exact);
                }
                _ => return Ok(FragmentState::Ambiguous),
            }
        }
        if owned_in_event > 1 {
            return Ok(FragmentState::Ambiguous);
        }
    }
    if !saw_owned {
        return Ok(FragmentState::Ambiguous);
    }
    if installed_events == EVENTS.len() && definition.get("enabled") != Some(&Value::Bool(false)) {
        Ok(FragmentState::Installed)
    } else {
        Ok(FragmentState::Drifted)
    }
}

fn merge(document: &mut Map<String, Value>, reporter: &Path) -> Result<(), IntegrationError> {
    if remove(document)? == FragmentState::Ambiguous {
        return Err(IntegrationError::OwnershipAmbiguous);
    }
    let mut owned = Map::new();
    for event in EVENTS {
        owned.insert(
            event.into(),
            json!([{"type": "command", "command": invocation(reporter, event)?.shell_command}]),
        );
    }
    document.insert(OWNED_DEFINITION.into(), Value::Object(owned));
    Ok(())
}

fn remove(document: &mut Map<String, Value>) -> Result<FragmentState, IntegrationError> {
    // An all-foreign or hand-edited definition under our name is not ours to
    // delete; the empty reporter path is fine because only ownership matters.
    match probe(document, Path::new(""))? {
        FragmentState::Absent => Ok(FragmentState::Absent),
        FragmentState::Ambiguous => Ok(FragmentState::Ambiguous),
        FragmentState::Installed | FragmentState::Drifted => {
            document.remove(OWNED_DEFINITION);
            Ok(FragmentState::Drifted)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use crate::harness::integration::{
        IntegrationContext, IntegrationHandler, IntegrationOwnership, IntegrationRegistration,
        ReporterAssetResolver,
    };

    #[test]
    fn windows_invocation_uses_double_quotes_and_preserves_spaces_and_apostrophes() {
        let reporter =
            Path::new(r"C:\Users\o'brien user\.orkworks\hook-scripts\report-harness-event.ps1");
        let rendered = invocation_for_platform(
            ReporterPlatform::WindowsPowerShell,
            reporter,
            "SessionStart",
        )
        .unwrap();
        assert_eq!(
            rendered.shell_command,
            r#"powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "C:\Users\o'brien user\.orkworks\hook-scripts\report-harness-event.ps1" -Marker "orkworks:harness-integration:v2:antigravity" -Event "SessionStart""#
        );
        assert_eq!(
            super::super::codex::extract_marker(&rendered.shell_command),
            Some(MARKER)
        );
    }

    #[test]
    fn windows_cmd_quote_rejects_shell_special_chars_and_trailing_backslash() {
        for bad in [
            r#"C:\bad"path\report.ps1"#,
            r"C:\bad%OS%path\report.ps1",
            r"C:\bad!PROFILE!path\report.ps1",
            "C:\\Name \u{201c}Team\\report.ps1",
            "C:\\Name \u{201d}Team\\report.ps1",
            "C:\\Name \u{201e}Team\\report.ps1",
            r"C:\bad$env\report.ps1",
            r"C:\bad`path\report.ps1",
            "C:\\bad\npath\\report.ps1",
            "C:\\bad\rpath\\report.ps1",
            r"C:\trailing\",
        ] {
            assert!(
                matches!(
                    windows_cmd_quote(bad),
                    Err(IntegrationError::InvalidConfig(_))
                ),
                "expected InvalidConfig for {bad:?}"
            );
        }
    }

    #[test]
    fn extract_marker_accepts_double_and_single_quoted_windows_flags() {
        assert_eq!(
            super::super::codex::extract_marker(
                r#"powershell.exe -File "C:\r.ps1" -Marker "orkworks:harness-integration:v2:antigravity" -Event "Stop""#
            ),
            Some(MARKER)
        );
        assert_eq!(
            super::super::codex::extract_marker(
                r#"powershell.exe -File 'C:\r.ps1' -Marker 'orkworks:harness-integration:v2:antigravity' -Event 'Stop'"#
            ),
            Some(MARKER)
        );
        assert_eq!(
            super::super::codex::extract_marker(
                r#"echo "orkworks:harness-integration:v2:antigravity""#
            ),
            None
        );
    }

    #[cfg(windows)]
    fn gitignored_antigravity_workspace() -> tempfile::TempDir {
        let workspace = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(workspace.path()).unwrap();
        let empty_excludes = workspace.path().join("empty-global-excludes");
        std::fs::write(&empty_excludes, "").unwrap();
        repo.config()
            .unwrap()
            .set_str("core.excludesFile", empty_excludes.to_str().unwrap())
            .unwrap();
        std::fs::write(workspace.path().join(".gitignore"), ".agents/hooks.json\n").unwrap();
        workspace
    }

    #[cfg(windows)]
    fn read_http_request(stream: &mut std::net::TcpStream) -> (String, String, Value) {
        use std::io::{Read, Write};
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        let mut header_end = None;
        let mut content_length = 0usize;
        let mut sent_continue = false;
        loop {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0, "unexpected EOF before complete HTTP request");
            raw.extend_from_slice(&buf[..n]);
            if header_end.is_none() {
                if let Some(pos) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                    header_end = Some(pos + 4);
                    let headers_text = String::from_utf8_lossy(&raw[..pos]);
                    let mut expect_continue = false;
                    for line in headers_text.lines().skip(1) {
                        if let Some((name, value)) = line.split_once(':') {
                            if name.eq_ignore_ascii_case("content-length") {
                                content_length = value.trim().parse().unwrap_or(0);
                            } else if name.eq_ignore_ascii_case("expect")
                                && value.to_ascii_lowercase().contains("100-continue")
                            {
                                expect_continue = true;
                            }
                        }
                    }
                    if expect_continue
                        && !sent_continue
                        && raw.len() < header_end.unwrap() + content_length
                    {
                        let _ = stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
                        let _ = stream.flush();
                        sent_continue = true;
                    }
                }
            }
            if let Some(end) = header_end {
                if raw.len() >= end + content_length {
                    break;
                }
            }
        }
        let end = header_end.unwrap();
        let headers_text = String::from_utf8_lossy(&raw[..end - 4]);
        let request_line = headers_text.lines().next().unwrap_or_default();
        let path = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or_default()
            .to_string();
        let auth = headers_text
            .lines()
            .skip(1)
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("authorization")
                    .then(|| value.trim().to_string())
            })
            .unwrap_or_default();
        let body: Value = serde_json::from_slice(&raw[end..end + content_length]).unwrap();
        let _ =
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let _ = stream.flush();
        (path, auth, body)
    }

    #[cfg(windows)]
    #[test]
    fn windows_installed_hook_commands_execute_through_cmd_and_report_identity_and_attention() {
        use std::io::Write;
        use std::net::{TcpListener, TcpStream};
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };

        let workspace = gitignored_antigravity_workspace();
        let home = tempfile::Builder::new()
            .prefix("agy home's ")
            .tempdir()
            .unwrap();
        let resolver = ReporterAssetResolver {
            source_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts"),
            stable_dir: home.path().join(".orkworks").join("hook-scripts"),
        };
        let ctx = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: home.path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &resolver,
        };

        let status = HANDLER.install(&ctx).unwrap();
        assert_eq!(status.registration, IntegrationRegistration::Installed);

        let document: Value = serde_json::from_slice(
            &std::fs::read(workspace.path().join(".agents/hooks.json")).unwrap(),
        )
        .unwrap();
        let owned = &document[OWNED_DEFINITION];
        for event in EVENTS {
            let command = owned[event][0]["command"].as_str().unwrap();
            assert!(
                command.contains(&format!("-Marker \"{MARKER}\"")),
                "Windows Antigravity command must double-quote -Marker: {command}"
            );
            assert!(
                command.contains(&format!("-Event \"{event}\"")),
                "Windows Antigravity command must double-quote -Event: {command}"
            );
            assert!(
                !command.contains("-File '"),
                "Windows Antigravity command must not single-quote -File: {command}"
            );
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let done = Arc::new(AtomicBool::new(false));
        let server_done = Arc::clone(&done);
        // Expect 4 requests: SessionStart identity, PreInvocation(0) identity + working, Stop(fullyIdle) idle.
        let server = std::thread::spawn(move || {
            let mut requests = Vec::new();
            loop {
                let (mut stream, _) = listener.accept().unwrap();
                if server_done.load(Ordering::Acquire) {
                    break;
                }
                requests.push(read_http_request(&mut stream));
            }
            requests
        });

        let cases = [
            (
                "SessionStart",
                json!({"conversationId": "agy-win-conv-1", "cwd": r"C:\work\repo"}),
            ),
            (
                "PreInvocation",
                json!({"conversationId": "agy-win-conv-1", "cwd": r"C:\work\repo", "invocationNum": 0}),
            ),
            (
                "Stop",
                json!({"conversationId": "agy-win-conv-1", "cwd": r"C:\work\repo", "fullyIdle": true}),
            ),
        ];

        for (event, payload) in cases {
            let command = owned[event][0]["command"].as_str().unwrap();
            let mut child = Command::new("cmd.exe")
                .args(["/d", "/s", "/c"])
                .raw_arg(format!("\"{command}\""))
                .env("ORKWORKS_SESSION_ID", "win-agy-session")
                .env("ORKWORKS_PORT", port.to_string())
                .env("ORKWORKS_REPORT_TOKEN", "win-agy-token")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(payload.to_string().as_bytes())
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "{event} failed via cmd.exe ({command}): stderr={}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                "",
                "{event} hook must print nothing to stdout"
            );
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                "",
                "{event} hook must print nothing to stderr"
            );
        }

        done.store(true, Ordering::Release);
        let _ = TcpStream::connect(("127.0.0.1", port));
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 4);
        assert_eq!(requests[0].0, "/sessions/win-agy-session/harness-session");
        assert_eq!(requests[0].1, "Bearer win-agy-token");
        assert_eq!(requests[0].2["harnessSessionId"], "agy-win-conv-1");
        assert_eq!(requests[0].2["source"], "antigravity_hook");
        assert_eq!(requests[0].2["cwd"], r"C:\work\repo");

        assert_eq!(requests[1].0, "/sessions/win-agy-session/harness-session");
        assert_eq!(requests[1].2["harnessSessionId"], "agy-win-conv-1");

        assert_eq!(requests[2].0, "/sessions/win-agy-session/attention");
        assert_eq!(requests[2].1, "Bearer win-agy-token");
        assert_eq!(requests[2].2["status"], "working");
        assert_eq!(requests[2].2["source"], "antigravity_hook");
        assert_eq!(requests[2].2["event"], "PreInvocation");

        assert_eq!(requests[3].0, "/sessions/win-agy-session/attention");
        assert_eq!(requests[3].1, "Bearer win-agy-token");
        assert_eq!(requests[3].2["status"], "idle");
        assert_eq!(requests[3].2["source"], "antigravity_hook");
        assert_eq!(requests[3].2["event"], "Stop");
    }

    #[cfg(windows)]
    #[test]
    fn windows_legacy_single_quoted_fragment_reports_drifted_and_repairs_on_install() {
        let workspace = gitignored_antigravity_workspace();
        let home = tempfile::tempdir().unwrap();
        let resolver = ReporterAssetResolver {
            source_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts"),
            stable_dir: home.path().join(".orkworks").join("hook-scripts"),
        };
        let reporter = resolver.reconcile("report-harness-event.ps1").unwrap();
        let legacy_cmd = |event: &str| {
            format!(
                "powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File '{}' -Marker '{MARKER}' -Event '{event}'",
                reporter.display()
            )
        };
        let target = workspace.path().join(".agents/hooks.json");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(
            &target,
            serde_json::to_vec_pretty(&json!({
                OWNED_DEFINITION: {
                    "SessionStart": [{"type": "command", "command": legacy_cmd("SessionStart")}],
                    "PreInvocation": [{"type": "command", "command": legacy_cmd("PreInvocation")}],
                    "Stop": [{"type": "command", "command": legacy_cmd("Stop")}],
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let ctx = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: home.path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &resolver,
        };
        let drifted = HANDLER.status(&ctx).unwrap();
        assert_eq!(drifted.registration, IntegrationRegistration::Drifted);
        assert_eq!(drifted.ownership, IntegrationOwnership::OrkWorks);

        let repaired = HANDLER.install(&ctx).unwrap();
        assert_eq!(repaired.registration, IntegrationRegistration::Installed);
        assert_eq!(repaired.ownership, IntegrationOwnership::OrkWorks);

        // A foreign double-quoted marker must still read as Ambiguous and refuse overwrite.
        std::fs::write(
            &target,
            serde_json::to_vec_pretty(&json!({
                OWNED_DEFINITION: {
                    "Stop": [{"type": "command", "command": "powershell.exe -File \"C:\\other.ps1\" -Marker \"orkworks:harness-integration:v2:other\" -Event \"Stop\""}]
                }
            }))
            .unwrap(),
        )
        .unwrap();
        let foreign = HANDLER.status(&ctx).unwrap();
        assert_eq!(foreign.ownership, IntegrationOwnership::Ambiguous);
        assert!(matches!(
            HANDLER.install(&ctx),
            Err(IntegrationError::OwnershipAmbiguous)
        ));
    }
}
