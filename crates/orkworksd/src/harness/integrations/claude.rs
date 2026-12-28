use std::path::Path;

use serde_json::{json, Map, Value};

use super::{
    event_reporter_invocation_for_platform, hooks_map, reconcile_current, FragmentState,
    JsonHookHandler, ReporterInvocation, ReporterPlatform, ToolHookContract,
};
use crate::harness::integration::{IntegrationActivation, IntegrationCoverage, IntegrationError};

const fn clear_asset(platform: ReporterPlatform) -> &'static str {
    match platform {
        ReporterPlatform::Posix => "report-claude-clear-end.sh",
        ReporterPlatform::WindowsPowerShell => "report-claude-clear-end.ps1",
    }
}

const JOBS: &str = "report-claude-jobs.py";
const CLEAR_ASSETS: &[&str] = &[clear_asset(ReporterPlatform::current())];
const CURRENT_ASSETS: &[&str] = if cfg!(target_os = "macos") {
    &[clear_asset(ReporterPlatform::current()), JOBS]
} else {
    CLEAR_ASSETS
};

const MARKER: &str = "orkworks:harness-integration:v2:claude-code";

pub(crate) const HANDLER: JsonHookHandler = JsonHookHandler::new(
    ToolHookContract {
        harness_id: "claude-code",
        additional_reporter_assets: CURRENT_ASSETS,
        tool_name: "Claude Code",
        relative_path: ".claude/settings.local.json",
        ownership_marker: MARKER,
        coverage: IntegrationCoverage::Limited,
        reports_attention: true,
        activation: IntegrationActivation::Active,
        // ADR 0038: Claude's PostToolUse Write|Edit hook forwards the
        // written file path to /sessions/:id/plan-path, giving the sidecar
        // a deterministic association that the terminal-text fallback can
        // mislead. Only Claude's PostToolUse payload exposes a canonical
        // `tool_input.file_path`; other JsonHookHandlers stay false.
        reports_plan_path: true,
    },
    probe,
    merge,
    remove,
    |resolver| {
        for asset in CURRENT_ASSETS {
            resolver.reconcile(asset)?;
        }
        reconcile_current(resolver)
    },
);

// Only for propagation from a parent which passes the complete previous
// ownership and asset checks. Explicit setup always uses HANDLER.
pub(super) static PRE_JOBS_HANDLER: JsonHookHandler = JsonHookHandler {
    contract: ToolHookContract {
        additional_reporter_assets: CLEAR_ASSETS,
        ..HANDLER.contract
    },
    reconcile: |resolver| {
        resolver.reconcile(clear_asset(ReporterPlatform::current()))?;
        reconcile_current(resolver)
    },
    ..HANDLER
};

pub(super) static PRE_CLEAR_HANDLER: JsonHookHandler = JsonHookHandler {
    contract: ToolHookContract {
        additional_reporter_assets: &[],
        ..HANDLER.contract
    },
    reconcile: reconcile_current,
    ..HANDLER
};

/// Current turn/path hooks must be synchronous; notification/lifecycle and
/// legacy-entry ownership scans accept either async setting.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AsyncSpec {
    Any,
    SyncMandatory,
}

/// The owned events Claude's installer attaches. The matcher, reporter
/// flag set, and async constraint vary per-event; `EventProfile` keeps the
/// per-event variation in one place so `marker_state`/`merge`/`probe`/
/// `remove` never disagree about which event has which contract.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EventProfile {
    SessionStart,
    SessionEnd,
    SubagentStart,
    SubagentStop,
    Stop,
    Notification,
    UserPromptSubmit,
    // Retained only to identify and remove owned legacy registration.
    PreToolUse,
    PostToolUse,
}

impl EventProfile {
    fn event_name(self) -> &'static str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::SessionEnd => "SessionEnd",
            Self::SubagentStart => "SubagentStart",
            Self::SubagentStop => "SubagentStop",
            Self::Stop => "Stop",
            Self::Notification => "Notification",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::PreToolUse => "PreToolUse",
            Self::PostToolUse => "PostToolUse",
        }
    }

    fn matcher(self) -> &'static str {
        match self {
            Self::SessionEnd => "clear",
            Self::SubagentStart | Self::SubagentStop | Self::Stop => "*",
            Self::SessionStart | Self::Notification | Self::UserPromptSubmit | Self::PreToolUse => {
                "*"
            }
            // PostToolUse goes through every Write/Edit; restricting the
            // matcher to `Write|Edit` keeps Bash/TodoWrite/NotebookEdit from
            // triggering the path-only route on churn that cannot carry a
            // plan/spec file path anyway.
            Self::PostToolUse => "Write|Edit",
        }
    }

    fn invocation(self, platform: ReporterPlatform, reporter: &Path) -> ReporterInvocation {
        match self {
            Self::SubagentStart | Self::SubagentStop | Self::Stop => {
                event_reporter_invocation_for_platform(
                    platform,
                    &reporter.with_file_name(JOBS),
                    MARKER,
                    self.event_name(),
                )
            }
            Self::SessionEnd => event_reporter_invocation_for_platform(
                platform,
                &reporter.with_file_name(clear_asset(platform)),
                MARKER,
                self.event_name(),
            ),
            Self::PostToolUse => plan_path_invocation_for_platform(platform, reporter),
            _ => event_reporter_invocation_for_platform(
                platform,
                reporter,
                MARKER,
                self.event_name(),
            ),
        }
    }

    fn async_spec(self) -> AsyncSpec {
        match self {
            Self::SessionStart | Self::Notification => AsyncSpec::Any,
            Self::PreToolUse => AsyncSpec::Any,
            Self::SubagentStart
            | Self::SubagentStop
            | Self::Stop
            | Self::SessionEnd
            | Self::PostToolUse
            | Self::UserPromptSubmit => AsyncSpec::SyncMandatory,
        }
    }
}

