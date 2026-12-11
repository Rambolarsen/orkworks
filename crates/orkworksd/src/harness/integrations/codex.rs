use std::path::Path;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::{
    hooks_map, portable_reporter_invocation, reconcile_current, reporter_invocation, FragmentState,
    JsonHookHandler, ReporterInvocation, ReporterPlatform, ToolHookContract,
};
use crate::harness::integration::{IntegrationActivation, IntegrationCoverage, IntegrationError};

/// `portable_reporter_invocation` is POSIX-only (ADR 0036) — Windows keeps
/// the standard, resolved-absolute-path invocation, matching `load()`'s own
/// platform check for which safety gate applies. Without this branch,
/// `probe`/`merge` would write a POSIX-shaped `$HOME`-relative command on
/// Windows even in the untracked-and-ignored case that worked before this
/// change, breaking Windows Codex installs entirely rather than just
/// falling back for the tracked case.
pub(super) const CODEX_EVENTS: [&str; 6] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PermissionRequest",
    "PostToolUse",
    "Stop",
];

fn resolved_base_invocation(reporter: &Path) -> Result<ReporterInvocation, IntegrationError> {
    if ReporterPlatform::current() == ReporterPlatform::Posix {
        portable_reporter_invocation(reporter, MARKER)
    } else {
        Ok(reporter_invocation(reporter, MARKER))
    }
}

fn append_event(
    mut invocation: ReporterInvocation,
    platform: ReporterPlatform,
    event: &str,
) -> ReporterInvocation {
    let event_flag = if platform == ReporterPlatform::Posix {
        "--event"
    } else {
        "-Event"
    };
    invocation.shell_command.push(' ');
    invocation.shell_command.push_str(event_flag);
    invocation.shell_command.push(' ');
    invocation
        .shell_command
        .push_str(&super::shell_quote(event));
    invocation
}

fn append_fingerprint(
    mut invocation: ReporterInvocation,
    platform: ReporterPlatform,
    fingerprint: &str,
) -> ReporterInvocation {
    let fingerprint_flag = if platform == ReporterPlatform::Posix {
        "--hook-fingerprint"
    } else {
        "-HookFingerprint"
    };
    invocation.shell_command.push(' ');
    invocation.shell_command.push_str(fingerprint_flag);
    invocation.shell_command.push(' ');
    invocation
        .shell_command
        .push_str(&super::shell_quote(fingerprint));
    invocation
}

/// Shared source rendering only; no filesystem, environment or eligibility lookup.
pub(super) fn command_bundle(
    base: &ReporterInvocation,
    platform: ReporterPlatform,
) -> (String, [ReporterInvocation; 6]) {
    let invocations = CODEX_EVENTS.map(|event| append_event(base.clone(), platform, event));
    let mut canonical = String::new();
    for invocation in &invocations {
        canonical.push_str(&invocation.shell_command);
        canonical.push('\n');
    }
    let fingerprint = format!("{:x}", Sha256::digest(canonical.as_bytes()));
    let invocations =
        invocations.map(|invocation| append_fingerprint(invocation, platform, &fingerprint));
    (fingerprint, invocations)
}

#[cfg(test)]
fn base_platform_invocation(
    reporter: &Path,
    event: &str,
) -> Result<ReporterInvocation, IntegrationError> {
    Ok(append_event(
        resolved_base_invocation(reporter)?,
        ReporterPlatform::current(),
        event,
    ))
}

fn resolved_command_bundle(
    reporter: &Path,
) -> Result<(String, [ReporterInvocation; 6]), IntegrationError> {
    Ok(command_bundle(
        &resolved_base_invocation(reporter)?,
        ReporterPlatform::current(),
    ))
}

pub(crate) fn current_hook_fingerprint(reporter: &Path) -> Result<String, IntegrationError> {
    Ok(resolved_command_bundle(reporter)?.0)
}

pub(crate) fn hook_fingerprint(reporter: &Path) -> Result<String, IntegrationError> {
    current_hook_fingerprint(reporter)
}

pub(super) const MARKER: &str = "orkworks:harness-integration:v2:codex";
// Codex's hook definitions have no dedicated "name"/marker field (unlike
// Claude's args array or Gemini's "name" key) — ownership is recognized by
// extracting the marker value from inside the single shell-interpreted
// "command" string produced by `reporter_invocation`, which always embeds
// the marker as the quoted value of a `--marker`/`-Marker` flag (POSIX vs
// PowerShell). Requiring that exact flag structure — not just the marker
// text appearing anywhere in the string — keeps an unrelated command that
// merely mentions the marker (e.g. in an echo or comment) from being
// misidentified as ours.
pub(super) const MARKER_PREFIX: &str = "orkworks:harness-integration:";
const MARKER_FLAGS: [(&str, char); 3] = [
    ("--marker '", '\''),
    ("-Marker '", '\''),
    ("-Marker \"", '"'),
];

pub(super) fn extract_marker(command: &str) -> Option<&str> {
    for (flag, closing_quote) in MARKER_FLAGS {
        let Some(pos) = command.find(flag) else {
            continue;
        };
        let rest = &command[pos + flag.len()..];
        if !rest.starts_with(MARKER_PREFIX) {
            continue;
        }
        let end = rest.find(closing_quote).unwrap_or(rest.len());
        return Some(&rest[..end]);
    }
    None
}