// Older complete bundles are exact prefixes. The remaining events
// must have no owned entries for an older bundle to be inherited.
const ALL_EVENTS: [EventProfile; 9] = [
    EventProfile::SessionStart,
    EventProfile::Notification,
    EventProfile::UserPromptSubmit,
    EventProfile::PostToolUse,
    EventProfile::SessionEnd,
    EventProfile::SubagentStart,
    EventProfile::SubagentStop,
    EventProfile::Stop,
    EventProfile::PreToolUse,
];

fn bundle(assets: &[&str]) -> (&'static [EventProfile], &'static [EventProfile]) {
    let count = if assets.contains(&JOBS) {
        8
    } else if assets.contains(&clear_asset(ReporterPlatform::current())) {
        5
    } else {
        4
    };
    ALL_EVENTS.split_at(count)
}

/// The path-only PostToolUse reporter skips attention and identity reports.
fn plan_path_invocation_for_platform(
    platform: ReporterPlatform,
    reporter: &Path,
) -> ReporterInvocation {
    let mut invocation = event_reporter_invocation_for_platform(
        platform,
        reporter,
        MARKER,
        EventProfile::PostToolUse.event_name(),
    );
    let flag = match platform {
        ReporterPlatform::Posix => "--report-plan-path",
        ReporterPlatform::WindowsPowerShell => "-ReportPlanPath",
    };
    invocation.args.push(flag.into());
    invocation
}

fn status_line_command_for_platform(platform: ReporterPlatform, reporter: &Path) -> String {
    let invocation =
        event_reporter_invocation_for_platform(platform, reporter, MARKER, "StatusLine");
    let flag = match platform {
        ReporterPlatform::Posix => "--report-rate-limits",
        ReporterPlatform::WindowsPowerShell => "-ReportRateLimits",
    };
    format!("{} {flag}", invocation.shell_command)
}

fn is_owned_status_line(value: &Value) -> bool {
    value
        .get("command")
        .and_then(Value::as_str)
        .is_some_and(|cmd| cmd.contains("orkworks:harness-integration:"))
}

fn status_line_matches(value: &Value, expected_command: &str) -> bool {
    value.get("type").and_then(Value::as_str) == Some("command")
        && value.get("command").and_then(Value::as_str) == Some(expected_command)
}

fn file_has_external_status_line(path: &Path) -> bool {
    match std::fs::read(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(map)) => map
                .get("statusLine")
                .is_some_and(|value| !is_owned_status_line(value)),
            _ => true,
        },
    }
}

fn workspace_allows_status_line(workspace_root: &Path) -> bool {
    // On Windows the native home ignores HOME. Only an isolated test child
    // can supply a user settings directory; other tests have project scope only.
    #[cfg(test)]
    let home = crate::test_support::isolated_git_fixture::installation_home();
    #[cfg(not(test))]
    let home = dirs::home_dir();
    !has_external_status_line(workspace_root, home.as_deref())
}

fn has_external_status_line(workspace_root: &Path, user_home: Option<&Path>) -> bool {
    if file_has_external_status_line(&workspace_root.join(".claude/settings.json")) {
        return true;
    }
    user_home.is_some_and(|home| file_has_external_status_line(&home.join(".claude/settings.json")))
}

const TOOL_LABEL: &str = "Claude";

fn extract_marker(hook: &Value) -> Option<&str> {
    hook.get("args").and_then(Value::as_array).and_then(|args| {
        args.iter()
            .filter_map(Value::as_str)
            .find(|value| value.starts_with("orkworks:harness-integration:"))
    })
}

fn marker_state(
    group: &Value,
    expected: Option<&ReporterInvocation>,
    expected_matcher: Option<&str>,
    async_spec: AsyncSpec,
) -> FragmentState {
    hooks_map::classify_hook_group(group, MARKER, extract_marker, |hook| {
        expected.is_some_and(|invocation| {
            let async_ok = match async_spec {
                AsyncSpec::Any => true,
                // PostToolUse is intentionally synchronous: `merge`
                // never writes the `async` field for it, and a hook
                // edited to set `async: true` would just delay the
                // path report — Drifted so install can converge it back.
                AsyncSpec::SyncMandatory => hook
                    .get("async")
                    .is_none_or(|value| value.as_bool() == Some(false)),
            };
            // A hand-edited matcher must not silently claim Installed.
            // This matters most for PostToolUse: widening its matcher to
            // `*` or `Read|Write|Edit` would make Read events feed
            // `tool_input.file_path` to /plan-path, falsely associating
            // the session with documents the agent merely read (ADR 0038).
            let matcher_ok = expected_matcher.map_or(true, |matcher| {
                group.get("matcher").and_then(Value::as_str) == Some(matcher)
            });
            hook.get("type").and_then(Value::as_str) == Some("command")
                && hook.get("command").and_then(Value::as_str) == Some(invocation.program.as_str())
                && hook
                    .get("args")
                    .and_then(Value::as_array)
                    .is_some_and(|args| {
                        args == &invocation
                            .args
                            .iter()
                            .cloned()
                            .map(Value::String)
                            .collect::<Vec<_>>()
                    })
                && async_ok
                && matcher_ok
        })
    })
}

fn event_state(
    document: &Map<String, Value>,
    profile: EventProfile,
    expected: Option<&ReporterInvocation>,
    async_spec: AsyncSpec,
) -> Result<FragmentState, IntegrationError> {
    // Verify the matcher too when probing (expected is Some). On remove the
    // caller passes None and uses AsyncSpec::Any to flag any drift marker
    // for cleanup without requiring byte-exact match.
    let expected_matcher = expected.is_some().then_some(profile.matcher());
    let entries = hooks_map::event_entries(document, profile.event_name(), TOOL_LABEL)?;
    Ok(hooks_map::reduce_event_entries(entries, |group| {
        marker_state(group, expected, expected_matcher, async_spec)
    }))
}

fn probe(
    document: &Map<String, Value>,
    reporter: &Path,
) -> Result<FragmentState, IntegrationError> {
    probe_with_status_line(document, reporter, true)
}

pub(super) fn probe_for_workspace(
    document: &Map<String, Value>,
    reporter: &Path,
    workspace_root: &Path,
    contract: &ToolHookContract,
) -> Result<FragmentState, IntegrationError> {
    let allow_status_line = workspace_allows_status_line(workspace_root);
    probe_bundle(
        document,
        reporter,
        allow_status_line,
        contract.additional_reporter_assets,
    )
}

fn probe_with_status_line(
    document: &Map<String, Value>,
    reporter: &Path,
    allow_status_line: bool,
) -> Result<FragmentState, IntegrationError> {
    probe_bundle(document, reporter, allow_status_line, CURRENT_ASSETS)
}

fn probe_bundle(
    document: &Map<String, Value>,
    reporter: &Path,
    allow_status_line: bool,
    assets: &[&str],
) -> Result<FragmentState, IntegrationError> {
    let platform = ReporterPlatform::current();
    let hooks_state = hooks_map::probe_event_bundle(
        document,
        TOOL_LABEL,
        bundle(assets).0,
        |profile| profile.event_name(),
        |profile, group| {
            let invocation = profile.invocation(platform, reporter);
            marker_state(
                group,
                Some(&invocation),
                Some(profile.matcher()),
                profile.async_spec(),
            )
        },
        bundle(assets).1,
        |_profile, group| marker_state(group, None, None, AsyncSpec::Any),
    )?;
    match hooks_state {
        FragmentState::Installed => match (allow_status_line, document.get("statusLine")) {
            (true, None) => return Ok(FragmentState::Drifted),
            (true, Some(status_line))
                if is_owned_status_line(status_line)
                    && !status_line_matches(
                        status_line,
                        &status_line_command_for_platform(platform, reporter),
                    ) =>
            {
                return Ok(FragmentState::Drifted);
            }
            (false, Some(status_line)) if is_owned_status_line(status_line) => {
                return Ok(FragmentState::Drifted);
            }
            _ => {}
        },
        FragmentState::Absent if document.get("statusLine").is_some_and(is_owned_status_line) => {
            return Ok(FragmentState::Drifted);
        }
        _ => {}
    }
    Ok(hooks_state)
}

pub(super) fn prompt_attention_probe(
    document: &Map<String, Value>,
    reporter: &Path,
) -> Result<FragmentState, IntegrationError> {
    let invocation = EventProfile::Notification.invocation(ReporterPlatform::current(), reporter);
    event_state(
        document,
        EventProfile::Notification,
        Some(&invocation),
        EventProfile::Notification.async_spec(),
    )
}

fn merge(document: &mut Map<String, Value>, reporter: &Path) -> Result<(), IntegrationError> {
    merge_with_status_line(document, reporter, true)
}

pub(super) fn merge_for_workspace(
    document: &mut Map<String, Value>,
    reporter: &Path,
    workspace_root: &Path,
    contract: &ToolHookContract,
) -> Result<(), IntegrationError> {
    let allow_status_line = workspace_allows_status_line(workspace_root);
    merge_bundle(
        document,
        reporter,
        allow_status_line,
        contract.additional_reporter_assets,
    )
}