pub(crate) static HANDLER: JsonHookHandler = JsonHookHandler::new(
    ToolHookContract {
        harness_id: "codex",
        additional_reporter_assets: &["session-metadata.py"],
        tool_name: "Codex",
        relative_path: ".codex/hooks.json",
        ownership_marker: MARKER,
        coverage: IntegrationCoverage::Limited,
        // Codex requires a one-time `/hooks` approval inside the tool before
        // an installed hook definition actually runs (hash-pinned trust).
        // Installing the file is not the same as it being active yet.
        activation: IntegrationActivation::NeedsTrust,
        reports_attention: true,
        // Codex stays on the terminal-fallback `(printed_plan_path)`
        // because its `apply_patch` hook payload carries patch text rather
        // than a canonical file path — see ADR 0037 / ADR 0038.
        reports_plan_path: false,
    },
    probe,
    merge,
    remove,
    reconcile_codex_reporters,
);

fn reconcile_codex_reporters(
    resolver: &crate::harness::integration::ReporterAssetResolver,
) -> Result<std::path::PathBuf, IntegrationError> {
    resolver.reconcile("session-metadata.py")?;
    reconcile_current(resolver)
}

const TOOL_LABEL: &str = "Codex";

fn marker_state(
    _event: &str,
    group: &Value,
    expected: Option<&ReporterInvocation>,
) -> FragmentState {
    hooks_map::classify_hook_group(
        group,
        MARKER,
        |hook| {
            hook.get("command")
                .and_then(Value::as_str)
                .and_then(extract_marker)
        },
        |hook| {
            expected.is_some_and(|invocation| {
                // merge() never sets an outer "matcher" — it intentionally
                // matches every source for this event. A group edited to add one
                // no longer fires for the complete event contract, so it must
                // not read as Installed.
                group.get("matcher").is_none()
                    && hook.get("type").and_then(Value::as_str) == Some("command")
                    && hook.get("command").and_then(Value::as_str)
                        == Some(invocation.shell_command.as_str())
            })
        },
    )
}

fn probe(
    document: &Map<String, Value>,
    reporter: &Path,
) -> Result<FragmentState, IntegrationError> {
    // A committed fragment can already byte-match this machine's expected
    // command — that's the whole point of the portable rewrite (ADR 0036),
    // since a teammate's tracked .codex/hooks.json can carry a fragment
    // this machine never wrote. But `install()` only reconciles the local
    // reporter-script copy on its Absent/Drifted branch (JsonHookHandler::
    // install, integrations/mod.rs) — it never runs for an already-
    // Installed probe. Before Codex could accept a tracked target, that
    // branch was unreachable on a fresh machine (the target could never be
    // pre-populated), so this gap was latent. Requiring the local reporter
    // script to actually exist before calling a text match "exact" keeps a
    // fresh teammate's probe at Drifted instead of a false Installed, so
    // install() reconciles the missing script instead of leaving a hook
    // that reports installed but can never run.
    let expected_available = reporter.try_exists().unwrap_or(false);
    let has_entries = hooks_map::has_any_event_entries(document, TOOL_LABEL, &CODEX_EVENTS)?;
    let bundle = (expected_available && has_entries)
        .then(|| resolved_command_bundle(reporter))
        .transpose()?;
    probe_command_bundle(document, bundle.as_ref().map(|(_, commands)| commands))
}

fn probe_command_bundle(
    document: &Map<String, Value>,
    expected: Option<&[ReporterInvocation; 6]>,
) -> Result<FragmentState, IntegrationError> {
    hooks_map::probe_event_bundle(
        document,
        TOOL_LABEL,
        &CODEX_EVENTS,
        |event| event,
        |event, group| {
            let invocation = expected.and_then(|commands| {
                CODEX_EVENTS
                    .iter()
                    .position(|known| known == event)
                    .map(|index| &commands[index])
            });
            marker_state(event, group, invocation)
        },
        &[],
        |_, _| FragmentState::Absent,
    )
}

fn merge(document: &mut Map<String, Value>, reporter: &Path) -> Result<(), IntegrationError> {
    if remove(document)? == FragmentState::Ambiguous {
        return Err(IntegrationError::OwnershipAmbiguous);
    }
    let (_, commands) = resolved_command_bundle(reporter)?;
    merge_command_bundle(document, &commands)
}

fn merge_command_bundle(
    document: &mut Map<String, Value>,
    commands: &[ReporterInvocation; 6],
) -> Result<(), IntegrationError> {
    hooks_map::append_event_entries(
        document,
        TOOL_LABEL,
        CODEX_EVENTS
            .into_iter()
            .zip(commands)
            .map(|(event, invocation)| {
                (
                    event,
                    json!({
                        "hooks":[{"type":"command","command":invocation.shell_command}]
                    }),
                )
            }),
    )
}