fn merge_with_status_line(
    document: &mut Map<String, Value>,
    reporter: &Path,
    allow_status_line: bool,
) -> Result<(), IntegrationError> {
    merge_bundle(document, reporter, allow_status_line, CURRENT_ASSETS)
}

fn merge_bundle(
    document: &mut Map<String, Value>,
    reporter: &Path,
    allow_status_line: bool,
    assets: &[&str],
) -> Result<(), IntegrationError> {
    if remove(document)? == FragmentState::Ambiguous {
        return Err(IntegrationError::OwnershipAmbiguous);
    }
    let platform = ReporterPlatform::current();
    hooks_map::append_event_entries(
        document,
        TOOL_LABEL,
        bundle(assets).0.iter().copied().map(|profile| {
            let invocation = profile.invocation(platform, reporter);
            let hook = json!({
                "type": "command",
                "command": invocation.program,
                "args": invocation.args,
            });
            (
                profile.event_name(),
                json!({"matcher": profile.matcher(), "hooks": [hook]}),
            )
        }),
    )?;
    let should_write_status_line =
        allow_status_line && document.get("statusLine").is_none_or(is_owned_status_line);
    if should_write_status_line {
        document.insert(
            "statusLine".into(),
            json!({
                "type": "command",
                "command": status_line_command_for_platform(platform, reporter),
            }),
        );
    }
    Ok(())
}

fn remove(document: &mut Map<String, Value>) -> Result<FragmentState, IntegrationError> {
    let removed_status_line = document.get("statusLine").is_some_and(is_owned_status_line);
    if removed_status_line {
        document.remove("statusLine");
    }
    let hooks_state = hooks_map::remove_event_bundle(
        document,
        TOOL_LABEL,
        &ALL_EVENTS,
        |profile| profile.event_name(),
        |_profile, group| marker_state(group, None, None, AsyncSpec::Any),
    )?;
    if removed_status_line && hooks_state == FragmentState::Absent {
        return Ok(FragmentState::Drifted);
    }
    Ok(hooks_state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::definition::IntegrationBinding;
    use crate::harness::integration::{
        IntegrationContext, IntegrationRegistration, ReporterAssetResolver,
    };
    use crate::harness::integrations::handler;

    #[cfg(target_os = "macos")]
    #[test]
    fn claude_job_hooks_are_selective_synchronous_and_reversible() {
        let reporter = Path::new("/tmp/report-harness-event.sh");
        let mut doc = Map::new();
        let foreign = json!({"matcher":"*","hooks":[{"type":"command","command":"other"}]});
        doc.insert("hooks".into(), json!({"Stop":[foreign.clone()]}));
        merge(&mut doc, reporter).unwrap();
        merge(&mut doc, reporter).unwrap();
        for name in ["SubagentStart", "SubagentStop", "Stop"] {
            let entries = doc["hooks"][name].as_array().unwrap();
            assert_eq!(entries.len(), if name == "Stop" { 2 } else { 1 });
            let owned = &entries.last().unwrap()["hooks"][0];
            assert_eq!(owned["command"], "/tmp/report-claude-jobs.py");
            assert_eq!(owned["args"], json!(["--marker", MARKER, "--event", name]));
            assert!(owned.get("async").is_none());
        }
        doc["hooks"]["SubagentStart"][0]["hooks"][0]["async"] = json!(true);
        assert_eq!(probe(&doc, reporter).unwrap(), FragmentState::Drifted);
        remove(&mut doc).unwrap();
        assert_eq!(doc["hooks"]["Stop"], json!([foreign]));
        assert_eq!(probe(&doc, reporter).unwrap(), FragmentState::Absent);
    }

    #[test]
    fn claude_clear_end_reconcile_is_selective_synchronous_and_reversible() {
        let reporter = Path::new("/tmp/report-harness-event.sh");
        let mut doc = Map::new();
        let foreign = json!({"matcher":"resume","hooks":[{"type":"command","command":"other"}]});
        doc.insert("hooks".into(), json!({"SessionEnd":[foreign.clone()]}));
        merge(&mut doc, reporter).unwrap();
        merge(&mut doc, reporter).unwrap();
        let groups = doc["hooks"]["SessionEnd"].as_array().unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0], foreign);
        assert_eq!(groups[1]["matcher"], "clear");
        let hook = &groups[1]["hooks"][0];
        assert!(hook.get("async").is_none());
        assert!(hook.to_string().contains("report-claude-clear-end"));
        assert!(hook["args"]
            .as_array()
            .unwrap()
            .iter()
            .any(|arg| arg == "SessionEnd"));
        assert_eq!(probe(&doc, reporter).unwrap(), FragmentState::Installed);
        doc["hooks"]["SessionEnd"][1]["hooks"][0]["async"] = json!(true);
        assert_eq!(probe(&doc, reporter).unwrap(), FragmentState::Drifted);
        doc["hooks"]["SessionEnd"][1]["hooks"][0]["async"] = json!(false);
        doc["hooks"]["SessionEnd"][1]["matcher"] = json!("*");
        assert_eq!(probe(&doc, reporter).unwrap(), FragmentState::Drifted);
        remove(&mut doc).unwrap();
        assert_eq!(doc["hooks"]["SessionEnd"], json!([foreign]));
    }

    #[test]
    fn merge_installs_a_working_pre_tool_hook() {
        let reporter = Path::new(if cfg!(windows) {
            r"C:\report-harness-event.ps1"
        } else {
            "/tmp/report-harness-event.sh"
        });
        let mut document = Map::new();

        merge(&mut document, reporter).unwrap();

        let hooks = document["hooks"].as_object().unwrap();
        let session_start = hooks["SessionStart"].as_array().unwrap();
        assert_eq!(session_start.len(), 1);
        let expected = EventProfile::SessionStart.invocation(ReporterPlatform::current(), reporter);
        assert_eq!(session_start[0]["hooks"][0]["args"], json!(expected.args));
        assert_eq!(hooks["Notification"].as_array().unwrap().len(), 1);
        let expected = EventProfile::Notification.invocation(ReporterPlatform::current(), reporter);
        assert_eq!(
            hooks["Notification"][0]["hooks"][0]["args"],
            json!(expected.args)
        );
        let submitted = hooks["UserPromptSubmit"].as_array().unwrap();
        assert_eq!(submitted.len(), 1);
        assert!(submitted[0]["hooks"][0].get("async").is_none());
        let expected =
            EventProfile::UserPromptSubmit.invocation(ReporterPlatform::current(), reporter);
        assert_eq!(submitted[0]["hooks"][0]["args"], json!(expected.args));
    }

    #[test]
    fn merge_installs_submission_without_pre_tool_attention() {
        let reporter = Path::new("/fixture/reporter");
        let mut document = Map::new();
        merge(&mut document, reporter).unwrap();
        assert_eq!(
            document["hooks"]["UserPromptSubmit"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(document["hooks"].get("PreToolUse").is_none());
        if cfg!(target_os = "macos") {
            // Stop can compare task presence but must never invoke the
            // shared attention reporter or send a terminal status.
            let stop = &document["hooks"]["Stop"][0]["hooks"][0];
            assert_eq!(stop["command"], "/fixture/report-claude-jobs.py");
            assert_eq!(stop["args"], json!(["--marker", MARKER, "--event", "Stop"]));
        } else {
            assert!(document["hooks"].get("Stop").is_none());
        }
        assert_ne!(
            document["hooks"]["UserPromptSubmit"][0]["hooks"][0]["async"],
            json!(true)
        );
    }

    #[test]
    fn merge_removes_only_owned_legacy_pre_tool_use() {
        let reporter = Path::new("/fixture/reporter");
        let foreign =
            json!({"matcher":"Bash", "hooks":[{"type":"command", "command":"foreign-command"}]});
        let mut document = json!({"hooks":{"PreToolUse":[
            {"matcher":"*", "hooks":[{"type":"command", "command":"old-reporter", "args":["--marker",MARKER,"--event","PreToolUse","--status","working"],"async":true}]},
            foreign.clone()
        ]}}).as_object().unwrap().clone();
        assert_eq!(probe(&document, reporter).unwrap(), FragmentState::Drifted);
        merge(&mut document, reporter).unwrap();
        assert_eq!(document["hooks"]["PreToolUse"], json!([foreign]));
        assert_eq!(
            probe(&document, reporter).unwrap(),
            FragmentState::Installed
        );
        remove(&mut document).unwrap();
        assert_eq!(document["hooks"]["PreToolUse"].as_array().unwrap().len(), 1);
        assert_eq!(probe(&document, reporter).unwrap(), FragmentState::Absent);
    }

    /// Merge must install a synchronous PostToolUse `Write|Edit` entry whose
    /// reporter passes `--report-plan-path` (ADR 0038). The matcher matters —
    /// PostToolUse is the only Claude event whose payload carries a written
    /// file path, and `Write|Edit` excludes noisy tool classes (TodoWrite,
    /// Bash, NotebookEdit, ...) from triggering the hook at all.
    #[test]
    fn merge_installs_a_post_tool_use_plan_path_hook() {
        let reporter = Path::new(if cfg!(windows) {
            r"C:\report-harness-event.ps1"
        } else {
            "/tmp/report-harness-event.sh"
        });
        let mut document = Map::new();

        merge(&mut document, reporter).unwrap();

        let post_tool = document["hooks"]["PostToolUse"].as_array().unwrap();
        assert_eq!(post_tool.len(), 1, "exactly one OrkWorks PostToolUse group");
        assert_eq!(
            post_tool[0]["matcher"], "Write|Edit",
            "matcher must restrict to Write|Edit"
        );
        let hook = &post_tool[0]["hooks"][0];
        let args = hook["args"].as_array().unwrap();
        assert!(
            hook.get("async").and_then(Value::as_bool).is_none(),
            "PostToolUse plan-path hook must be synchronous (no async: true); got: {hook}"
        );
        let expected = EventProfile::PostToolUse.invocation(ReporterPlatform::current(), reporter);
        assert_eq!(hook["command"], json!(expected.program));
        assert_eq!(
            args.iter()
                .map(Value::as_str)
                .collect::<Vec<Option<&str>>>(),
            expected
                .args
                .iter()
                .map(String::as_str)
                .map(Some)
                .collect::<Vec<_>>(),
            "PostToolUse hook must invoke the shared reporter in plan-path mode"
        );
    }

    /// probe() reports Installed only when all platform-specific owned events match the exact installed shape.
    /// A missing event is Drifted — install must converge it.
    #[test]
    fn probe_marks_a_missing_post_tool_use_hook_as_drifted() {
        let reporter = Path::new("/tmp/report-harness-event.sh");
        let mut document = Map::new();
        merge(&mut document, reporter).unwrap();
        let removed = document["hooks"]["PostToolUse"].as_array_mut().unwrap();
        removed.clear();

        assert_eq!(probe(&document, reporter).unwrap(), FragmentState::Drifted);
    }

    #[test]
    fn prompt_readiness_ignores_drift_in_unrelated_claude_events() {
        let reporter = Path::new("/tmp/report-harness-event.sh");
        let mut document = Map::new();
        merge(&mut document, reporter).unwrap();
        document["hooks"]["PostToolUse"] = json!([]);

        assert_eq!(probe(&document, reporter).unwrap(), FragmentState::Drifted);
        assert_eq!(
            prompt_attention_probe(&document, reporter).unwrap(),
            FragmentState::Installed
        );

        document["hooks"]["Notification"] = json!([]);
        assert_eq!(
            prompt_attention_probe(&document, reporter).unwrap(),
            FragmentState::Absent
        );
    }

    /// The conformance matrix checks probe/remove symmetry for every JSON
    /// handler. This specializes the same cycle for Claude's owned events:
    /// install, probe Installed, uninstall (remove + commit), probe Absent,
    /// re-install Installed — exercising the third event through the same
    /// round-trip that the cross-handler conformance test would otherwise
    /// not be sensitive to.
    #[tokio::test]
    async fn post_tool_use_round_trips_through_probe_and_remove() {
        let Some(home) = crate::test_support::isolated_git_fixture::home(
            "harness::integrations::claude::tests::post_tool_use_round_trips_through_probe_and_remove",
            "orkworks-reporter-git-",
            "claude.rs",
        ).await else { return; };
        crate::test_support::isolated_git_fixture::bind_installation_home(&home);
        let workspace = home.join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        git2::Repository::init(workspace.as_path()).unwrap();
        std::fs::write(
            workspace.as_path().join(".gitignore"),
            ".claude/settings.local.json\n",
        )
        .unwrap();
        let target = workspace.as_path().join(".claude/settings.local.json");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "{}").unwrap();

        let assets = home.join("assets");
        std::fs::create_dir(&assets).unwrap();
        std::fs::write(
            assets.as_path().join(ReporterPlatform::Posix.asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        std::fs::write(
            assets
                .as_path()
                .join(super::ReporterPlatform::WindowsPowerShell.asset_name()),
            "# noop\n",
        )
        .unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.as_path().to_path_buf(),
            stable_dir: home.as_path().join(".orkworks").join("hook-scripts"),
        };
        let ctx = IntegrationContext {
            workspace: workspace.as_path(),
            workspace_metadata: None,
            orkworks_root: home.as_path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter,
        };

        let installed = handler(&IntegrationBinding::Claude).install(&ctx).unwrap();
        assert_eq!(
            installed.registration,
            IntegrationRegistration::Installed,
            "first install"
        );
        let persisted: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&target).unwrap()).unwrap();
        assert_eq!(
            persisted["hooks"]["PostToolUse"][0]["matcher"], "Write|Edit",
            "PostToolUse entry must land on disk"
        );

        // Older installations lack the optional comparison hook and its asset.
        let claude = handler(&IntegrationBinding::Claude);
        let mut legacy = persisted.clone();
        if cfg!(target_os = "macos") {
            for event in ["SubagentStart", "SubagentStop", "Stop"] {
                let group = legacy["hooks"]
                    .as_object_mut()
                    .unwrap()
                    .remove(event)
                    .unwrap();
                assert!(group[0]["hooks"][0]["command"]
                    .as_str()
                    .unwrap()
                    .ends_with(JOBS));
            }
            let jobs = reporter.stable_path(JOBS).unwrap();
            std::fs::remove_file(&jobs).unwrap();
            std::fs::write(&target, serde_json::to_vec(&legacy).unwrap()).unwrap();
            assert!(claude.prompt_attention_ready(&ctx));
            assert_eq!(
                claude.status(&ctx).unwrap().registration,
                IntegrationRegistration::Drifted
            );
            assert_eq!(
                claude.install(&ctx).unwrap().registration,
                IntegrationRegistration::Installed
            );
            assert!(jobs.is_file());
        }
        legacy["hooks"]
            .as_object_mut()
            .unwrap()
            .remove("SessionEnd");
        std::fs::write(&target, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let clear = reporter
            .stable_path(clear_asset(ReporterPlatform::current()))
            .unwrap();
        std::fs::remove_file(&clear).unwrap();
        assert!(claude.prompt_attention_ready(&ctx));
        assert_eq!(
            claude.status(&ctx).unwrap().registration,
            IntegrationRegistration::Drifted
        );
        assert_eq!(
            claude.install(&ctx).unwrap().registration,
            IntegrationRegistration::Installed
        );
        assert!(clear.is_file());

        // A custom user command must make the owned local override drift.
        assert!(is_owned_status_line(&persisted["statusLine"]));
        assert_eq!(
            claude.status(&ctx).unwrap().registration,
            IntegrationRegistration::Installed
        );
        let user_settings = home.join(".claude/settings.json");
        std::fs::create_dir_all(user_settings.parent().unwrap()).unwrap();
        let custom = r#"{"statusLine":{"type":"command","command":"custom"}}"#;
        std::fs::write(&user_settings, custom).unwrap();
        assert_eq!(
            claude.status(&ctx).unwrap().registration,
            IntegrationRegistration::Drifted
        );

        let removed = handler(&IntegrationBinding::Claude)
            .uninstall(&ctx)
            .unwrap();
        assert_eq!(
            removed.registration,
            IntegrationRegistration::Absent,
            "uninstall"
        );
        let persisted: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&target).unwrap()).unwrap();
        assert!(
            persisted["hooks"]
                .get("PostToolUse")
                .map_or(true, |v| v.as_array().map_or(true, Vec::is_empty)),
            "PostToolUse must be gone (or absent) after uninstall; got: {persisted}"
        );

        let reinstalled = handler(&IntegrationBinding::Claude).install(&ctx).unwrap();
        assert_eq!(
            reinstalled.registration,
            IntegrationRegistration::Installed,
            "re-install"
        );
        let local: Value = serde_json::from_slice(&std::fs::read(&target).unwrap()).unwrap();
        assert!(local.get("statusLine").is_none());
        assert_eq!(std::fs::read_to_string(user_settings).unwrap(), custom);
    }

    #[test]
    fn submission_hook_uses_powershell_event_parameter() {
        let invocation = EventProfile::UserPromptSubmit.invocation(
            ReporterPlatform::WindowsPowerShell,
            Path::new("C:\\report-harness-event.ps1"),
        );
        assert!(invocation
            .args
            .windows(2)
            .any(|args| args == ["-Event", "UserPromptSubmit"]));
        assert!(!invocation.args.iter().any(|arg| arg == "-Status"));
    }

    #[test]
    fn plan_path_hook_uses_powershell_switch_syntax_on_windows() {
        let invocation = EventProfile::PostToolUse.invocation(
            ReporterPlatform::WindowsPowerShell,
            Path::new("C:\\report-harness-event.ps1"),
        );
        assert!(invocation.args.iter().any(|arg| arg == "-ReportPlanPath"));
    }

    #[test]
    fn probe_marks_an_async_submission_hook_as_drifted() {
        let reporter = Path::new("/tmp/report-harness-event.sh");
        let mut document = Map::new();
        merge(&mut document, reporter).unwrap();
        document["hooks"]["UserPromptSubmit"][0]["hooks"][0]["async"] = json!(true);

        assert_eq!(probe(&document, reporter).unwrap(), FragmentState::Drifted);
    }

    #[test]
    fn probe_marks_an_async_post_tool_use_hook_as_drifted() {
        // PostToolUse is intentionally synchronous — a hook edited to set
        // `async: true` would delay the path report; install must converge
        // it back, so probe reads it Drifted rather than Installed.
        let reporter = Path::new("/tmp/report-harness-event.sh");
        let mut document = Map::new();
        merge(&mut document, reporter).unwrap();
        document["hooks"]["PostToolUse"][0]["hooks"][0]["async"] = json!(true);

        assert_eq!(probe(&document, reporter).unwrap(), FragmentState::Drifted);
    }

    #[test]
    fn probe_marks_a_narrowed_or_widened_post_tool_use_matcher_as_drifted() {
        // A matcher drift is silent corruption of the install: a wider
        // matcher (e.g. `Read|Write|Edit`) would feed Read payloads'
        // `tool_input.file_path` to /plan-path, falsely associating the
        // session with documents the agent merely read (ADR 0038). Probe
        // must not report Installed for a narrowed matcher either; install
        // should converge either direction back to `Write|Edit`.
        let reporter = Path::new("/tmp/report-harness-event.sh");
        let mut widened = Map::new();
        merge(&mut widened, reporter).unwrap();
        widened["hooks"]["PostToolUse"][0]["matcher"] = json!("Read|Write|Edit");
        assert_eq!(
            probe(&widened, reporter).unwrap(),
            FragmentState::Drifted,
            "a widened matcher must read Drifted so install converges it"
        );

        let mut narrowed = Map::new();
        merge(&mut narrowed, reporter).unwrap();
        narrowed["hooks"]["PostToolUse"][0]["matcher"] = json!("Write");
        assert_eq!(
            probe(&narrowed, reporter).unwrap(),
            FragmentState::Drifted,
            "a narrowed matcher must read Drifted so install converges it"
        );
    }

    #[test]
    fn merge_installs_and_removes_owned_status_line_while_preserving_custom_status_line() {
        let reporter = Path::new("/tmp/report-harness-event.sh");
        let mut owned = Map::new();
        merge(&mut owned, reporter).unwrap();
        let installed_cmd = owned["statusLine"]["command"].as_str().unwrap();
        assert!(installed_cmd.contains(MARKER));
        assert!(installed_cmd.contains("StatusLine"));
        assert_eq!(probe(&owned, reporter).unwrap(), FragmentState::Installed);

        owned["statusLine"]["command"] = json!(format!("echo {MARKER} drifted"));
        assert_eq!(probe(&owned, reporter).unwrap(), FragmentState::Drifted);

        remove(&mut owned).unwrap();
        assert!(!owned.contains_key("statusLine"));

        // Orphaned owned statusLine without hooks is detected as Drifted and removed cleanly.
        let mut orphaned = Map::new();
        orphaned.insert(
            "statusLine".into(),
            json!({ "type": "command", "command": format!("echo {MARKER}") }),
        );
        assert_eq!(probe(&orphaned, reporter).unwrap(), FragmentState::Drifted);
        assert_eq!(remove(&mut orphaned).unwrap(), FragmentState::Drifted);
        assert!(!orphaned.contains_key("statusLine"));

        // Hooks without statusLine report Drifted so existing installs converge on reconcile.
        let mut missing_status_line = Map::new();
        merge(&mut missing_status_line, reporter).unwrap();
        missing_status_line.remove("statusLine");
        assert_eq!(
            probe(&missing_status_line, reporter).unwrap(),
            FragmentState::Drifted
        );

        let mut custom = Map::new();
        custom.insert(
            "statusLine".into(),
            json!({ "type": "command", "command": "/usr/local/bin/my-statusline" }),
        );
        merge(&mut custom, reporter).unwrap();
        assert_eq!(
            custom["statusLine"]["command"].as_str(),
            Some("/usr/local/bin/my-statusline")
        );
        assert_eq!(probe(&custom, reporter).unwrap(), FragmentState::Installed);
        remove(&mut custom).unwrap();
        assert_eq!(
            custom["statusLine"]["command"].as_str(),
            Some("/usr/local/bin/my-statusline")
        );
    }

    #[test]
    fn preserves_custom_status_line_from_project_or_user_settings_scope() {
        let workspace = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        assert!(!has_external_status_line(
            workspace.path(),
            Some(home.path())
        ));

        // Project-level .claude/settings.json statusLine suppresses local install.
        let project_claude = workspace.path().join(".claude");
        std::fs::create_dir_all(&project_claude).unwrap();
        std::fs::write(
            project_claude.join("settings.json"),
            r#"{"statusLine":{"type":"command","command":"/usr/local/bin/project-sl"}}"#,
        )
        .unwrap();
        assert!(has_external_status_line(
            workspace.path(),
            Some(home.path())
        ));

        // User-level ~/.claude/settings.json statusLine also suppresses local install.
        std::fs::remove_file(project_claude.join("settings.json")).unwrap();
        let home_claude = home.path().join(".claude");
        std::fs::create_dir_all(&home_claude).unwrap();
        std::fs::write(
            home_claude.join("settings.json"),
            r#"{"statusLine":{"type":"command","command":"/usr/local/bin/user-sl"}}"#,
        )
        .unwrap();
        assert!(has_external_status_line(
            workspace.path(),
            Some(home.path())
        ));

        // When external statusLine is present, merge omits local statusLine and probe accepts it.
        let reporter = Path::new("/tmp/report-harness-event.sh");
        let mut doc = Map::new();
        merge_with_status_line(&mut doc, reporter, false).unwrap();
        assert!(!doc.contains_key("statusLine"));
        assert_eq!(
            probe_with_status_line(&doc, reporter, false).unwrap(),
            FragmentState::Installed
        );

        // If an owned local statusLine was installed earlier, probe marks it Drifted and
        // reconcile removes it so it stops shadowing the external statusLine.
        let mut shadowing = Map::new();
        merge_with_status_line(&mut shadowing, reporter, true).unwrap();
        assert!(shadowing.contains_key("statusLine"));
        assert_eq!(
            probe_with_status_line(&shadowing, reporter, false).unwrap(),
            FragmentState::Drifted
        );
        merge_with_status_line(&mut shadowing, reporter, false).unwrap();
        assert!(!shadowing.contains_key("statusLine"));
        assert_eq!(
            probe_with_status_line(&shadowing, reporter, false).unwrap(),
            FragmentState::Installed
        );
    }
}