fn remove(document: &mut Map<String, Value>) -> Result<FragmentState, IntegrationError> {
    // One OrkWorks group per event is the owned shape. Multiple owned groups
    // for the same event are ambiguous, while one group on each of the six
    // Codex events is the complete bundle and must be removable as one unit.
    hooks_map::remove_event_bundle(
        document,
        TOOL_LABEL,
        &CODEX_EVENTS,
        |event| event,
        |event, group| marker_state(event, group, None),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::integration::{
        IntegrationContext, IntegrationHandler, ReporterAssetResolver,
    };
    use crate::test_support::FakeHome;
    use std::io::Write;

    fn reporter_path(home: &std::path::Path) -> std::path::PathBuf {
        home.join(".orkworks/hook-scripts")
            .join(ReporterPlatform::current().asset_name())
    }

    /// Resolve native reporter commands in an exact-test child with a private
    /// HOME, rather than changing the test runner's process-global environment.
    fn isolated_reporter_home(test: &str) -> Option<std::path::PathBuf> {
        const CHILD: &str = "ORKWORKS_CODEX_REPORTER_FIXTURE_CHILD";
        const RESTORED: &str = "codex reporter fixture home restored";
        const PREFIX: &str = "orkworks-codex-reporter-";
        if let Some(child_test) = std::env::var_os(CHILD) {
            assert_eq!(child_test, test);
            let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
            assert_eq!(home.parent(), Some(std::env::temp_dir().as_path()));
            assert!(home
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(PREFIX));
            let unrelated = tempfile::tempdir().unwrap();
            let failure = std::panic::catch_unwind(|| {
                let _home = FakeHome::set(unrelated.path());
                panic!("intentional unrelated reporter fixture failure");
            });
            assert_eq!(
                failure.unwrap_err().downcast_ref::<&str>().copied(),
                Some("intentional unrelated reporter fixture failure")
            );
            assert_eq!(std::env::var_os("HOME").as_deref(), Some(home.as_os_str()));
            println!("{RESTORED}");
            return Some(home);
        }

        let home = tempfile::Builder::new().prefix(PREFIX).tempdir().unwrap();
        let name = format!("harness::integrations::codex::tests::{test}");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture"])
            .env(CHILD, test)
            .env("HOME", home.path())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("isolated Codex reporter fixture {test} timed out");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let restored = stdout.contains(RESTORED);
        let poisoned = String::from_utf8_lossy(&output.stderr).contains("PoisonError");
        assert!(
            output.status.success() && restored && stdout.contains("test result: ok. 1 passed; 0 failed;"),
            "isolated Codex reporter fixture {test} failed: {} (home restored: {restored}, poison error: {poisoned})",
            output.status
        );
        None
    }

    // The manual consumers must copy the final producer result, never reassemble it.
    #[test]
    fn manual_consumers_use_the_exact_returned_bundle() {
        let base = super::super::portable_reporter_invocation_from_path(
            Path::new("$HOME/.orkworks/hook-scripts/report-harness-event.sh"),
            MARKER,
        );
        let (_, mut commands) = command_bundle(&base, ReporterPlatform::Posix);
        for command in &mut commands {
            command.shell_command.push_str(" --shared-final-assembly");
        }
        let mut document = Map::new();
        merge_command_bundle(&mut document, &commands).unwrap();
        let fixture: Value =
            serde_json::from_str(include_str!("codex_fragment_vectors.json")).unwrap();
        for (index, event) in CODEX_EVENTS.iter().enumerate() {
            let expected = format!(
                "{} --shared-final-assembly",
                fixture["posix"]["commands"][index].as_str().unwrap()
            );
            assert_eq!(document["hooks"][event][0]["hooks"][0]["command"], expected);
        }
        assert!(matches!(
            probe_command_bundle(&document, Some(&commands)).unwrap(),
            FragmentState::Installed
        ));
    }

    #[cfg(unix)]
    #[test]
    fn probe_keeps_bundle_resolution_lazy_for_absent_reporter_or_groups() {
        let Some(home) = isolated_reporter_home(
            "probe_keeps_bundle_resolution_lazy_for_absent_reporter_or_groups",
        ) else {
            return;
        };
        let outside = tempfile::tempdir().unwrap();
        let reporter = outside.path().join("reporter.sh");
        assert!(!reporter.starts_with(&home));
        std::fs::write(&reporter, "fixture").unwrap();
        assert!(matches!(
            probe(&Map::new(), &reporter).unwrap(),
            FragmentState::Absent
        ));
        let fixture: Value =
            serde_json::from_str(include_str!("codex_fragment_vectors.json")).unwrap();
        let carrier: Value =
            serde_json::from_str(fixture["posix"]["canonical"].as_str().unwrap()).unwrap();
        let document = carrier.as_object().unwrap();
        assert!(matches!(
            probe(document, &outside.path().join("missing")).unwrap(),
            FragmentState::Drifted
        ));
        // With groups and a present reporter, the invalid home-relative context is read.
        assert!(probe(document, &reporter).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn manual_posix_bundle_matches_independent_source_fixture() {
        let Some(home) =
            isolated_reporter_home("manual_posix_bundle_matches_independent_source_fixture")
        else {
            return;
        };
        let reporter = reporter_path(&home);
        let vectors: Value =
            serde_json::from_str(include_str!("codex_fragment_vectors.json")).unwrap();
        let expected: Value =
            serde_json::from_str(vectors["posix"]["canonical"].as_str().unwrap()).unwrap();
        let mut document = Map::new();
        merge(&mut document, &reporter).unwrap();
        assert_eq!(Value::Object(document), expected);
        assert_eq!(
            current_hook_fingerprint(&reporter).unwrap(),
            vectors["posix"]["fingerprint"].as_str().unwrap()
        );
    }

    fn gitignored_workspace(home: &Path) -> std::path::PathBuf {
        let workspace = home.join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        git2::Repository::init(&workspace).unwrap();
        std::fs::write(workspace.join(".gitignore"), ".codex/hooks.json\n").unwrap();
        workspace
    }

    #[test]
    fn marker_state_treats_a_foreign_harness_marker_as_ambiguous_not_drifted() {
        // A stray Claude Code marker sitting alone in .codex/hooks.json (e.g.
        // copy-pasted by mistake) must never be treated as codex's own
        // fragment with a stale invocation — that would make install/
        // uninstall silently overwrite or delete a different harness's hook.
        // The ambiguity check runs before the exact-match check, so a
        // placeholder invocation is fine here — its content is never read.
        let group = json!({
            "hooks": [
                {
                    "type": "command",
                    "command": "/path/to/report-harness-event.sh --marker 'orkworks:harness-integration:v2:claude-code'"
                }
            ]
        });
        let invocation = ReporterInvocation {
            program: String::new(),
            args: vec![],
            shell_command: String::new(),
        };

        assert_eq!(
            marker_state("SessionStart", &group, Some(&invocation)),
            FragmentState::Ambiguous
        );
    }

    #[test]
    fn merge_writes_session_start_nested_under_hooks_object_matching_the_real_codex_schema() {
        // The real .codex/hooks.json committed in this repo (installed by
        // APM's ponytail plugin) nests every event, including SessionStart,
        // under a top-level "hooks" object — the same shape claude.rs and
        // gemini.rs already use for their own events. A prior version of
        // this handler read/wrote a root-level "SessionStart" key instead,
        // which Codex silently ignores.
        let mut document = Map::new();
        document.insert(
            "hooks".into(),
            json!({
                "Stop": [{"hooks": [{"type": "command", "command": "some-other-hook.sh"}]}]
            }),
        );
        let Some(home) = isolated_reporter_home(
            "merge_writes_session_start_nested_under_hooks_object_matching_the_real_codex_schema",
        ) else {
            return;
        };

        merge(&mut document, &reporter_path(&home)).unwrap();

        let hooks = document
            .get("hooks")
            .and_then(Value::as_object)
            .expect("hooks object");
        assert!(
            hooks.contains_key("Stop"),
            "must preserve the existing Stop hook group"
        );
        let session_start = hooks
            .get("SessionStart")
            .and_then(Value::as_array)
            .expect("SessionStart must be nested under hooks");
        assert_eq!(session_start.len(), 1);
        assert!(
            document.get("SessionStart").is_none(),
            "must not also write a stray root-level SessionStart key"
        );
    }

    #[test]
    fn merge_writes_the_codex_six_event_bundle_without_dropping_foreign_hooks() {
        let mut document = Map::new();
        document.insert(
            "hooks".into(),
            json!({
                "Stop": [{
                    "hooks": [{"type": "command", "command": "user-stop"}]
                }]
            }),
        );
        let Some(home) = isolated_reporter_home(
            "merge_writes_the_codex_six_event_bundle_without_dropping_foreign_hooks",
        ) else {
            return;
        };

        merge(&mut document, &reporter_path(&home)).unwrap();

        let hooks = document["hooks"].as_object().unwrap();
        let (event_flag, fingerprint_flag) = if cfg!(windows) {
            ("-Event", "-HookFingerprint")
        } else {
            ("--event", "--hook-fingerprint")
        };
        for event in [
            "SessionStart",
            "UserPromptSubmit",
            "PreToolUse",
            "PermissionRequest",
            "PostToolUse",
            "Stop",
        ] {
            let groups = hooks[event].as_array().unwrap();
            let command = groups
                .last()
                .and_then(|group| group["hooks"].as_array())
                .and_then(|entries| entries.first())
                .and_then(|entry| entry["command"].as_str())
                .unwrap();
            assert!(
                command.contains(&format!("{event_flag} '{event}'")),
                "incorrect event argument in {event}: {command}"
            );
            assert!(
                command.contains(&format!("{fingerprint_flag} '")),
                "missing fingerprint in {event}: {command}"
            );
        }
        assert_eq!(hooks["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(hooks["Stop"][0]["hooks"][0]["command"], "user-stop");
    }

    #[cfg(unix)]
    #[test]
    fn reporter_captures_redacted_pre_permission_and_post_tool_events_locally() {
        let home = tempfile::tempdir().unwrap();
        let diagnostic_path = home
            .path()
            .join(".orkworks/hook-scripts/report-harness-event-diagnostic.json");
        std::fs::create_dir_all(diagnostic_path.parent().unwrap()).unwrap();
        std::fs::write(
            &diagnostic_path,
            json!({
                "codexPayloadCapture": [{
                        "event": "PermissionRequest",
                        "payloadKeys": ["api_key", "password", "hook_event_name"],
                        "payloadScalars": {
                            "hook_event_name": "PermissionRequest",
                            "turn_id": "private-old-turn-id"
                        }
                    }]
            })
            .to_string(),
        )
        .unwrap();
        let stub_bin = home.path().join("bin");
        std::fs::create_dir_all(&stub_bin).unwrap();
        let curl_stub = stub_bin.join("curl");
        let curl_calls = home.path().join("curl-calls");
        std::fs::write(
            &curl_stub,
            "#!/bin/sh\nprintf x >> \"$CURL_CALL_LOG\"\nprintf 200\n",
        )
        .unwrap();
        let mut curl_permissions = std::fs::metadata(&curl_stub).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        curl_permissions.set_mode(0o700);
        std::fs::set_permissions(&curl_stub, curl_permissions).unwrap();
        let reporter =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/report-harness-event.sh");

        let mut children = Vec::new();
        for (event, payload) in [
            (
                "PreToolUse",
                json!({
                    "session_id": "private-harness-session-id",
                    "transcript_path": "/private/transcript.jsonl",
                    "cwd": "/private/workspace",
                    "hook_event_name": "PreToolUse",
                    "permission_mode": "default",
                    "turn_id": "turn-abc123",
                    "tool_name": "Bash",
                    "tool_use_id": "call-123",
                    "tool_input": { "command": "private-command-text" },
                    "api_key": "private-api-key-value",
                    "password": "private-password-value",
                    "secret": "private-secret-value",
                    "model": "private-model-name"
                }),
            ),
            (
                "PermissionRequest",
                json!({
                    "session_id": "private-harness-session-id",
                    "transcript_path": "/private/transcript.jsonl",
                    "cwd": "/private/workspace",
                    "hook_event_name": "PermissionRequest",
                    "permission_mode": "default",
                    "turn_id": "turn-abc123",
                    "tool_name": "Bash",
                    "tool_input": { "command": "private-command-text" },
                    "api_key": "private-api-key-value",
                    "password": "private-password-value",
                    "secret": "private-secret-value",
                    "model": "private-model-name"
                }),
            ),
            (
                "PostToolUse",
                json!({
                    "session_id": "private-harness-session-id",
                    "transcript_path": "/private/transcript.jsonl",
                    "cwd": "/private/workspace",
                    "hook_event_name": "PostToolUse",
                    "permission_mode": "default",
                    "turn_id": "turn-abc123",
                    "tool_name": "Bash",
                    "tool_use_id": "call-123",
                    "tool_input": { "command": "private-command-text" },
                    "api_key": "private-api-key-value",
                    "password": "private-password-value",
                    "secret": "private-secret-value",
                    "tool_response": "private-tool-response"
                }),
            ),
        ] {
            let mut child = std::process::Command::new("bash")
                .arg(&reporter)
                .args([
                    "--marker",
                    "orkworks:harness-integration:v2:codex",
                    "--event",
                    event,
                ])
                .env_clear()
                .env(
                    "PATH",
                    format!(
                        "{}:{}",
                        stub_bin.display(),
                        std::env::var("PATH").unwrap_or_default()
                    ),
                )
                .env("HOME", home.path())
                .env("ORKWORKS_SESSION_ID", "private-orkworks-session-id")
                .env("ORKWORKS_PORT", "1")
                .env("ORKWORKS_REPORT_TOKEN", "private-report-token")
                .env("CURL_CALL_LOG", &curl_calls)
                .stdin(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(payload.to_string().as_bytes())
                .unwrap();
            children.push((event, child));
        }
        for (_, child) in &mut children {
            assert!(child.wait().unwrap().success());
        }

        assert_eq!(std::fs::read_to_string(&curl_calls).unwrap(), "xx");
        assert!(
            home.path()
                .join(".orkworks/hook-scripts/report-harness-event-diagnostic.lock")
                .is_file(),
            "the persistent lock protects concurrent diagnostic updates"
        );

        let diagnostic = std::fs::read_to_string(diagnostic_path).unwrap();
        let diagnostic_json: Value = serde_json::from_str(&diagnostic).unwrap();
        let captured = diagnostic_json["codexPayloadCapture"]
            .as_array()
            .expect("capture has a bounded ordered event sequence");
        assert_eq!(captured.len(), 4);
        assert_eq!(captured[0]["event"], "PermissionRequest");
        assert_eq!(
            captured[0]["payloadScalars"]["turn_id"],
            "private-old-turn-id"
        );
        assert_eq!(captured[0]["payloadKeys"], json!(["hook_event_name"]));
        let by_event = captured
            .iter()
            .map(|capture| (capture["event"].as_str().unwrap(), capture))
            .collect::<std::collections::HashMap<_, _>>();
        for event in ["PreToolUse", "PermissionRequest", "PostToolUse"] {
            let entry = by_event[event];
            assert_eq!(entry["payloadScalars"]["hook_event_name"], event);
            assert_eq!(entry["payloadScalars"]["permission_mode"], "default");
            assert_eq!(entry["payloadScalars"]["turn_id"], "turn-abc123");
            assert_eq!(entry["payloadScalars"]["tool_name"], "Bash");
            if event == "PermissionRequest" {
                assert!(entry["payloadScalars"].get("tool_use_id").is_none());
                assert!(!entry["payloadKeys"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("tool_use_id")));
            } else {
                assert_eq!(entry["payloadScalars"]["tool_use_id"], "call-123");
            }
            for key in ["hook_event_name", "permission_mode", "turn_id", "tool_name"] {
                assert!(entry["payloadKeys"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(key)));
            }
            assert_eq!(
                entry["payloadKeys"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("tool_use_id")),
                event != "PermissionRequest"
            );
            for forbidden_key in ["api_key", "password", "secret"] {
                assert!(!entry["payloadKeys"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(forbidden_key)));
            }
        }
        let post_tool_capture = by_event["PostToolUse"];
        assert_eq!(
            post_tool_capture["attentionPost"]["result"],
            "skipped_capture_only"
        );
        assert_eq!(
            post_tool_capture["harnessSessionPost"]["result"],
            "skipped_capture_only"
        );
        for event in ["PreToolUse", "PostToolUse"] {
            assert_eq!(
                by_event[event]["attentionPost"]["result"],
                "skipped_capture_only"
            );
            assert_eq!(
                by_event[event]["harnessSessionPost"]["result"],
                "skipped_capture_only"
            );
        }
        assert_eq!(
            by_event["PreToolUse"]["payloadScalars"]["tool_use_id"],
            by_event["PostToolUse"]["payloadScalars"]["tool_use_id"],
            "pre/post events must retain the invocation key needed for the live sequence check"
        );
        for forbidden in [
            "private-harness-session-id",
            "/private/transcript.jsonl",
            "/private/workspace",
            "private-command-text",
            "private-api-key-value",
            "private-password-value",
            "private-secret-value",
            "private-tool-response",
            "private-model-name",
            "private-orkworks-session-id",
            "private-report-token",
        ] {
            assert!(
                !diagnostic.contains(forbidden),
                "diagnostic leaked {forbidden}"
            );
        }
        for event in ["PreToolUse", "PermissionRequest", "PostToolUse"] {
            for forbidden_key in ["session_id", "transcript_path", "cwd", "tool_input"] {
                assert!(!by_event[event]["payloadKeys"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(forbidden_key)));
            }
        }
    }

    #[test]
    fn extract_marker_ignores_the_marker_text_appearing_outside_the_marker_flag() {
        // A user's unrelated command that merely mentions the marker string
        // (e.g. in an echo or a comment) must not be claimed as ours.
        let command = "echo 'see orkworks:harness-integration:v2:codex in the docs'";
        assert_eq!(extract_marker(command), None);
    }

    #[test]
    fn marker_state_reports_drifted_when_a_matcher_narrows_which_sources_fire() {
        // merge() never sets "matcher" (it intentionally matches every
        // source). A group edited to add one, e.g. "matcher":"resume", no
        // longer fires on startup/clear/compact even though the inner
        // command is byte-for-byte what we generate — it must not be
        // reported Installed.
        let Some(home) = isolated_reporter_home(
            "marker_state_reports_drifted_when_a_matcher_narrows_which_sources_fire",
        ) else {
            return;
        };
        let invocation = base_platform_invocation(&reporter_path(&home), "SessionStart").unwrap();
        let group = json!({
            "matcher": "resume",
            "hooks": [
                {"type": "command", "command": invocation.shell_command}
            ]
        });

        assert_eq!(
            marker_state("SessionStart", &group, Some(&invocation)),
            FragmentState::Drifted
        );
    }

    // These three tests exercise merge()/probe() through the resolved command bundle,
    // which is POSIX-only by design (ADR 0036) — on Windows it takes the
    // reporter_invocation branch instead, producing a powershell.exe/-File
    // command these assertions don't expect.
    #[cfg(unix)]
    #[test]
    fn merge_writes_a_home_relative_command_not_an_absolute_path() {
        let Some(home) =
            isolated_reporter_home("merge_writes_a_home_relative_command_not_an_absolute_path")
        else {
            return;
        };
        let mut document = Map::new();

        merge(&mut document, &reporter_path(&home)).unwrap();

        let command = document["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(
            command.starts_with("\"$HOME/"),
            "expected a $HOME-relative command, got: {command}"
        );
        assert!(
            !command.contains(home.to_str().unwrap()),
            "command must not embed the real (machine-specific) home directory: {command}"
        );
        assert!(
            command.contains("--hook-fingerprint '"),
            "Codex hook command must identify the exact definition: {command}"
        );
    }

    #[test]
    fn hook_fingerprint_changes_when_the_reporter_command_changes() {
        let Some(home) =
            isolated_reporter_home("hook_fingerprint_changes_when_the_reporter_command_changes")
        else {
            return;
        };
        let first = hook_fingerprint(&reporter_path(&home)).unwrap();
        let second = hook_fingerprint(&reporter_path(&home.join("alternate"))).unwrap();
        assert_ne!(first, second);
        assert_eq!(first.len(), 64);
    }

    #[cfg(unix)]
    #[test]
    fn probe_reports_installed_after_merge_and_drifted_for_a_pre_portable_absolute_path_fragment() {
        let Some(home) = isolated_reporter_home("probe_reports_installed_after_merge_and_drifted_for_a_pre_portable_absolute_path_fragment") else { return; };
        let script = reporter_path(&home);
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        let mut document = Map::new();
        merge(&mut document, &script).unwrap();
        assert_eq!(probe(&document, &script).unwrap(), FragmentState::Installed);

        // Simulates a fragment written by a pre-fix OrkWorks version, which
        // embedded the resolved absolute path instead of a $HOME-relative
        // one — must read as Drifted (triggering reconciliation on the next
        // install), never silently as Installed.
        let mut stale = Map::new();
        stale.insert(
            "hooks".into(),
            json!({
                "SessionStart": [{
                    "hooks": [{
                        "type": "command",
                        "command": format!(
                            "{} --marker '{}'",
                            reporter_path(&home).display(),
                            MARKER
                        )
                    }]
                }]
            }),
        );
        assert_eq!(
            probe(&stale, &reporter_path(&home)).unwrap(),
            FragmentState::Drifted
        );
    }

    #[test]
    fn probe_reports_ambiguous_when_one_event_has_two_owned_groups() {
        let Some(home) =
            isolated_reporter_home("probe_reports_ambiguous_when_one_event_has_two_owned_groups")
        else {
            return;
        };
        let script = reporter_path(&home);
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        let mut document = Map::new();
        merge(&mut document, &script).unwrap();

        let duplicate = document["hooks"]["SessionStart"][0].clone();
        document["hooks"]["SessionStart"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);

        assert_eq!(probe(&document, &script).unwrap(), FragmentState::Ambiguous);
    }

    #[test]
    fn probe_reports_ambiguous_when_duplicate_event_replaces_a_missing_event() {
        let Some(home) = isolated_reporter_home(
            "probe_reports_ambiguous_when_duplicate_event_replaces_a_missing_event",
        ) else {
            return;
        };
        let script = reporter_path(&home);
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        let mut document = Map::new();
        merge(&mut document, &script).unwrap();

        let hooks = document["hooks"].as_object_mut().unwrap();
        hooks.remove("Stop");
        let duplicate = hooks["SessionStart"][0].clone();
        hooks["SessionStart"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);

        assert_eq!(probe(&document, &script).unwrap(), FragmentState::Ambiguous);
    }

    #[tokio::test]
    async fn metadata_helper_drift_requires_reconciliation() {
        use crate::harness::integration::IntegrationRegistration;
        let Some(home) = crate::test_support::isolated_git_fixture::home(
            "harness::integrations::codex::tests::metadata_helper_drift_requires_reconciliation",
            "orkworks-reporter-git-",
            "codex.rs",
        )
        .await
        else {
            return;
        };
        let workspace = gitignored_workspace(&home);
        let source = home.join("source");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(
            source
                .as_path()
                .join(ReporterPlatform::current().asset_name()),
            "reporter",
        )
        .unwrap();
        std::fs::write(source.as_path().join("session-metadata.py"), "helper-v1").unwrap();
        let resolver = ReporterAssetResolver {
            source_dir: source.as_path().to_path_buf(),
            stable_dir: home.as_path().join(".orkworks/hook-scripts"),
        };
        let ctx = IntegrationContext {
            workspace: workspace.as_path(),
            workspace_metadata: None,
            orkworks_root: home.as_path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &resolver,
        };
        HANDLER.install(&ctx).unwrap();
        assert_eq!(
            HANDLER.status(&ctx).unwrap().registration,
            IntegrationRegistration::Installed
        );
        let helper = resolver.stable_path("session-metadata.py").unwrap();
        for content in [None, Some("corrupted")] {
            if let Some(content) = content {
                std::fs::write(&helper, content).unwrap();
            } else {
                std::fs::remove_file(&helper).unwrap();
            }
            let status = HANDLER.status(&ctx).unwrap();
            assert_eq!(status.registration, IntegrationRegistration::Drifted);
            assert!(status
                .diagnostics
                .iter()
                .any(|d| d.action.as_deref() == Some("reconcile")));
            HANDLER.install(&ctx).unwrap();
            assert_eq!(
                HANDLER.status(&ctx).unwrap().registration,
                IntegrationRegistration::Installed
            );
        }
        std::fs::write(source.as_path().join("session-metadata.py"), "helper-v2").unwrap();
        assert_eq!(
            HANDLER.status(&ctx).unwrap().registration,
            IntegrationRegistration::Drifted
        );
        HANDLER.install(&ctx).unwrap();
        assert_eq!(std::fs::read_to_string(helper).unwrap(), "helper-v2");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn installed_session_start_command_delivers_api_only_instructions() {
        use std::process::{Command, Stdio};
        let Some(home) = crate::test_support::isolated_git_fixture::home(
            "harness::integrations::codex::tests::installed_session_start_command_delivers_api_only_instructions",
            "metadata home '",
            "codex.rs",
        ).await else { return; };
        let workspace = gitignored_workspace(&home);
        let resolver = ReporterAssetResolver {
            source_dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts"),
            stable_dir: home.as_path().join(".orkworks/hook-scripts"),
        };
        let ctx = IntegrationContext {
            workspace: workspace.as_path(),
            workspace_metadata: None,
            orkworks_root: home.as_path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &resolver,
        };
        HANDLER.install(&ctx).unwrap();
        let document: Value = serde_json::from_slice(
            &std::fs::read(workspace.as_path().join(".codex/hooks.json")).unwrap(),
        )
        .unwrap();
        let command = document["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        for (marker, version) in [
            ("ORKWORKS_SESSION_METADATA_API_VERSION", "1"),
            ("ORKWORKS_SESSION_STORAGE_PROTOCOL", "sidecar-v1"),
        ] {
            let mut child = Command::new("bash")
                .args(["-c", command])
                .env("HOME", home.as_path())
                .env_remove("ORKWORKS_SESSION_METADATA_API_VERSION")
                .env_remove("ORKWORKS_SESSION_STORAGE_PROTOCOL")
                .env(marker, version)
                .env_remove("ORKWORKS_PORT")
                .env_remove("ORKWORKS_SESSION_ID")
                .env_remove("ORKWORKS_REPORT_TOKEN")
                .env_remove("ORKWORKS_CODEX_NATIVE_APPROVAL")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(br#"{"session_id":"root-id","source":"startup"}"#)
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let context: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(
                context["hookSpecificOutput"]["hookEventName"],
                "SessionStart"
            );
            let text = context["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .unwrap();
            assert!(text.contains("API-only"));
            assert!(text.contains("bootstrap"));
            if marker == "ORKWORKS_SESSION_STORAGE_PROTOCOL" {
                assert!(text.contains("ordinary session storage"));
            }
        }
        assert!(resolver
            .stable_path("session-metadata.py")
            .unwrap()
            .is_file());
    }

    #[tokio::test]
    async fn install_reconciles_a_stale_reporter_even_when_the_hook_bundle_is_installed() {
        let Some(home) = crate::test_support::isolated_git_fixture::home(
            "harness::integrations::codex::tests::install_reconciles_a_stale_reporter_even_when_the_hook_bundle_is_installed",
            "orkworks-reporter-git-",
            "codex.rs",
        ).await else { return; };
        let workspace = gitignored_workspace(&home);
        let source = home.join("source");
        std::fs::create_dir(&source).unwrap();
        let asset_name = ReporterPlatform::current().asset_name();
        let source_asset = source.as_path().join(asset_name);
        std::fs::write(&source_asset, "current reporter\n").unwrap();
        std::fs::write(
            source.as_path().join("session-metadata.py"),
            "current helper\n",
        )
        .unwrap();
        let resolver = ReporterAssetResolver {
            source_dir: source.as_path().to_path_buf(),
            stable_dir: home.as_path().join(".orkworks/hook-scripts"),
        };
        let ctx = IntegrationContext {
            workspace: workspace.as_path(),
            workspace_metadata: None,
            orkworks_root: home.as_path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &resolver,
        };

        HANDLER.install(&ctx).unwrap();
        let stable_asset = resolver.stable_path(asset_name).unwrap();
        let stable_helper = resolver.stable_path("session-metadata.py").unwrap();
        assert_eq!(
            std::fs::read_to_string(&stable_helper).unwrap(),
            "current helper\n"
        );
        std::fs::write(&stable_helper, "stale helper\n").unwrap();
        std::fs::write(&stable_asset, "stale reporter\n").unwrap();

        HANDLER.install(&ctx).unwrap();

        assert_eq!(
            std::fs::read_to_string(stable_asset).unwrap(),
            "current reporter\n"
        );
        assert_eq!(
            std::fs::read_to_string(&stable_helper).unwrap(),
            "current helper\n"
        );
    }

    #[test]
    fn probe_reports_drifted_not_installed_when_the_local_reporter_script_is_missing() {
        // A teammate's tracked .codex/hooks.json can already carry a
        // byte-identical, committed OrkWorks fragment (that's the whole
        // point of the portable rewrite) on a machine that has never
        // reconciled its own copy of the reporter script — reconcile only
        // runs from install()'s Absent/Drifted branch. If probe() called
        // this Installed anyway, the UI would show "installed" for a hook
        // that can never actually run, with no install-time trigger left
        // to fix it. Building the document via merge() (rather than a
        // second home-scoped tempdir) keeps the command text real
        // without ever writing the reporter script to disk.
        let Some(home) = isolated_reporter_home(
            "probe_reports_drifted_not_installed_when_the_local_reporter_script_is_missing",
        ) else {
            return;
        };
        let mut document = Map::new();
        merge(&mut document, &reporter_path(&home)).unwrap();

        assert_eq!(
            probe(&document, &reporter_path(&home)).unwrap(),
            FragmentState::Drifted
        );
    }
}
