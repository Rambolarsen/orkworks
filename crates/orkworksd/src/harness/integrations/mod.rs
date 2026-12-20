//! Closed, evidence-gated handlers for built-in workspace integrations.
//!
//! A handler may only own the structurally selected fragment which carries its
//! exact marker.  It never searches recursively and never deletes broad hook
//! arrays.

mod aider;
mod antigravity;
mod claude;
mod codex;
mod copilot;
mod gemini;
mod hooks_map;
mod opencode;

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::harness::definition::IntegrationBinding;
use crate::harness::integration::{
    ConfigFileTransaction, IntegrationActivation, IntegrationConfirmation, IntegrationContext,
    IntegrationCoverage, IntegrationDiagnostic, IntegrationError, IntegrationHandler,
    IntegrationOwnership, IntegrationRegistration, IntegrationStatus, ValidatedWorkspaceTarget,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReporterPlatform {
    Posix,
    WindowsPowerShell,
}

impl ReporterPlatform {
    pub(crate) const fn current() -> Self {
        if cfg!(windows) {
            Self::WindowsPowerShell
        } else {
            Self::Posix
        }
    }

    pub(crate) fn asset_name(self) -> &'static str {
        match self {
            Self::Posix => "report-harness-event.sh",
            Self::WindowsPowerShell => "report-harness-event.ps1",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReporterInvocation {
    pub program: String,
    pub args: Vec<String>,
    pub shell_command: String,
}

pub(crate) fn previous_claude_worktree_handler() -> &'static dyn IntegrationHandler {
    &claude::PRE_CLEAR_HANDLER
}

pub(crate) fn handler(binding: &IntegrationBinding) -> &'static dyn IntegrationHandler {
    match binding {
        IntegrationBinding::Claude => &claude::HANDLER,
        IntegrationBinding::Codex => &codex::HANDLER,
        IntegrationBinding::OpenCode => &opencode::HANDLER,
        IntegrationBinding::Gemini => &gemini::HANDLER,
        IntegrationBinding::Copilot => &copilot::HANDLER,
        IntegrationBinding::Aider => &aider::HANDLER,
        IntegrationBinding::Antigravity => &antigravity::HANDLER,
    }
}

pub(crate) fn current_codex_hook_fingerprint(reporter: &Path) -> Result<String, IntegrationError> {
    codex::current_hook_fingerprint(reporter)
}

/// Render a synthetic fixture's reporter bundle without consulting native home
/// or mutating HOME. Only unit tests can supply this root.
#[cfg(test)]
pub(crate) fn fixture_codex_hook_fingerprint(
    home: &Path,
    reporter: &Path,
) -> Result<String, IntegrationError> {
    let suffix = reporter.strip_prefix(home).map_err(|_| {
        IntegrationError::InvalidConfig("fixture reporter is outside its synthetic home".into())
    })?;
    let platform = ReporterPlatform::current();
    let base = match platform {
        ReporterPlatform::Posix => {
            portable_reporter_invocation_from_path(&Path::new("$HOME").join(suffix), codex::MARKER)
        }
        ReporterPlatform::WindowsPowerShell => reporter_invocation(reporter, codex::MARKER),
    };
    Ok(codex::command_bundle(&base, platform).0)
}

#[derive(Clone)]
pub(crate) struct ToolHookContract {
    pub harness_id: &'static str,
    /// Additional source-owned files needed by this reporter integration.
    pub additional_reporter_assets: &'static [&'static str],
    pub tool_name: &'static str,
    pub relative_path: &'static str,
    /// Kept in the code-owned contract for review/auditing. Each structural
    /// probe uses the same literal because hook schemas carry it differently.
    #[allow(dead_code)]
    pub ownership_marker: &'static str,
    pub coverage: IntegrationCoverage,
    /// True when the integration owns an event that reports deterministic
    /// attention in addition to any native session identity.
    pub reports_attention: bool,
    pub activation: IntegrationActivation,
    /// True when this integration installs at least one owned hook that
    /// reports a written plan/spec path to `/sessions/:id/plan-path`
    /// (ADR 0038). The framework uses only as a declarative opt-in: a handler
    /// that installs such a hook sets this so `base_status` can surface the
    /// capability to the integration UI's coverage summary, and the harness
    /// integration contract table stays self-describing. Adding a new
    /// plan-path reporter is "install a hook entry whose reporter invocation
    /// passes `--report-plan-path` and set this flag" — no shell-side
    /// special casing for the new harness.
    pub reports_plan_path: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FragmentState {
    Absent,
    Installed,
    Drifted,
    Ambiguous,
}

pub(crate) struct JsonHookHandler {
    contract: ToolHookContract,
    probe: fn(&Map<String, Value>, &Path) -> Result<FragmentState, IntegrationError>,
    merge: fn(&mut Map<String, Value>, &Path) -> Result<(), IntegrationError>,
    remove: fn(&mut Map<String, Value>) -> Result<FragmentState, IntegrationError>,
    reconcile: fn(
        &crate::harness::integration::ReporterAssetResolver,
    ) -> Result<PathBuf, IntegrationError>,
}

impl JsonHookHandler {
    pub(crate) const fn new(
        contract: ToolHookContract,
        probe: fn(&Map<String, Value>, &Path) -> Result<FragmentState, IntegrationError>,
        merge: fn(&mut Map<String, Value>, &Path) -> Result<(), IntegrationError>,
        remove: fn(&mut Map<String, Value>) -> Result<FragmentState, IntegrationError>,
        reconcile: fn(
            &crate::harness::integration::ReporterAssetResolver,
        ) -> Result<PathBuf, IntegrationError>,
    ) -> Self {
        Self {
            contract,
            probe,
            merge,
            remove,
            reconcile,
        }
    }

    fn target(
        &self,
        ctx: &IntegrationContext<'_>,
    ) -> Result<ValidatedWorkspaceTarget, IntegrationError> {
        ValidatedWorkspaceTarget::new(ctx.workspace, Path::new(self.contract.relative_path))
    }

    fn base_status(
        &self,
        ctx: &IntegrationContext<'_>,
        registration: IntegrationRegistration,
        ownership: IntegrationOwnership,
        activation: IntegrationActivation,
        diagnostics: Vec<IntegrationDiagnostic>,
    ) -> IntegrationStatus {
        // The contract declares whether this integration owns a deterministic
        // attention event. The reporter still owns the event-specific mapping;
        // this flag only describes the integration to the UI.
        let is_attention_signal = self.contract.reports_attention;
        let coverage_summary = if is_attention_signal {
            "Limited harness notifications"
        } else {
            "Native session ID capture"
        };
        // Surface plan/spec reporting (ADR 0038) so the integration UI can
        // tell which harnesses own its plan association. `/` is stripped by
        // `sanitized_label`, so the summary deliberately uses "plan & spec"
        // rather than "plan/spec" — whatever text we put here surfaces
        // verbatim through `IntegrationConfirmation::coverage_summary`.
        let coverage_summary: String = if self.contract.reports_plan_path {
            format!("{coverage_summary} plus plan & spec reporting")
        } else {
            coverage_summary.into()
        };
        IntegrationStatus {
            harness_id: self.contract.harness_id.into(),
            enabled: ctx.enabled,
            tool_detected: ctx.detected_tool.is_some(),
            registration,
            ownership,
            activation,
            coverage: self.contract.coverage.clone(),
            diagnostics,
            confirmation: IntegrationConfirmation::new(
                self.contract.tool_name,
                ctx.workspace,
                &coverage_summary,
                &[Path::new(self.contract.relative_path)],
                is_attention_signal,
            )
            .ok(),
        }
    }

    fn reporter_assets_current(
        &self,
        ctx: &IntegrationContext<'_>,
    ) -> Result<bool, IntegrationError> {
        for asset in std::iter::once(ReporterPlatform::current().asset_name())
            .chain(self.contract.additional_reporter_assets.iter().copied())
        {
            if !ctx.reporter_assets.is_current(asset)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn error_status(
        &self,
        ctx: &IntegrationContext<'_>,
        error: &IntegrationError,
    ) -> IntegrationStatus {
        let mut status = self.base_status(
            ctx,
            IntegrationRegistration::Error,
            IntegrationOwnership::None,
            IntegrationActivation::Unknown,
            vec![IntegrationDiagnostic {
                code: error.code().into(),
                message: error.to_string(),
                action: None,
            }],
        );
        status.confirmation = None;
        status
    }

    fn probe_document(
        &self,
        ctx: &IntegrationContext<'_>,
        document: &Map<String, Value>,
        reporter: &Path,
    ) -> Result<FragmentState, IntegrationError> {
        if self.contract.harness_id == "claude-code" {
            claude::probe_for_workspace(document, reporter, ctx.workspace, &self.contract)
        } else {
            (self.probe)(document, reporter)
        }
    }

    fn merge_document(
        &self,
        ctx: &IntegrationContext<'_>,
        document: &mut Map<String, Value>,
        reporter: &Path,
    ) -> Result<(), IntegrationError> {
        if self.contract.harness_id == "claude-code" {
            claude::merge_for_workspace(document, reporter, ctx.workspace, &self.contract)
        } else {
            (self.merge)(document, reporter)
        }
    }

    fn status_from_document(
        &self,
        ctx: &IntegrationContext<'_>,
        document: &Map<String, Value>,
        reporter: &Path,
    ) -> Result<IntegrationStatus, IntegrationError> {
        let (registration, ownership, diagnostics) = match self
            .probe_document(ctx, document, reporter)?
        {
            FragmentState::Absent => (
                IntegrationRegistration::Absent,
                IntegrationOwnership::None,
                vec![],
            ),
            FragmentState::Installed => (
                IntegrationRegistration::Installed,
                IntegrationOwnership::OrkWorks,
                vec![],
            ),
            FragmentState::Drifted => (
                IntegrationRegistration::Drifted,
                IntegrationOwnership::OrkWorks,
                vec![IntegrationDiagnostic {
                    code: "owned_fragment_drifted".into(),
                    message:
                        "An OrkWorks-owned integration fragment differs from the supported shape."
                            .into(),
                    action: Some("reconcile".into()),
                }],
            ),
            FragmentState::Ambiguous => (
                IntegrationRegistration::Drifted,
                IntegrationOwnership::Ambiguous,
                vec![IntegrationDiagnostic {
                    code: "ownership_ambiguous".into(),
                    message: "A different OrkWorks integration marker occupies this hook location."
                        .into(),
                    action: None,
                }],
            ),
        };
        let mut diagnostics = diagnostics;
        let activation = if !ctx.enabled {
            IntegrationActivation::Disabled
        } else if registration == IntegrationRegistration::Drifted
            || ownership == IntegrationOwnership::Ambiguous
        {
            IntegrationActivation::Unknown
        } else if ctx.detected_tool.is_none() {
            diagnostics.push(IntegrationDiagnostic {
                code: "tool_not_detected".into(),
                message: "The coding tool was not detected, so integration activation is unknown."
                    .into(),
                action: None,
            });
            IntegrationActivation::Unknown
        } else if ctx.detected_tool.is_some_and(|tool| !tool.compatible) {
            diagnostics.push(IntegrationDiagnostic {
                code: "unsupported_tool_version".into(),
                message: "The detected coding tool version is not eligible for this integration."
                    .into(),
                action: None,
            });
            IntegrationActivation::Unknown
        } else if registration == IntegrationRegistration::Installed {
            if self.contract.harness_id == "codex" {
                let observed = ctx
                    .workspace_metadata
                    .as_ref()
                    .and_then(|metadata| metadata.read_codex_hook_observation())
                    .map(|observation| observation.fingerprint);
                let current = crate::harness::integrations::codex::hook_fingerprint(reporter)?;
                if observed.as_deref() == Some(current.as_str()) {
                    IntegrationActivation::Active
                } else {
                    IntegrationActivation::NeedsTrust
                }
            } else {
                self.contract.activation.clone()
            }
        } else {
            IntegrationActivation::Disabled
        };
        let mut status = self.base_status(
            ctx,
            registration.clone(),
            ownership.clone(),
            activation,
            diagnostics,
        );
        if matches!(registration, IntegrationRegistration::Error)
            || matches!(ownership, IntegrationOwnership::Ambiguous)
        {
            status.confirmation = None;
        }
        Ok(status)
    }

    fn load(
        &self,
        ctx: &IntegrationContext<'_>,
    ) -> Result<(ConfigFileTransaction, Map<String, Value>, PathBuf), IntegrationError> {
        let target = self.target(ctx)?;
        // Codex and Antigravity can safely accept a git-tracked target —
        // their merge writes a $HOME-relative command
        // (portable_reporter_invocation) instead of an absolute
        // per-machine path, so a committed fragment is byte-identical
        // regardless of who installed it. POSIX only for now (ADR 0036);
        // on Windows they keep the standard, stricter check.
        let portable_safe = matches!(self.contract.harness_id, "codex" | "antigravity")
            && ReporterPlatform::current() == ReporterPlatform::Posix;
        if portable_safe {
            target.require_tracked_or_ignored_untracked()?;
        } else {
            target.require_local_or_ignored_untracked()?;
        }
        let transaction = ConfigFileTransaction::open(target)?;
        let document = if transaction.current_bytes().is_empty() {
            Map::new()
        } else {
            crate::harness::integration::parse_json_object(transaction.current_bytes())?
        };
        let reporter = ctx
            .reporter_assets
            .stable_path(ReporterPlatform::current().asset_name())?;
        Ok((transaction, document, reporter))
    }
}

impl IntegrationHandler for JsonHookHandler {
    fn prompt_attention_ready(&self, ctx: &IntegrationContext<'_>) -> bool {
        if !ctx.enabled || !matches!(self.contract.harness_id, "claude-code" | "copilot") {
            return false;
        }
        let Ok((_, document, reporter)) = self.load(ctx) else {
            return false;
        };
        let probe = if self.contract.harness_id == "claude-code" {
            claude::prompt_attention_probe(&document, &reporter)
        } else {
            copilot::prompt_attention_probe(&document, &reporter)
        };
        probe.is_ok_and(|state| state == FragmentState::Installed)
            // Only Notification's own reporter affects attention readiness.
            && ctx.reporter_assets.is_current(ReporterPlatform::current().asset_name()).unwrap_or(false)
    }

    fn status(&self, ctx: &IntegrationContext<'_>) -> Result<IntegrationStatus, IntegrationError> {
        let result = self.load(ctx).and_then(|(_, document, reporter)| {
            let mut status = self.status_from_document(ctx, &document, &reporter)?;
            if status.registration == IntegrationRegistration::Installed
                && !self.reporter_assets_current(ctx)?
            {
                status.registration = IntegrationRegistration::Drifted;
                status.activation = IntegrationActivation::Unknown;
                status.confirmation = None;
                status.diagnostics.push(IntegrationDiagnostic {
                    code: "reporter_asset_drifted".into(),
                    message: "The installed OrkWorks reporter differs from the supported version."
                        .into(),
                    action: Some("reconcile".into()),
                });
            }
            Ok(status)
        });
        Ok(match result {
            Ok(status) => status,
            Err(error) => self.error_status(ctx, &error),
        })
    }

    fn install(&self, ctx: &IntegrationContext<'_>) -> Result<IntegrationStatus, IntegrationError> {
        let (transaction, mut document, reporter) = self.load(ctx)?;
        match self.probe_document(ctx, &document, &reporter)? {
            FragmentState::Installed => {
                // The hook JSON can be tracked and remain byte-identical
                // while the local stable reporter is stale after an app
                // update. Refresh that code-owned asset even when the
                // configuration itself needs no repair.
                (self.reconcile)(ctx.reporter_assets)?;
                return self.status_from_document(ctx, &document, &reporter);
            }
            FragmentState::Ambiguous => return Err(IntegrationError::OwnershipAmbiguous),
            FragmentState::Absent | FragmentState::Drifted => {}
        }
        let reporter = (self.reconcile)(ctx.reporter_assets)?;
        self.merge_document(ctx, &mut document, &reporter)?;
        let replacement = serde_json::to_vec_pretty(&document)
            .map_err(|error| IntegrationError::InvalidConfig(error.to_string()))?;
        transaction.commit(&replacement)?;
        if self.contract.harness_id == "codex" {
            if let Some(metadata) = ctx.workspace_metadata.as_ref() {
                metadata
                    .clear_codex_hook_observation()
                    .map_err(IntegrationError::Io)?;
            }
        }
        self.status(ctx)
    }

    fn uninstall(
        &self,
        ctx: &IntegrationContext<'_>,
    ) -> Result<IntegrationStatus, IntegrationError> {
        let (transaction, mut document, reporter) = self.load(ctx)?;
        match (self.remove)(&mut document)? {
            FragmentState::Absent => {
                if self.contract.harness_id == "codex" {
                    if let Some(metadata) = ctx.workspace_metadata.as_ref() {
                        metadata
                            .clear_codex_hook_observation()
                            .map_err(IntegrationError::Io)?;
                    }
                }
                return self.status_from_document(ctx, &document, &reporter);
            }
            FragmentState::Ambiguous => return Err(IntegrationError::OwnershipAmbiguous),
            FragmentState::Installed | FragmentState::Drifted => {}
        }
        let replacement = serde_json::to_vec_pretty(&document)
            .map_err(|error| IntegrationError::InvalidConfig(error.to_string()))?;
        transaction.commit(&replacement)?;
        if self.contract.harness_id == "codex" {
            if let Some(metadata) = ctx.workspace_metadata.as_ref() {
                metadata
                    .clear_codex_hook_observation()
                    .map_err(IntegrationError::Io)?;
            }
        }
        self.status(ctx)
    }
}

pub(crate) fn reconcile_current(
    resolver: &crate::harness::integration::ReporterAssetResolver,
) -> Result<PathBuf, IntegrationError> {
    resolver.reconcile(ReporterPlatform::current().asset_name())
}

pub(crate) fn reconcile_all_platforms(
    resolver: &crate::harness::integration::ReporterAssetResolver,
) -> Result<PathBuf, IntegrationError> {
    resolver.reconcile(ReporterPlatform::Posix.asset_name())?;
    resolver.reconcile(ReporterPlatform::WindowsPowerShell.asset_name())?;
    resolver.stable_path(ReporterPlatform::current().asset_name())
}

#[allow(dead_code)] // Read by generic integration routes in Task 8.
pub(crate) fn generic_shell_status(
    harness_id: &str,
    _workspace: &Path,
    enabled: bool,
    tool_detected: bool,
) -> IntegrationStatus {
    IntegrationStatus {
        harness_id: harness_id.into(),
        enabled,
        tool_detected,
        registration: IntegrationRegistration::Unsupported,
        ownership: IntegrationOwnership::None,
        activation: IntegrationActivation::NotApplicable,
        coverage: IntegrationCoverage::None,
        diagnostics: vec![IntegrationDiagnostic {
            code: "no_deterministic_integration".into(),
            message: "Generic shell has no deterministic workspace integration mechanism.".into(),
            action: None,
        }],
        confirmation: None,
    }
}

pub(crate) fn reporter_invocation_for_platform(
    platform: ReporterPlatform,
    path: &Path,
    marker: &str,
) -> ReporterInvocation {
    match platform {
        ReporterPlatform::Posix => ReporterInvocation {
            program: path.to_string_lossy().into_owned(),
            args: vec!["--marker".into(), marker.into()],
            shell_command: format!(
                "{} --marker {}",
                shell_quote(&path.to_string_lossy()),
                shell_quote(marker)
            ),
        },
        ReporterPlatform::WindowsPowerShell => {
            let args = vec![
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-ExecutionPolicy".into(),
                "Bypass".into(),
                "-File".into(),
                path.to_string_lossy().into_owned(),
                "-Marker".into(),
                marker.into(),
            ];
            ReporterInvocation {
                program: "powershell.exe".into(),
                shell_command: format!(
                    "powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File {} -Marker {}",
                    powershell_quote(&path.to_string_lossy()),
                    powershell_quote(marker)
                ),
                args,
            }
        }
    }
}

pub(crate) fn reporter_invocation(path: &Path, marker: &str) -> ReporterInvocation {
    reporter_invocation_for_platform(ReporterPlatform::current(), path, marker)
}

pub(crate) fn event_reporter_invocation_for_platform(
    platform: ReporterPlatform,
    path: &Path,
    marker: &str,
    event: &str,
) -> ReporterInvocation {
    let mut invocation = reporter_invocation_for_platform(platform, path, marker);
    let flag = match platform {
        ReporterPlatform::Posix => "--event",
        ReporterPlatform::WindowsPowerShell => "-Event",
    };
    invocation.args.extend([flag.into(), event.into()]);
    let quoted_event = match platform {
        ReporterPlatform::Posix => shell_quote(event),
        ReporterPlatform::WindowsPowerShell => powershell_quote(event),
    };
    invocation
        .shell_command
        .push_str(&format!(" {flag} {quoted_event}"));
    invocation
}

/// Rewrites an absolute reporter-script path into a `$HOME`-relative shell
/// expression, so the resulting hook command is byte-identical no matter
/// whose machine generated it. Required before Codex's reporter invocation
/// is safe to persist into a git-tracked, team-shared `.codex/hooks.json` —
/// Codex has no local-only hooks file the way Claude's `settings.local.json`
/// is local by convention (ADR 0035, ADR 0036). POSIX only; Codex on
/// Windows keeps writing a resolved absolute path (see ADR 0036).
pub(crate) fn portable_reporter_path(reporter: &Path) -> Result<PathBuf, IntegrationError> {
    let home = dirs::home_dir().ok_or_else(|| {
        IntegrationError::InvalidConfig(
            "Could not resolve a home directory to build a portable Codex hook command.".into(),
        )
    })?;
    let suffix = reporter.strip_prefix(&home).map_err(|_| {
        IntegrationError::InvalidConfig(format!(
            "Codex reporter script {} is not under the home directory; cannot build a portable hook command.",
            reporter.display()
        ))
    })?;
    Ok(Path::new("$HOME").join(suffix))
}

/// POSIX-only portable counterpart to `reporter_invocation`. Same shape,
/// but the path segment is `$HOME`-relative and double-quoted instead of
/// single-quoted (`shell_quote` always single-quotes, and single-quoted
/// strings don't expand `$HOME` in POSIX shells). Double-quoting is safe
/// here specifically because everything after the one intentional `$HOME`
/// expansion is a fixed, OrkWorks-authored suffix — never user input, and
/// never containing a `"` or an unintended second `$` — the same
/// never-untrusted-input guarantee `shell_quote` gives the marker argument,
/// which stays single-quoted and unchanged.
pub(crate) fn portable_reporter_invocation(
    reporter: &Path,
    marker: &str,
) -> Result<ReporterInvocation, IntegrationError> {
    let portable = portable_reporter_path(reporter)?;
    Ok(portable_reporter_invocation_from_path(&portable, marker))
}

/// Format an already resolved portable path without reading home or the filesystem.
fn portable_reporter_invocation_from_path(portable: &Path, marker: &str) -> ReporterInvocation {
    let path_str = portable.to_string_lossy().into_owned();
    ReporterInvocation {
        // program/args are unexpanded ("$HOME/..." is only meaningful once
        // shell-interpreted) — codex.rs only ever reads shell_command.
        // Do not spawn program/args directly the way claude.rs does with
        // its own (always-absolute) reporter_invocation.
        program: path_str.clone(),
        args: vec!["--marker".into(), marker.into()],
        shell_command: format!("\"{path_str}\" --marker {}", shell_quote(marker)),
    }
}

fn shell_quote(value: &str) -> String {
    // Close the quoted string, emit a literal quote via the standard
    // close-escape-reopen idiom (`'\''`), then reopen — NOT `'\"'\"'`, which
    // embeds a literal backslash and leaves the quoting unbalanced.
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn powershell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::harness::definition::{BuiltinDocument, IntegrationBinding, EMBEDDED_BUILTINS};
    use crate::harness::integration::{
        DetectedTool, IntegrationContext, IntegrationOwnership, IntegrationRegistration,
        ReporterAssetResolver,
    };
    use crate::metadata::MetadataStore;
    use serde_json::json;

    #[test]
    fn report_harness_event_does_not_default_other_harness_notifications_to_waiting() {
        let script = include_str!("../../../scripts/report-harness-event.sh");
        assert!(script.contains("ORKWORKS_SESSION_ID"));
        assert!(script.contains("ORKWORKS_PORT"));
        assert!(script.contains("/sessions/$ORKWORKS_SESSION_ID/attention"));
        assert!(script.contains("status=\"\""));
        assert!(script.contains("--status"));
        assert!(script.contains("\"status\":sys.argv[1]"));
    }

    #[test]
    fn report_harness_event_captures_claude_session_id_only_for_claude_marker() {
        let script = include_str!("../../../scripts/report-harness-event.sh");
        assert!(script.contains("claude-code"));
        assert!(script.contains("session_id"));
        assert!(script.contains("/sessions/$ORKWORKS_SESSION_ID/harness-session"));
        assert!(script.contains("claude_hook"));
    }

    #[test]
    fn report_harness_event_captures_codex_session_id_only_for_codex_marker() {
        let script = include_str!("../../../scripts/report-harness-event.sh");
        assert!(script.contains(":codex"));
        assert!(script.contains("hookFingerprint"));
        assert!(script.contains("/sessions/$ORKWORKS_SESSION_ID/harness-session"));
        assert!(script.contains("codex_hook"));
    }

    #[test]
    fn report_harness_event_skips_generic_attention_for_codex_marker() {
        // SessionStart (what Codex's marker is installed on) fires at session
        // start/resume/clear/compact, not when Codex needs input — unlike
        // every other marker here, which hooks a genuine "needs input" event.
        // Posting the generic waiting_for_input attention update for codex
        // would mislabel every freshly launched session.
        let trace = run_report_harness_event_sh_trace(
            "orkworks:harness-integration:v2:codex",
            r#"{"session_id":"thr_123","cwd":"/tmp","hook_event_name":"SessionStart","source":"startup"}"#,
        );
        assert!(
            !trace.contains("attention_payload="),
            "codex marker must not post generic attention; trace:\n{trace}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn report_harness_event_maps_codex_prompt_submission_to_working_attention() {
        let trace = run_report_harness_event_sh_trace_with_args(
            "orkworks:harness-integration:v2:codex",
            r#"{"session_id":"thr_123","hook_event_name":"UserPromptSubmit"}"#,
            &[
                "--event",
                "UserPromptSubmit",
                "--hook-fingerprint",
                "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1",
            ],
        );
        assert!(
            trace.contains(r#""status": "working""#),
            "expected a working attention payload for UserPromptSubmit; trace:\n{trace}"
        );
        assert!(
            trace.contains(r#""event": "UserPromptSubmit""#),
            "expected the Codex event provenance in the attention payload; trace:\n{trace}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn report_harness_event_maps_codex_permission_to_waiting_and_stop_to_idle() {
        for (event, expected_status) in
            [("PermissionRequest", "waiting_for_input"), ("Stop", "idle")]
        {
            let trace = run_report_harness_event_sh_trace_with_args(
                "orkworks:harness-integration:v2:codex",
                &format!(r#"{{"session_id":"thr_123","hook_event_name":"{event}"}}"#),
                &["--event", event, "--hook-fingerprint", "a1a1a1"],
            );
            assert!(
                trace.contains(&format!(r#""status": "{expected_status}""#)),
                "expected {event} to report {expected_status}; trace:\n{trace}"
            );
            assert!(
                trace.contains(&format!(r#""event": "{event}""#)),
                "expected {event} provenance in the attention payload; trace:\n{trace}"
            );
        }
    }

    #[test]
    fn report_harness_event_bounds_every_curl_with_a_timeout() {
        let script = include_str!("../../../scripts/report-harness-event.sh");
        let max_time_count = script.matches("--max-time").count();
        assert_eq!(
            max_time_count, 6,
            "every possible curl call (Codex attention, prompt attention, harness-session, plan-path, \
             rate-limits, Antigravity identity/attention) must cap its own runtime so a stuck orkworksd cannot hang the \
             harness's own hook mechanism"
        );
    }

    #[test]
    fn report_harness_event_parses_the_marker_flag() {
        let script = include_str!("../../../scripts/report-harness-event.sh");
        assert!(script.contains("--marker"));
    }

    #[test]
    fn report_harness_event_forwards_reported_cwd_for_claude_marker() {
        let script = include_str!("../../../scripts/report-harness-event.sh");
        assert!(script.contains("data.get(\"cwd\")"));
        assert!(script.contains("payload[\"cwd\"] = cwd"));
    }

    /// Runs the real `report-harness-event.sh` with the given stdin payload
    /// under `bash -x`, returning its stderr trace (which `set -x` writes
    /// each executed command to, including the constructed JSON payloads).
    fn run_report_harness_event_sh_trace(marker: &str, stdin_payload: &str) -> String {
        run_report_harness_event_sh_trace_with_args(marker, stdin_payload, &[])
    }

    /// Same as `run_report_harness_event_sh_trace`, but lets the caller pass
    /// extra reporter-script flags after `--marker <value>` — e.g.
    /// `--report-plan-path` for Claude's PostToolUse transport.
    fn run_report_harness_event_sh_trace_with_args(
        marker: &str,
        stdin_payload: &str,
        extra_args: &[&str],
    ) -> String {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let script_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/scripts/report-harness-event.sh"
        );
        let home = tempfile::tempdir().unwrap();
        let bin = tempfile::tempdir().unwrap();
        let curl_log = bin.path().join("curl.log");
        let curl_path = bin.path().join("curl");
        fs::write(
            &curl_path,
            format!(
                "#!/bin/sh\nprintf 'curl %s\\n' \"$*\" >> '{}'\ncase \"$*\" in *--write-out*) printf 200;; esac\n",
                curl_log.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&curl_path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut command = Command::new("bash");
        command
            .arg("-x")
            .arg(script_path)
            .arg("--marker")
            .arg(marker);
        for arg in extra_args {
            command.arg(arg);
        }
        let mut child = command
            .env("HOME", home.path())
            .env("ORKWORKS_SESSION_ID", "test-session")
            .env("ORKWORKS_REPORT_TOKEN", "test-report-token")
            .env("ORKWORKS_PROMPT_HOOK_GENERATION", "test-generation")
            .env("ORKWORKS_PORT", "1")
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    bin.path().display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn report-harness-event.sh");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin_payload.as_bytes())
            .unwrap();
        let output = child
            .wait_with_output()
            .expect("script should run to completion");
        assert!(
            output.status.success(),
            "script exited non-zero: {output:?}"
        );
        format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stderr),
            fs::read_to_string(curl_log).unwrap_or_default()
        )
    }

    #[cfg(unix)]
    #[test]
    fn report_harness_event_runs_and_forwards_cwd_from_a_real_claude_payload() {
        let trace = run_report_harness_event_sh_trace(
            "orkworks:harness-integration:v2:claude-code",
            r#"{"session_id":"abc123","cwd":"/tmp/some/worktree"}"#,
        );
        assert!(
            trace.contains("/tmp/some/worktree"),
            "expected the reported cwd to be extracted from stdin; trace:\n{trace}"
        );
        assert!(
            trace.contains(r#""harnessSessionId":"abc123","source":"claude_hook","confidence":0.98,"promptHookGeneration":"test-generation""#),
            "expected session_id to still be forwarded when both fields are present; trace:\n{trace}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn report_harness_event_registers_claude_identity_and_leaves_unmapped_events_noop() {
        let trace = run_report_harness_event_sh_trace_with_args(
            "orkworks:harness-integration:v2:claude-code",
            r#"{"session_id":"claude-native-1","cwd":"/workspace"}"#,
            &["--event", "Notification"],
        );
        let registration = trace
            .find("/harness-session")
            .expect("Claude invocation registers its native session identity");
        assert!(trace.contains("promptHookGeneration"));
        assert!(trace.contains("test-generation"));
        assert!(
            trace.contains(r#""cwd":"/workspace""#),
            "identity POST should carry cwd independently of attention; trace:\n{trace}"
        );
        assert!(
            !trace.contains("/attention"),
            "Claude notifications without a recognized notification_type remain no-op; registration at {registration}; trace:\n{trace}"
        );
    }

    #[cfg(any(unix, windows))]
    const CLAUDE_CLEAR_CASES: &[(&str, bool)] = &[
        (
            r#"{"session_id":"claude-native","hook_event_name":"SessionStart","source":"clear"}"#,
            true,
        ),
        (
            r#"{"session_id":"claude-native","hook_event_name":"Session\u0000Start","source":"clear"}"#,
            false,
        ),
        (
            r#"{"session_id":"claude-native","hook_event_name":"SessionStart","source":"cle\u00adar"}"#,
            false,
        ),
        (r#"{"session_id":"claude-native","source":"clear"}"#, false),
        (
            r#"{"session_id":"claude-native","hook_event_name":"Notification","source":"clear"}"#,
            false,
        ),
        (
            r#"{"session_id":"claude-native","hook_event_name":"SessionStart","source":"clear","agent_id":"child"}"#,
            false,
        ),
        (
            r#"{"session_id":"claude-native","hook_event_name":"SessionStart","source":"clear","agent_type":null}"#,
            false,
        ),
        (
            r#"{"session_id":"claude-native","hook_event_name":"SessionStart","source":"clear","reason":null}"#,
            false,
        ),
        (
            r#"{"session_id":"claude-native","hook_event_name":"SessionStart","source":["clear"]}"#,
            false,
        ),
        (
            r#"{"session_id":"claude-native","hook_event_name":"SessionStart","source":"resume"}"#,
            false,
        ),
    ];

    #[cfg(unix)]
    #[test]
    fn report_harness_event_claude_clear_requires_matching_root_payload() {
        for &(payload, expected) in CLAUDE_CLEAR_CASES {
            let trace = run_report_harness_event_sh_trace_with_args(
                "orkworks:harness-integration:v2:claude-code",
                payload,
                &["--event", "SessionStart"],
            );
            let calls: Vec<_> = trace
                .lines()
                .filter(|line| line.starts_with("curl "))
                .collect();
            assert_eq!(calls.len(), 1, "{payload}");
            let call = calls[0];
            assert!(
                call.contains("/harness-session")
                    && call.contains(r#""harnessSessionId":"claude-native""#)
            );
            assert_eq!(
                call.contains(r#""sessionStartSource":"clear""#),
                expected,
                "{payload}"
            );
            assert_eq!(
                call.contains(r#""sessionStartEvent":"SessionStart""#),
                expected,
                "{payload}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn report_harness_event_posts_claude_prompt_only_after_registration_succeeds() {
        let trace = run_report_harness_event_sh_trace_with_args(
            "orkworks:harness-integration:v2:claude-code",
            r#"{"hook_event_name":"Notification","session_id":"claude-native-1","notification_type":"permission_prompt"}"#,
            &["--event", "Notification"],
        );
        let registration = trace.find("/harness-session").unwrap();
        let attention = trace.find("/attention").unwrap();
        assert!(
            registration < attention,
            "registration must precede attention; trace:\n{trace}"
        );
        assert!(trace.contains("notificationType"), "{trace}");
        assert!(trace.contains("permission_prompt"), "{trace}");
        assert!(trace.contains("promptHookGeneration"), "{trace}");
    }

    #[cfg(unix)]
    #[test]
    fn report_harness_event_posts_timestamped_copilot_prompt_after_registration() {
        let trace = run_report_harness_event_sh_trace_with_args(
            "orkworks:harness-integration:v2:copilot",
            r#"{"sessionId":"copilot-native-1","notification_type":"elicitation_dialog","timestamp":"2026-10-02T09:00:00Z"}"#,
            &["--event", "notification"],
        );
        let registration = trace.find("/harness-session").unwrap();
        let attention = trace.find("/attention").unwrap();
        assert!(
            registration < attention,
            "registration must precede attention; trace:\n{trace}"
        );
        assert!(trace.contains("observedAt"), "{trace}");
        assert!(trace.contains("2026-10-02T09:00:00Z"), "{trace}");
    }

    #[cfg(unix)]
    #[test]
    fn report_harness_event_forwards_copilot_reset_timestamp() {
        let trace = run_report_harness_event_sh_trace_with_args(
            "orkworks:harness-integration:v2:copilot",
            r#"{"sessionId":"copilot-native-new","timestamp":1790899200000,"source":"new"}"#,
            &["--event", "sessionStart"],
        );
        assert!(trace.contains("sessionStartObservedAt"), "{trace}");
        assert!(trace.contains("sessionStartEvent"), "{trace}");
        assert!(trace.contains("sessionStartSource"), "{trace}");
    }

    #[cfg(unix)]
    #[test]
    fn report_harness_event_posts_copilot_submitted_prompt_after_registration() {
        let trace = run_report_harness_event_sh_trace_with_args(
            "orkworks:harness-integration:v2:copilot",
            r#"{"sessionId":"copilot-native-1","timestamp":1790899200000,"prompt":"private prompt"}"#,
            &["--event", "userPromptSubmitted"],
        );
        let registration = trace.find("/harness-session").unwrap();
        let attention = trace
            .find("/attention")
            .expect("submitted prompt reports working");
        assert!(registration < attention, "{trace}");
        assert!(trace.contains(r#""status":"working""#), "{trace}");
        assert!(
            trace.contains(r#""observedAt":"2026-10-02T00:00:00.000000Z""#),
            "{trace}"
        );
        assert!(
            trace
                .lines()
                .filter(|line| line.starts_with("curl "))
                .all(|line| !line.contains("private prompt")),
            "{trace}"
        );
    }

    #[test]
    fn report_harness_event_forwards_session_id_without_shifting_when_cwd_is_absent() {
        // Regression test: the cwd/session_id extraction is a single
        // delimited-line parse (not two `python3` calls), and an earlier
        // version used a whitespace delimiter that `read` silently strips
        // when the first field is empty — shifting session_id into the cwd
        // variable instead. This payload has no "cwd" key at all.
        let trace = run_report_harness_event_sh_trace(
            "orkworks:harness-integration:v2:claude-code",
            r#"{"session_id":"abc123"}"#,
        );
        assert!(
            trace.contains(r#""harnessSessionId":"abc123","source":"claude_hook","confidence":0.98,"promptHookGeneration":"test-generation""#),
            "session_id must still be forwarded correctly, not shifted into the cwd slot; trace:\n{trace}"
        );
        assert!(!trace.contains("/attention"));
    }

    #[test]
    fn report_harness_event_runs_and_forwards_session_id_from_a_real_codex_session_start_payload() {
        let trace = run_report_harness_event_sh_trace_with_args(
            "orkworks:harness-integration:v2:codex",
            r#"{"session_id":"thr_123","cwd":"/tmp/some/worktree","hook_event_name":"SessionStart","source":"startup"}"#,
            &[
                "--event",
                "SessionStart",
                "--hook-fingerprint",
                "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1",
            ],
        );
        assert!(
            trace.contains(r#""harnessSessionId":"thr_123""#)
                && trace.contains(r#""sessionStartSource":"startup""#)
                && trace.contains(r#""sessionStartEvent":"SessionStart""#)
                && trace.contains(r#""hookFingerprint":""#),
            "expected codex session_id and hook fingerprint to be forwarded together in one payload; trace:\n{trace}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn report_harness_event_captures_owning_codex_session_id_from_hook_event() {
        let trace = run_report_harness_event_sh_trace_with_args(
            "orkworks:harness-integration:v2:codex",
            r#"{"session_id":"thr_123","hook_event_name":"UserPromptSubmit"}"#,
            &["--event", "UserPromptSubmit"],
        );
        assert!(
            trace.contains(r#""harnessSessionId":"thr_123""#),
            "later Codex hook events can recover the owning session ID; trace:\n{trace}"
        );
    }

    #[test]
    fn report_harness_event_forwards_codex_clear_source() {
        let trace = run_report_harness_event_sh_trace_with_args(
            "orkworks:harness-integration:v2:codex",
            r#"{"session_id":"thr_new","cwd":"/tmp/some/worktree","hook_event_name":"SessionStart","source":"clear"}"#,
            &["--event", "SessionStart"],
        );
        assert!(
            trace.contains(r#""harnessSessionId":"thr_new""#)
                && trace.contains(r#""sessionStartSource":"clear""#)
                && trace.contains(r#""sessionStartEvent":"SessionStart""#),
            "explicit Codex reset source must reach the authenticated identity merge; trace:\n{trace}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn codex_identity_hook_spools_report_without_network_or_persisting_token() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let mailbox = tempfile::tempdir().unwrap();
        let bin = tempfile::tempdir().unwrap();
        let curl_calls = bin.path().join("curl-calls");
        let curl = bin.path().join("curl");
        fs::write(
            &curl,
            format!("#!/bin/sh\nprintf called >> '{}'\n", curl_calls.display()),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();

        let script_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/scripts/report-harness-event.sh"
        );
        let mut child = Command::new("bash")
            .arg(script_path)
            .arg("--marker")
            .arg("orkworks:harness-integration:v2:codex")
            .arg("--event")
            .arg("SessionStart")
            .arg("--hook-fingerprint")
            .arg("a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1")
            .env("PATH", format!("{}:/usr/bin:/bin", bin.path().display()))
            .env("ORKWORKS_SESSION_ID", "test-session")
            .env("ORKWORKS_PORT", "1")
            .env("ORKWORKS_REPORT_TOKEN", "report-secret")
            .env("ORKWORKS_CODEX_SESSION_REPORT_DIR", mailbox.path())
            .stdin(Stdio::piped())
            .spawn()
            .expect("spawn Codex hook reporter");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                br#"{"session_id":"thr_clear","hook_event_name":"SessionStart","source":"clear"}"#,
            )
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());

        let reports = fs::read_dir(mailbox.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect::<Vec<_>>();
        assert_eq!(reports.len(), 1, "the hook must publish one report");
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(&reports[0]).unwrap()).unwrap();
        assert_eq!(report["report"]["harnessSessionId"], "thr_clear");
        assert_eq!(report["report"]["source"], "codex_hook");
        assert_eq!(report["report"]["sessionStartSource"], "clear");
        assert_eq!(report["report"]["sessionStartEvent"], "SessionStart");
        assert_eq!(
            report["report"]["hookFingerprint"],
            "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1"
        );
        assert!(!report.to_string().contains("report-secret"));
        assert!(
            !curl_calls.exists(),
            "identity reports must use the mailbox"
        );
    }

    #[test]
    fn report_harness_event_ps1_gates_other_harness_attention_behind_authority() {
        let script = include_str!("../../../scripts/report-harness-event.ps1");
        assert!(script.contains("ORKWORKS_SESSION_ID"));
        assert!(script.contains("ORKWORKS_PORT"));
        assert!(script.contains("/sessions/$sessionId/attention"));
        assert!(script.contains("$sessionSource -eq \"codex_hook\" -and $codexAttention"));
        assert!(script.contains("ORKWORKS_PROMPT_HOOK_GENERATION"));
        assert!(script.contains("promptHookGeneration"));
        assert!(script.contains("$nativeRegistrationAccepted -and $promptNotificationAllowed"));
        assert!(script.contains("notification_type"));
        assert!(script.contains("sessionStartObservedAt"));
        assert!(script.contains("FromUnixTimeMilliseconds"));
    }

    #[test]
    fn report_harness_event_ps1_captures_claude_session_id_only_for_claude_marker() {
        let script = include_str!("../../../scripts/report-harness-event.ps1");
        assert!(script.contains("claude-code"));
        assert!(script.contains("session_id"));
        assert!(script.contains("/sessions/$sessionId/harness-session"));
        assert!(script.contains("claude_hook"));
        assert!(script.contains("Test-SafeHookString $data.session_id"));
        assert!(script.contains("$sessionReport[\"cwd\"] = $reportedCwd"));
    }

    #[test]
    fn report_harness_event_ps1_captures_codex_session_id_only_for_codex_marker() {
        let script = include_str!("../../../scripts/report-harness-event.ps1");
        assert!(script.contains(":codex"));
        assert!(script.contains("/sessions/$sessionId/harness-session"));
        assert!(script.contains("codex_hook"));
        assert!(script.contains("sessionStartSource"));
        assert!(script.contains("sessionStartEvent"));
        assert!(script.contains("(Test-SafeHookString $data.session_id)"));
        assert!(!script.contains("codexProcessId"));
        assert!(!script.contains("Find-CodexProcessId"));
        assert!(script.contains("$Event -eq \"SessionStart\" -and $data"));
    }

    #[cfg(windows)]
    #[test]
    fn report_harness_event_ps1_spools_codex_identity_without_network_or_token() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let mailbox = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let curl_calls = temp.path().join("curl-calls");
        let wrapper = temp.path().join("run-reporter.ps1");
        let script_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scripts/report-harness-event.ps1");
        std::fs::write(
            &wrapper,
            r#"function Invoke-RestMethod { Add-Content -Path $env:ORKWORKS_CURL_CALLS -Value called; throw 'unexpected HTTP' }
& $env:ORKWORKS_REPORTER_SCRIPT -Marker 'orkworks:harness-integration:v2:codex' -Event 'SessionStart' -HookFingerprint 'a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1'"#,
        )
        .unwrap();
        let mut child = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(wrapper)
            .env("ORKWORKS_REPORTER_SCRIPT", script_path)
            .env("ORKWORKS_CURL_CALLS", &curl_calls)
            .env("ORKWORKS_SESSION_ID", "test-session")
            .env("ORKWORKS_PORT", "1")
            .env("ORKWORKS_REPORT_TOKEN", "report-secret")
            .env("ORKWORKS_CODEX_SESSION_REPORT_DIR", mailbox.path())
            .stdin(Stdio::piped())
            .spawn()
            .expect("spawn PowerShell hook reporter");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                br#"{"session_id":"thr_clear","hook_event_name":"SessionStart","source":"clear"}"#,
            )
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");

        let reports = std::fs::read_dir(mailbox.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect::<Vec<_>>();
        assert_eq!(reports.len(), 1);
        let report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&reports[0]).unwrap()).unwrap();
        assert_eq!(report["report"]["harnessSessionId"], "thr_clear");
        assert_eq!(report["report"]["sessionStartSource"], "clear");
        assert!(!report.to_string().contains("report-secret"));
        assert!(
            !curl_calls.exists(),
            "identity reports must use the mailbox"
        );
    }

    #[cfg(windows)]
    #[test]
    fn report_harness_event_ps1_native_scalar_success_fallback_and_secret_exclusion() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let temp = tempfile::tempdir().unwrap();
        let mailbox = temp.path().join("mailbox");
        std::fs::create_dir(&mailbox).unwrap();
        let capture = temp.path().join("requests.jsonl");
        let wrapper = temp.path().join("run-reporter.ps1");
        std::fs::write(&wrapper, r#"if (-not [string]::Equals($HOME, $env:ORKWORKS_FIXTURE_HOME, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'fixture-home-isolated=false'
}
function Invoke-RestMethod {
    param($Method, $Uri, $Headers, $ContentType, $Body, $TimeoutSec)
    Add-Content -Path $env:ORKWORKS_REQUEST_CAPTURE -Value $Body
}
& $env:ORKWORKS_REPORTER_SCRIPT -Marker 'orkworks:harness-integration:v2:codex' -Event $env:ORKWORKS_TEST_EVENT -HookFingerprint $env:ORKWORKS_TEST_FINGERPRINT"#).unwrap();
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scripts/report-harness-event.ps1");
        for (event, marker, directory, root, fingerprint, null_ids) in [
            (
                "PreToolUse",
                "1",
                mailbox.clone(),
                "root-1",
                "a".repeat(64),
                false,
            ),
            (
                "PermissionRequest",
                "1",
                mailbox.clone(),
                "root-1",
                "a".repeat(64),
                false,
            ),
            (
                "PostToolUse",
                "1",
                mailbox.clone(),
                "root-1",
                "a".repeat(64),
                false,
            ),
            (
                "PermissionRequest",
                "1",
                mailbox.clone(),
                "root-1",
                "a".repeat(64),
                true,
            ),
            (
                "PermissionRequest",
                "0",
                mailbox.clone(),
                "root-1",
                "a".repeat(64),
                false,
            ),
            (
                "PermissionRequest",
                "1",
                temp.path().join("absent"),
                "root-1",
                "a".repeat(64),
                false,
            ),
            (
                "PermissionRequest",
                "1",
                mailbox.clone(),
                "bad root",
                "a".repeat(64),
                false,
            ),
            (
                "PermissionRequest",
                "1",
                mailbox.clone(),
                "root-1",
                "bad".into(),
                false,
            ),
        ] {
            let payload = serde_json::json!({"session_id":root, "turn_id":if null_ids { serde_json::json!({}) } else { serde_json::json!("turn-1") }, "tool_use_id":if null_ids { "bad id" } else { "tool-1" }, "tool_input":{"command":"command-secret"}, "tool_response":"response-secret"});
            let mut child = Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&wrapper)
                // Let Windows PowerShell rebuild its module path after the pwsh intermediary.
                .env_remove("PSModulePath")
                .env("USERPROFILE", temp.path())
                .env("ORKWORKS_FIXTURE_HOME", temp.path())
                .env("ORKWORKS_REPORTER_SCRIPT", &script)
                .env("ORKWORKS_REQUEST_CAPTURE", &capture)
                .env("ORKWORKS_TEST_EVENT", event)
                .env("ORKWORKS_TEST_FINGERPRINT", fingerprint)
                .env("ORKWORKS_CODEX_NATIVE_APPROVAL", marker)
                .env("ORKWORKS_CODEX_SESSION_REPORT_DIR", directory)
                .env("ORKWORKS_SESSION_ID", "session-secret")
                .env("ORKWORKS_PORT", "1")
                .env("ORKWORKS_REPORT_TOKEN", "report-secret")
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(payload.to_string().as_bytes())
                .unwrap();
            assert!(child.wait_with_output().unwrap().status.success());
        }
        let full_mailbox = temp.path().join("full-mailbox");
        std::fs::create_dir(&full_mailbox).unwrap();
        for slot in 0..64 {
            std::fs::write(
                full_mailbox.join(format!("approval-{slot:02}.json")),
                b"occupied",
            )
            .unwrap();
        }
        let mut child = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&wrapper)
            .env_remove("PSModulePath")
            .env("USERPROFILE", temp.path())
            .env("ORKWORKS_FIXTURE_HOME", temp.path())
            .env("ORKWORKS_REPORTER_SCRIPT", &script)
            .env("ORKWORKS_REQUEST_CAPTURE", &capture)
            .env("ORKWORKS_TEST_EVENT", "PermissionRequest")
            .env("ORKWORKS_TEST_FINGERPRINT", "a".repeat(64))
            .env("ORKWORKS_CODEX_NATIVE_APPROVAL", "1")
            .env("ORKWORKS_CODEX_SESSION_REPORT_DIR", &full_mailbox)
            .env("ORKWORKS_SESSION_ID", "session-secret")
            .env("ORKWORKS_PORT", "1")
            .env("ORKWORKS_REPORT_TOKEN", "report-secret")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(br#"{"session_id":"root-1"}"#)
            .unwrap();
        assert!(child.wait_with_output().unwrap().status.success());
        let full_entries = std::fs::read_dir(&full_mailbox)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        let approval_slots = full_entries
            .iter()
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("approval-"))
            })
            .count();
        assert_eq!(approval_slots, 64, "full slot queue must stay bounded");
        assert!(
            full_entries.iter().all(|path| {
                !path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(".pending-"))
            }),
            "full slot queue must clean up staged envelopes"
        );
        for path in full_entries.iter().filter(|path| {
            !path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("approval-"))
        }) {
            let identity: serde_json::Value =
                serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            assert!(identity.get("report").is_some());
            assert!(identity.get("approval").is_none());
        }
        let records = std::fs::read_dir(&mailbox)
            .unwrap()
            .map(|e| {
                let bytes = std::fs::read(e.unwrap().path()).unwrap();
                assert!(bytes.len() <= 4096);
                let text = String::from_utf8(bytes).unwrap();
                for secret in [
                    "command-secret",
                    "response-secret",
                    "report-secret",
                    "session-secret",
                ] {
                    assert!(!text.contains(secret));
                }
                serde_json::from_str::<serde_json::Value>(&text).unwrap()
            })
            .collect::<Vec<_>>();
        let approvals = records
            .iter()
            .filter_map(|r| r.get("approval"))
            .collect::<Vec<_>>();
        assert_eq!(approvals.len(), 4);
        for approval in &approvals {
            assert_eq!(approval.as_object().unwrap().len(), 6);
            assert_eq!(approval["rootId"], "root-1");
            let at = approval["observedAt"].as_str().unwrap();
            assert_eq!(at.len(), 27);
            assert!(chrono::DateTime::parse_from_rfc3339(at).is_ok());
        }
        assert!(approvals
            .iter()
            .any(|a| a["turnId"].is_null() && a["toolUseId"].is_null()));
        let requests = std::fs::read_to_string(&capture).unwrap();
        let waits = requests
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .filter(|b| b["status"] == "waiting_for_input")
            .count();
        assert_eq!(waits, 5, "unowned or full native routes use immediate HTTP");
        let diagnostic = std::fs::read_to_string(
            temp.path()
                .join(".orkworks/hook-scripts/report-harness-event-diagnostic.json"),
        )
        .unwrap();
        for secret in [
            "command-secret",
            "response-secret",
            "report-secret",
            "session-secret",
            "root-1",
        ] {
            assert!(!diagnostic.contains(secret));
        }
        // Inspect the actual file's ACL without exporting identities, ACLs or errors.
        let acl_verifier = temp.path().join("verify-diagnostic-acl.ps1");
        std::fs::write(
            &acl_verifier,
            r#"try {
    if (-not [string]::Equals($HOME, $env:ORKWORKS_FIXTURE_HOME, [System.StringComparison]::OrdinalIgnoreCase)) { exit 1 }
    $acl = Get-Acl -LiteralPath $env:ORKWORKS_FIXTURE_DIAGNOSTIC -ErrorAction Stop
    $identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
    try {
        $sid = $identity.User
        $owner = $acl.GetOwner([System.Security.Principal.SecurityIdentifier])
        $rules = $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])
        if (-not $acl.AreAccessRulesProtected -or -not $owner.Equals($sid) -or $rules.Count -ne 1) { exit 1 }
        $rule = $rules[0]
        if ($rule.IsInherited -or
            $rule.AccessControlType -ne [System.Security.AccessControl.AccessControlType]::Allow -or
            $rule.FileSystemRights -ne [System.Security.AccessControl.FileSystemRights]::FullControl -or
            -not $rule.IdentityReference.Equals($sid)) { exit 1 }
    } finally {
        $identity.Dispose()
    }
    [Console]::Out.Write('diagnostic-acl-private')
} catch {
    exit 1
}"#,
        )
        .unwrap();
        let acl_result = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&acl_verifier)
            .env_remove("PSModulePath")
            .env("USERPROFILE", temp.path())
            .env("ORKWORKS_FIXTURE_HOME", temp.path())
            .env(
                "ORKWORKS_FIXTURE_DIAGNOSTIC",
                temp.path()
                    .join(".orkworks/hook-scripts/report-harness-event-diagnostic.json"),
            )
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .unwrap();
        assert!(
            acl_result.status.success(),
            "diagnostic ACL verification failed"
        );
        assert!(
            acl_result.stdout == b"diagnostic-acl-private",
            "diagnostic ACL verification marker missing"
        );
    }

    #[cfg(windows)]
    #[test]
    fn report_harness_event_ps1_rejects_array_lifecycle_sources() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let temp = tempfile::tempdir().unwrap();
        let capture = temp.path().join("requests.jsonl");
        let wrapper = temp.path().join("run-reporter.ps1");
        let script_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scripts/report-harness-event.ps1");
        std::fs::write(
            &wrapper,
            r#"function Invoke-RestMethod {
    param($Method, $Uri, $Headers, $ContentType, $Body, $TimeoutSec)
    Add-Content -Path $env:ORKWORKS_REQUEST_CAPTURE -Value $Body
}
& $env:ORKWORKS_REPORTER_SCRIPT -Marker $env:ORKWORKS_TEST_MARKER -Event $env:ORKWORKS_TEST_EVENT"#,
        )
        .unwrap();

        let cases = CLAUDE_CLEAR_CASES
            .iter()
            .map(|&(payload, expected)| {
                (
                    "orkworks:harness-integration:v2:claude-code",
                    "SessionStart",
                    payload,
                    expected,
                )
            })
            .chain([(
                "orkworks:harness-integration:v2:copilot",
                "sessionStart",
                r#"{"sessionId":"copilot-native","source":["new"]}"#,
                false,
            )]);
        let ends = [
            (
                r#"{"hook_event_name":"SessionEnd","session_id":"claude-native","reason":"clear","cwd":"private"}"#,
                true,
            ),
            (
                r#"{"hook_event_name":"SessionEnd","session_id":"claude-native","reason":"resume"}"#,
                false,
            ),
            (
                r#"{"hook_event_name":"SessionEnd","session_id":"claude-native","reason":"clear","agent_id":null}"#,
                false,
            ),
            (
                r#"{"hook_event_name":"SessionStart","session_id":"claude-native","reason":"clear"}"#,
                false,
            ),
        ];
        let cases = cases.chain(ends.into_iter().map(|(payload, valid)| {
            (
                "orkworks:harness-integration:v2:claude-code",
                "SessionEnd",
                payload,
                valid,
            )
        }));
        for (marker, event, payload, expected) in cases {
            let script_path = if event == "SessionEnd" {
                script_path.with_file_name("report-claude-clear-end.ps1")
            } else {
                script_path.clone()
            };
            let mut child = Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&wrapper)
                .env("ORKWORKS_REPORTER_SCRIPT", &script_path)
                .env("ORKWORKS_REQUEST_CAPTURE", &capture)
                .env("ORKWORKS_TEST_MARKER", marker)
                .env("ORKWORKS_TEST_EVENT", event)
                .env("ORKWORKS_SESSION_ID", "test-session")
                .env("ORKWORKS_PORT", "1")
                .env("ORKWORKS_REPORT_TOKEN", "test-report-token")
                .env("ORKWORKS_PROMPT_HOOK_GENERATION", "test-generation")
                .stdin(Stdio::piped())
                .spawn()
                .expect("spawn PowerShell hook reporter");
            child
                .stdin
                .take()
                .unwrap()
                .write_all(payload.as_bytes())
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success(), "{output:?}");
            if event == "SessionEnd" && !expected {
                assert!(!capture.exists(), "{payload}");
                continue;
            }
            let requests = std::fs::read_to_string(&capture).unwrap();
            assert_eq!(requests.lines().count(), 1, "{payload}");
            let body: serde_json::Value = serde_json::from_str(&requests).unwrap();
            if event == "SessionEnd" {
                assert_eq!(
                    body,
                    serde_json::json!({"source":"claude_clear_end","harnessSessionId":"claude-native","confidence":0.98,"promptHookGeneration":"test-generation"})
                );
                std::fs::remove_file(&capture).unwrap();
                continue;
            }
            assert!(body.get("harnessSessionId").is_some());
            assert_eq!(
                body.get("sessionStartSource"),
                expected.then_some(&serde_json::json!("clear")),
                "{payload}"
            );
            assert_eq!(
                body.get("sessionStartEvent"),
                expected.then_some(&serde_json::json!("SessionStart")),
                "{payload}"
            );
            std::fs::remove_file(&capture).unwrap();
        }
    }

    #[test]
    fn report_harness_event_ps1_bounds_every_request_with_a_timeout() {
        let script = include_str!("../../../scripts/report-harness-event.ps1");
        let timeout_count = script.matches("-TimeoutSec").count();
        assert_eq!(
            timeout_count, 7,
            "every possible Invoke-RestMethod call (Codex attention, prompt attention, harness-session, \
             plan-path, rate-limits, Antigravity identity and attention) must cap its own runtime so a stuck orkworksd cannot \
             hang the harness's own hook mechanism"
        );
    }

    #[test]
    fn report_harness_event_ps1_parses_the_marker_parameter() {
        let script = include_str!("../../../scripts/report-harness-event.ps1");
        // The Rust side invokes this with a literal `-Marker <value>` flag
        // (see reporter_invocation_for_platform's WindowsPowerShell arm),
        // which PowerShell's CmdletBinding param() block binds to `$Marker`
        // without that dash ever appearing in the script source itself —
        // so assert on the param declaration, the literal counterpart of
        // the .sh version's `--marker` string match.
        assert!(script.contains("[string]$Marker"));
    }

    #[test]
    fn report_harness_event_ps1_uses_exact_case_for_redacted_payload_fields() {
        let script = include_str!("../../../scripts/report-harness-event.ps1");
        assert!(script.contains("$property.Name -ceq $Name"));
        assert!(script.contains("return $property;"));
        assert!(script.contains("$property = Get-ExactJsonPropertyValue $data $key"));
        assert!(script.contains("$property = Get-ExactJsonPropertyValue $old.payloadScalars $key"));
        assert!(script.contains("$value = $property.Value"));
        assert!(!script.contains("$value = if ($null -ne $property)"));
        assert!(!script.contains("return $property.Value"));
        assert!(script.contains("-cin $safeCodexPayloadKeys"));
        assert!(
            script.contains("$Event -in @(\"PreToolUse\", \"PermissionRequest\", \"PostToolUse\")")
        );
        assert!(script.contains("$Event -in @(\"PreToolUse\", \"PostToolUse\")"));
        assert!(script.contains(
            "$old.event -notin @(\"PreToolUse\", \"PermissionRequest\", \"PostToolUse\")"
        ));
        assert!(!script.contains("$_ -in $safeCodexPayloadKeys"));
        assert!(!script.contains("$value = $data.$key"));
        assert!(!script.contains("$value = $old.payloadScalars.$key"));
        assert!(script.contains("Always append a current event"));
        assert!(script.contains(
            "$harnessSessionPostKind = if ($reportSpooled) { \"enqueued\" } else { \"posted\" }"
        ));
        assert!(script.contains("codexPayloadCapture = @($captures)"));
        assert!(script.contains("Select-Object -Last 16"));
        let create_temp = script
            .find("[System.IO.File]::Open($temporaryDiagnostic")
            .unwrap();
        let secure_temp = script
            .find("Set-PrivateDiagnosticAcl $temporaryDiagnostic")
            .unwrap();
        let write_temp = script
            .find("[System.IO.File]::WriteAllText($temporaryDiagnostic")
            .unwrap();
        assert!(create_temp < secure_temp && secure_temp < write_temp);
    }

    // Every prior test above (and the .sh equivalents) reads asset content
    // via a synthetic ReporterAssetResolver pointed at a throwaway tempdir,
    // never the real crates/orkworksd/scripts/ directory a handler's
    // reconcile step actually copies from in production. That's exactly why
    // this issue (copilot.rs needing report-harness-event.ps1, which never
    // existed) shipped with zero CI signal: nothing asserted that every
    // reporter asset any handler could reference is really present on disk.
    // Both known asset names are enumerated by ReporterPlatform — a bare
    // existence check on both closes the gap for every current and future
    // handler without needing per-handler knowledge of which asset(s) it
    // reconciles.
    #[test]
    fn every_reporter_asset_exists_in_the_real_scripts_directory() {
        let scripts_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
        for platform in [ReporterPlatform::Posix, ReporterPlatform::WindowsPowerShell] {
            let path = scripts_dir.join(platform.asset_name());
            assert!(
                path.is_file(),
                "{platform:?} reporter asset missing from the real scripts/ directory: {}",
                path.display()
            );
        }
    }

    struct Case {
        name: &'static str,
        binding: IntegrationBinding,
        target: &'static str,
    }

    fn json_cases() -> [Case; 5] {
        [
            Case {
                name: "antigravity",
                binding: IntegrationBinding::Antigravity,
                target: ".agents/hooks.json",
            },
            Case {
                name: "claude",
                binding: IntegrationBinding::Claude,
                target: ".claude/settings.local.json",
            },
            Case {
                name: "gemini",
                binding: IntegrationBinding::Gemini,
                target: ".gemini/settings.json",
            },
            Case {
                name: "copilot",
                binding: IntegrationBinding::Copilot,
                target: ".github/copilot/settings.local.json",
            },
            Case {
                name: "codex",
                binding: IntegrationBinding::Codex,
                target: ".codex/hooks.json",
            },
        ]
    }

    async fn isolated_integration_fixture_home(test: &str) -> Option<PathBuf> {
        let exact = format!("harness::integrations::tests::{test}");
        crate::test_support::isolated_git_fixture::home(
            &exact,
            "orkworks-integration-fixture-",
            "integrations/mod.rs",
        )
        .await
    }

    #[tokio::test]
    async fn json_handler_conformance_matrix_preserves_unrelated_configuration() {
        let Some(home) = isolated_integration_fixture_home(
            "json_handler_conformance_matrix_preserves_unrelated_configuration",
        )
        .await
        else {
            return;
        };
        for case in json_cases() {
            let workspace = tempfile::tempdir_in(&home).unwrap();
            git2::Repository::init(workspace.path()).unwrap();
            fs::write(
                workspace.path().join(".gitignore"),
                format!("{}\n", case.target),
            )
            .unwrap();
            let target = workspace.path().join(case.target);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(&target, r#"{"unrelated":{"keep":true}}"#).unwrap();
            let assets = tempfile::tempdir_in(&home).unwrap();
            fs::write(
                assets.path().join("session-metadata.py"),
                include_str!("../../../scripts/session-metadata.py"),
            )
            .unwrap();
            fs::write(
                assets.path().join(ReporterPlatform::Posix.asset_name()),
                "#!/bin/sh\n",
            )
            .unwrap();
            fs::write(
                assets
                    .path()
                    .join(ReporterPlatform::WindowsPowerShell.asset_name()),
                "# noop\n",
            )
            .unwrap();
            // Reset the isolated child's stable reporter directory between
            // matrix cases so each handler runs against a fresh home tree while
            // Codex's portable POSIX reporter path still resolves under HOME.
            let stable_dir = home.join(".orkworks").join("hook-scripts");
            if stable_dir.exists() {
                fs::remove_dir_all(&stable_dir).unwrap();
            }
            let reporter = ReporterAssetResolver {
                source_dir: assets.path().to_path_buf(),
                stable_dir,
            };
            let context = IntegrationContext {
                workspace: workspace.path(),
                workspace_metadata: None,
                orkworks_root: &home,
                enabled: true,
                detected_tool: None,
                reporter_assets: &reporter,
            };

            let absent = handler(&case.binding).status(&context).unwrap();
            assert_eq!(
                absent.registration,
                IntegrationRegistration::Absent,
                "{} absent",
                case.name
            );
            let first = handler(&case.binding).install(&context).unwrap();
            let second = handler(&case.binding).install(&context).unwrap();
            assert_eq!(
                first.registration,
                IntegrationRegistration::Installed,
                "{} install",
                case.name
            );
            assert_eq!(
                second.registration,
                IntegrationRegistration::Installed,
                "{} repeated install",
                case.name
            );
            let persisted: Value = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
            assert_eq!(
                persisted["unrelated"]["keep"], true,
                "{} preservation",
                case.name
            );
            let removed = handler(&case.binding).uninstall(&context).unwrap();
            let removed_again = handler(&case.binding).uninstall(&context).unwrap();
            assert_eq!(
                removed.registration,
                IntegrationRegistration::Absent,
                "{} uninstall",
                case.name
            );
            assert_eq!(
                removed_again.registration,
                IntegrationRegistration::Absent,
                "{} repeated uninstall",
                case.name
            );
            let persisted: Value = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
            assert_eq!(
                persisted["unrelated"]["keep"], true,
                "{} round trip",
                case.name
            );
        }
    }

    /// A throwaway workspace, reporter assets, and fake `$HOME` for the
    /// Antigravity handler, whose commands are `$HOME`-relative like Codex's.
    struct AntigravityFixture {
        workspace: tempfile::TempDir,
        stable: tempfile::TempDir,
        reporter: ReporterAssetResolver,
        _assets: tempfile::TempDir,
    }

    impl AntigravityFixture {
        fn new(isolated_home: &Path, tracked: bool) -> Self {
            let workspace = tempfile::tempdir_in(isolated_home).unwrap();
            let repo = git2::Repository::init(workspace.path()).unwrap();
            let empty_excludes = workspace.path().join("empty-global-excludes");
            fs::write(&empty_excludes, "").unwrap();
            repo.config()
                .unwrap()
                .set_str("core.excludesFile", empty_excludes.to_str().unwrap())
                .unwrap();
            if tracked {
                fs::create_dir(workspace.path().join(".agents")).unwrap();
                fs::write(workspace.path().join(".agents/hooks.json"), "{}").unwrap();
                let mut index = repo.index().unwrap();
                index.add_path(Path::new(".agents/hooks.json")).unwrap();
                index.write().unwrap();
            }
            let assets = tempfile::tempdir_in(isolated_home).unwrap();
            fs::write(
                assets.path().join(ReporterPlatform::Posix.asset_name()),
                "#!/bin/sh\n",
            )
            .unwrap();
            fs::write(
                assets
                    .path()
                    .join(ReporterPlatform::WindowsPowerShell.asset_name()),
                "# noop\n",
            )
            .unwrap();
            let stable = tempfile::tempdir_in(isolated_home).unwrap();
            // Exact child: this is its only test, so HOME is not shared.
            std::env::set_var("HOME", stable.path());
            let reporter = ReporterAssetResolver {
                source_dir: assets.path().to_path_buf(),
                stable_dir: stable.path().join(".orkworks").join("hook-scripts"),
            };
            Self {
                workspace,
                stable,
                reporter,
                _assets: assets,
            }
        }

        fn context(&self) -> IntegrationContext<'_> {
            IntegrationContext {
                workspace: self.workspace.path(),
                workspace_metadata: None,
                orkworks_root: self.stable.path(),
                enabled: true,
                detected_tool: None,
                reporter_assets: &self.reporter,
            }
        }

        fn target(&self) -> PathBuf {
            self.workspace.path().join(".agents/hooks.json")
        }

        fn document(&self) -> Value {
            serde_json::from_slice(&fs::read(self.target()).unwrap()).unwrap()
        }

        fn write_document(&self, document: &Value) {
            fs::create_dir_all(self.target().parent().unwrap()).unwrap();
            fs::write(self.target(), serde_json::to_vec(document).unwrap()).unwrap();
        }
    }

    // Antigravity's `.agents/hooks.json` maps a hook *name* to a definition
    // holding event arrays; there is no shared top-level `hooks` object, so
    // OrkWorks owns exactly one named definition. PreToolUse is deliberately
    // not installed: its hook output carries a permission `decision`, and an
    // observer must never take part in permissions. A turn spans several
    // PreInvocation calls and ends at one fully idle Stop.
    #[cfg(unix)]
    #[tokio::test]
    async fn antigravity_installs_one_owned_definition_for_session_and_turn_events() {
        let Some(home) = isolated_integration_fixture_home(
            "antigravity_installs_one_owned_definition_for_session_and_turn_events",
        )
        .await
        else {
            return;
        };
        let fixture = AntigravityFixture::new(&home, true);
        fixture.write_document(&json!({"team-formatter": {"PostToolUse": [{"matcher": "write", "hooks": [{"command": "fmt"}]}]}}));
        let handler = handler(&IntegrationBinding::Antigravity);
        let status = handler.install(&fixture.context()).unwrap();
        assert_eq!(status.registration, IntegrationRegistration::Installed);
        assert_eq!(
            handler.install(&fixture.context()).unwrap().registration,
            IntegrationRegistration::Installed
        );

        let document = fixture.document();
        assert_eq!(
            document["team-formatter"]["PostToolUse"][0]["hooks"][0]["command"],
            "fmt"
        );
        let owned = document["orkworks-harness-integration"]
            .as_object()
            .unwrap();
        let mut events: Vec<_> = owned.keys().map(String::as_str).collect();
        events.sort_unstable();
        assert_eq!(events, ["PreInvocation", "SessionStart", "Stop"]);
        for event in events {
            let handlers = owned[event].as_array().unwrap();
            assert_eq!(handlers.len(), 1, "{event} has exactly one owned handler");
            assert_eq!(handlers[0]["type"], "command");
            let command = handlers[0]["command"].as_str().unwrap();
            assert!(
                command.contains("--marker 'orkworks:harness-integration:v2:antigravity'"),
                "{command}"
            );
            assert!(command.contains(&format!("--event '{event}'")), "{command}");
            assert!(
                command.contains("$HOME"),
                "tracked files must stay machine-independent: {command}"
            );
            assert!(
                !command.contains(fixture.stable.path().to_str().unwrap()),
                "{command}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn antigravity_uninstall_removes_only_the_owned_definition() {
        let Some(home) = isolated_integration_fixture_home(
            "antigravity_uninstall_removes_only_the_owned_definition",
        )
        .await
        else {
            return;
        };
        let fixture = AntigravityFixture::new(&home, true);
        fixture.write_document(&json!({"team-formatter": {"Stop": [{"command": "notify"}]}}));
        let handler = handler(&IntegrationBinding::Antigravity);
        handler.install(&fixture.context()).unwrap();
        let removed = handler.uninstall(&fixture.context()).unwrap();
        assert_eq!(removed.registration, IntegrationRegistration::Absent);
        assert_eq!(
            fixture.document(),
            json!({"team-formatter": {"Stop": [{"command": "notify"}]}})
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn antigravity_reports_edited_commands_as_drift_and_repairs_them() {
        let Some(home) = isolated_integration_fixture_home(
            "antigravity_reports_edited_commands_as_drift_and_repairs_them",
        )
        .await
        else {
            return;
        };
        let fixture = AntigravityFixture::new(&home, true);
        let handler = handler(&IntegrationBinding::Antigravity);
        handler.install(&fixture.context()).unwrap();
        let mut document = fixture.document();
        document["orkworks-harness-integration"]["Stop"][0]["command"] = json!(
            "echo edited --marker 'orkworks:harness-integration:v2:antigravity' --event 'Stop'"
        );
        fixture.write_document(&document);
        assert_eq!(
            handler.status(&fixture.context()).unwrap().registration,
            IntegrationRegistration::Drifted
        );
        assert_eq!(
            handler.install(&fixture.context()).unwrap().registration,
            IntegrationRegistration::Installed
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn antigravity_refuses_ambiguous_ownership_without_changing_the_file() {
        let Some(home) = isolated_integration_fixture_home(
            "antigravity_refuses_ambiguous_ownership_without_changing_the_file",
        )
        .await
        else {
            return;
        };
        let handler = handler(&IntegrationBinding::Antigravity);
        let foreign_marker =
            "echo x --marker 'orkworks:harness-integration:v2:other' --event 'Stop'";
        for document in [
            json!({"orkworks-harness-integration": {"Stop": [{"command": foreign_marker}]}}),
            json!({"orkworks-harness-integration": {"Stop": [{"command": "./user-owned.sh"}]}}),
        ] {
            let fixture = AntigravityFixture::new(&home, true);
            fixture.write_document(&document);
            let before = fs::read(fixture.target()).unwrap();
            assert!(matches!(
                handler.install(&fixture.context()),
                Err(IntegrationError::OwnershipAmbiguous)
            ));
            assert_eq!(fs::read(fixture.target()).unwrap(), before);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn antigravity_rejects_untracked_unignored_and_malformed_hook_files() {
        let Some(home) = isolated_integration_fixture_home(
            "antigravity_rejects_untracked_unignored_and_malformed_hook_files",
        )
        .await
        else {
            return;
        };
        let handler = handler(&IntegrationBinding::Antigravity);
        // Each fixture repoints HOME, so only one may live at a time.
        {
            let fixture = AntigravityFixture::new(&home, false);
            fs::create_dir(fixture.workspace.path().join(".agents")).unwrap();
            fs::write(fixture.target(), "{}").unwrap();
            assert_eq!(
                handler.status(&fixture.context()).unwrap().registration,
                IntegrationRegistration::Error
            );
        }

        let fixture = AntigravityFixture::new(&home, true);
        fixture.write_document(&json!({"orkworks-harness-integration": {"Stop": "not-an-array"}}));
        assert!(matches!(
            handler.install(&fixture.context()),
            Err(IntegrationError::InvalidConfig(_))
        ));
    }

    #[tokio::test]
    async fn codex_confirmation_claims_the_attention_hook_warning() {
        let Some(home) = isolated_integration_fixture_home(
            "codex_confirmation_claims_the_attention_hook_warning",
        )
        .await
        else {
            return;
        };
        // Codex now installs deterministic turn hooks in addition to its
        // SessionStart identity hook, so its confirmation must disclose that
        // executable hook code is being installed just like the other
        // notification integrations.
        let workspace = tempfile::tempdir_in(&home).unwrap();
        let repo = git2::Repository::init(workspace.path()).unwrap();
        // Same guard as error_status_surfaces_the_specific_integration_error_message
        // above: libgit2 consults the real machine's global excludes file
        // regardless of HOME, so a developer machine with a personal
        // **/.claude/settings.local.json exclude rule would silently route
        // Claude's status() through the non-error path for the wrong
        // reason (or vice versa in a clean CI environment) unless pinned.
        let empty_excludes = workspace.path().join("empty-global-excludes");
        fs::write(&empty_excludes, "").unwrap();
        repo.config()
            .unwrap()
            .set_str("core.excludesFile", empty_excludes.to_str().unwrap())
            .unwrap();
        fs::write(
            workspace.path().join(".gitignore"),
            ".codex/hooks.json\n.claude/settings.local.json\n",
        )
        .unwrap();
        let assets = tempfile::tempdir_in(&home).unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        fs::write(
            assets.path().join(ReporterPlatform::Posix.asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        fs::write(
            assets
                .path()
                .join(ReporterPlatform::WindowsPowerShell.asset_name()),
            "# noop\n",
        )
        .unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: home.join(".orkworks").join("hook-scripts"),
        };
        let context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: &home,
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter,
        };

        let codex_status = handler(&IntegrationBinding::Codex)
            .status(&context)
            .unwrap();
        let codex_confirmation = codex_status.confirmation.expect("codex confirmation");
        assert!(codex_confirmation.executable_code_warning);

        let claude_status = handler(&IntegrationBinding::Claude)
            .status(&context)
            .unwrap();
        let claude_confirmation = claude_status.confirmation.expect("claude confirmation");
        assert!(claude_confirmation.executable_code_warning);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_activation_becomes_active_only_after_matching_hook_observation() {
        let Some(home) = isolated_integration_fixture_home(
            "codex_activation_becomes_active_only_after_matching_hook_observation",
        )
        .await
        else {
            return;
        };
        let workspace = tempfile::tempdir_in(&home).unwrap();
        let repo = git2::Repository::init(workspace.path()).unwrap();
        fs::write(workspace.path().join(".gitignore"), ".codex/hooks.json\n").unwrap();
        let empty_excludes = workspace.path().join("empty-global-excludes");
        fs::write(&empty_excludes, "").unwrap();
        repo.config()
            .unwrap()
            .set_str("core.excludesFile", empty_excludes.to_str().unwrap())
            .unwrap();
        fs::create_dir(workspace.path().join(".codex")).unwrap();
        fs::write(workspace.path().join(".codex/hooks.json"), "{}").unwrap();

        let assets = tempfile::tempdir_in(&home).unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        fs::write(
            assets.path().join(ReporterPlatform::Posix.asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: home.join(".orkworks/hook-scripts"),
        };
        let metadata_root = home.join("metadata");
        let store = MetadataStore::new(&metadata_root);
        let detected = DetectedTool {
            executable: home.join("codex"),
            version: Some("0.150.1".into()),
            compatible: true,
        };
        let context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: Some(store.integration_metadata()),
            orkworks_root: &home,
            enabled: true,
            detected_tool: Some(&detected),
            reporter_assets: &reporter,
        };

        handler(&IntegrationBinding::Codex)
            .install(&context)
            .unwrap();
        assert_eq!(
            handler(&IntegrationBinding::Codex)
                .status(&context)
                .unwrap()
                .activation,
            IntegrationActivation::NeedsTrust
        );
        store.write_codex_hook_observation(&crate::metadata::CodexHookObservation {
            fingerprint: crate::harness::integrations::codex::hook_fingerprint(
                &home.join(".orkworks/hook-scripts/report-harness-event.sh"),
            )
            .unwrap(),
            observed_at: "2026-08-27T12:00:00Z".into(),
        });
        assert_eq!(
            handler(&IntegrationBinding::Codex)
                .status(&context)
                .unwrap()
                .activation,
            IntegrationActivation::Active
        );
        fs::remove_file(workspace.path().join(".codex/hooks.json")).unwrap();
        handler(&IntegrationBinding::Codex)
            .install(&context)
            .unwrap();
        assert_eq!(
            handler(&IntegrationBinding::Codex)
                .status(&context)
                .unwrap()
                .activation,
            IntegrationActivation::NeedsTrust
        );
        assert_eq!(store.read_codex_hook_observation(), None);
        handler(&IntegrationBinding::Codex)
            .uninstall(&context)
            .unwrap();
        assert_eq!(store.read_codex_hook_observation(), None);
    }

    // Codex only accepts a tracked target on POSIX (ADR 0036) — on Windows
    // load() keeps the standard, stricter safety check, so these four
    // tracked-file tests would fail there. PR CI is ubuntu-latest only
    // today, but gate for correctness rather than relying on that.
    #[cfg(unix)]
    #[tokio::test]
    async fn codex_install_succeeds_against_a_git_tracked_hooks_json() {
        let Some(home) = isolated_integration_fixture_home(
            "codex_install_succeeds_against_a_git_tracked_hooks_json",
        )
        .await
        else {
            return;
        };
        let workspace = tempfile::tempdir_in(&home).unwrap();
        let repo = git2::Repository::init(workspace.path()).unwrap();
        fs::create_dir(workspace.path().join(".codex")).unwrap();
        fs::write(workspace.path().join(".codex/hooks.json"), "{}").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(".codex/hooks.json")).unwrap();
        index.write().unwrap();

        let assets = tempfile::tempdir_in(&home).unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        fs::write(
            assets.path().join(ReporterPlatform::Posix.asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: home.join(".orkworks").join("hook-scripts"),
        };
        let context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: &home,
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter,
        };

        let status = handler(&IntegrationBinding::Codex).install(&context);

        assert_eq!(
            status.unwrap().registration,
            IntegrationRegistration::Installed
        );
    }

    #[tokio::test]
    async fn codex_install_still_refuses_an_untracked_unignored_hooks_json() {
        let Some(home) = isolated_integration_fixture_home(
            "codex_install_still_refuses_an_untracked_unignored_hooks_json",
        )
        .await
        else {
            return;
        };
        let workspace = tempfile::tempdir_in(&home).unwrap();
        git2::Repository::init(workspace.path()).unwrap();
        fs::create_dir(workspace.path().join(".codex")).unwrap();
        // No .gitignore entry and nothing added to the index: untracked and
        // unignored — the relaxation must not widen this case.

        let assets = tempfile::tempdir_in(&home).unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        fs::write(
            assets.path().join(ReporterPlatform::Posix.asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        fs::write(
            assets
                .path()
                .join(ReporterPlatform::WindowsPowerShell.asset_name()),
            "# noop\n",
        )
        .unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: home.join(".orkworks").join("hook-scripts"),
        };
        let context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: &home,
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter,
        };

        let status = handler(&IntegrationBinding::Codex)
            .status(&context)
            .unwrap();

        assert_eq!(status.registration, IntegrationRegistration::Error);
        assert_eq!(status.diagnostics[0].code, "not_ignored_target");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_install_produces_byte_identical_content_regardless_of_which_machine_installed_it(
    ) {
        let Some(home) = isolated_integration_fixture_home(
            "codex_install_produces_byte_identical_content_regardless_of_which_machine_installed_it",
        )
        .await
        else {
            return;
        };
        fn install_from_home(home_dir: &Path) -> Vec<u8> {
            let workspace = tempfile::tempdir().unwrap();
            let repo = git2::Repository::init(workspace.path()).unwrap();
            fs::create_dir(workspace.path().join(".codex")).unwrap();
            fs::write(workspace.path().join(".codex/hooks.json"), "{}").unwrap();
            let mut index = repo.index().unwrap();
            index.add_path(Path::new(".codex/hooks.json")).unwrap();
            index.write().unwrap();

            // Exact child: this is its only test, so HOME is not shared.
            std::env::set_var("HOME", home_dir);
            let assets = tempfile::tempdir().unwrap();
            fs::write(
                assets.path().join("session-metadata.py"),
                include_str!("../../../scripts/session-metadata.py"),
            )
            .unwrap();
            fs::write(
                assets.path().join(ReporterPlatform::Posix.asset_name()),
                "#!/bin/sh\n",
            )
            .unwrap();
            let reporter = ReporterAssetResolver {
                source_dir: assets.path().to_path_buf(),
                stable_dir: home_dir.join(".orkworks").join("hook-scripts"),
            };
            let context = IntegrationContext {
                workspace: workspace.path(),
                workspace_metadata: None,
                orkworks_root: home_dir,
                enabled: true,
                detected_tool: None,
                reporter_assets: &reporter,
            };
            handler(&IntegrationBinding::Codex)
                .install(&context)
                .unwrap();
            fs::read(workspace.path().join(".codex/hooks.json")).unwrap()
        }

        let alice = tempfile::tempdir_in(&home).unwrap();
        let bob = tempfile::tempdir_in(&home).unwrap();

        let alice_bytes = install_from_home(alice.path());
        let bob_bytes = install_from_home(bob.path());

        assert_eq!(
            alice_bytes, bob_bytes,
            "installed hook content must not depend on the installing machine's home directory"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_install_reconciles_the_local_reporter_script_for_a_teammates_pulled_fragment() {
        let Some(home) = isolated_integration_fixture_home(
            "codex_install_reconciles_the_local_reporter_script_for_a_teammates_pulled_fragment",
        )
        .await
        else {
            return;
        };
        // Simulates a teammate pulling a tracked .codex/hooks.json that
        // already carries Alice's committed, byte-identical OrkWorks
        // fragment — Bob's machine has never reconciled its own copy of
        // the reporter script. probe()/status() must not silently claim
        // Installed for a hook that can't actually run here; install()
        // must actually reconcile the missing script rather than
        // early-returning on a false "already Installed".
        let workspace = tempfile::tempdir_in(&home).unwrap();
        let repo = git2::Repository::init(workspace.path()).unwrap();
        fs::create_dir(workspace.path().join(".codex")).unwrap();
        // Alice installs while the file is still untracked-and-ignored (the
        // ordinary solo-user path); it's tracked afterward to simulate
        // someone committing it despite the ignore rule, matching this
        // repo's own real .codex/.gitignore whitelist pattern.
        fs::write(workspace.path().join(".gitignore"), ".codex/hooks.json\n").unwrap();

        let alice_home = tempfile::tempdir_in(&home).unwrap();
        let alice_assets = tempfile::tempdir_in(&home).unwrap();
        fs::write(
            alice_assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        fs::write(
            alice_assets
                .path()
                .join(ReporterPlatform::Posix.asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        {
            // Exact child: this is its only test, so HOME is not shared.
            std::env::set_var("HOME", alice_home.path());
            let reporter = ReporterAssetResolver {
                source_dir: alice_assets.path().to_path_buf(),
                stable_dir: alice_home.path().join(".orkworks").join("hook-scripts"),
            };
            let context = IntegrationContext {
                workspace: workspace.path(),
                workspace_metadata: None,
                orkworks_root: alice_home.path(),
                enabled: true,
                detected_tool: None,
                reporter_assets: &reporter,
            };
            handler(&IntegrationBinding::Codex)
                .install(&context)
                .unwrap();
        }
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(".codex/hooks.json")).unwrap();
        index.write().unwrap();

        // Bob: a different home directory that has never run install/
        // reconcile for Codex, opening the same (now-tracked) workspace.
        let bob_home = tempfile::tempdir_in(&home).unwrap();
        // Exact child: this is its only test, so HOME is not shared.
        std::env::set_var("HOME", bob_home.path());
        let bob_assets = tempfile::tempdir_in(&home).unwrap();
        fs::write(
            bob_assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        fs::write(
            bob_assets.path().join(ReporterPlatform::Posix.asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        let bob_reporter = ReporterAssetResolver {
            source_dir: bob_assets.path().to_path_buf(),
            stable_dir: bob_home.path().join(".orkworks").join("hook-scripts"),
        };
        let bob_context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: bob_home.path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &bob_reporter,
        };
        let bob_reporter_script = bob_home
            .path()
            .join(".orkworks")
            .join("hook-scripts")
            .join(ReporterPlatform::Posix.asset_name());
        assert!(
            !bob_reporter_script.exists(),
            "precondition: Bob's machine has never reconciled the reporter script"
        );

        let status_before = handler(&IntegrationBinding::Codex)
            .status(&bob_context)
            .unwrap();
        assert_ne!(
            status_before.registration,
            IntegrationRegistration::Installed,
            "must not report Installed while Bob's own reporter script doesn't exist yet"
        );

        let status_after = handler(&IntegrationBinding::Codex)
            .install(&bob_context)
            .unwrap();
        assert_eq!(
            status_after.registration,
            IntegrationRegistration::Installed
        );
        assert!(
            bob_reporter_script.exists(),
            "install() must reconcile Bob's local reporter script copy"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_install_activates_alongside_pre_existing_tracked_apm_hook_groups() {
        let Some(home) = isolated_integration_fixture_home(
            "codex_install_activates_alongside_pre_existing_tracked_apm_hook_groups",
        )
        .await
        else {
            return;
        };
        let workspace = tempfile::tempdir_in(&home).unwrap();
        let repo = git2::Repository::init(workspace.path()).unwrap();
        fs::create_dir(workspace.path().join(".codex")).unwrap();
        // Shape mirrors this repo's real, APM-managed .codex/hooks.json:
        // Stop/sessionStart/userPromptSubmitted/SessionStart/UserPromptSubmit
        // groups tagged _apm_source: "ponytail", none touching OrkWorks'
        // marker. install() must add its own SessionStart group without
        // disturbing any of these.
        let existing = serde_json::json!({
            "hooks": {
                "Stop": [{
                    "hooks": [{
                        "type": "command",
                        "command": "ROOT=$(git rev-parse --show-toplevel 2>/dev/null || pwd); bash \"$ROOT/.codex/hooks/doc-check-stop.sh\""
                    }]
                }],
                "sessionStart": [{
                    "type": "command",
                    "bash": "node \".codex/hooks/ponytail/hooks/ponytail-activate.js\"",
                    "powershell": "node \".codex/hooks/ponytail/hooks/ponytail-activate.js\"",
                    "timeoutSec": 5,
                    "_apm_source": "ponytail"
                }],
                "userPromptSubmitted": [{
                    "type": "command",
                    "bash": "node \".codex/hooks/ponytail/hooks/ponytail-mode-tracker.js\"",
                    "powershell": "node \".codex/hooks/ponytail/hooks/ponytail-mode-tracker.js\"",
                    "timeoutSec": 5,
                    "_apm_source": "ponytail"
                }],
                "SessionStart": [{
                    "matcher": "startup|resume|clear|compact",
                    "hooks": [{
                        "type": "command",
                        "command": "command -v node >/dev/null 2>&1 && node \".codex/hooks/ponytail/hooks/ponytail-activate.js\" || exit 0",
                        "timeout": 5,
                        "statusMessage": "Loading ponytail mode..."
                    }],
                    "_apm_source": "ponytail"
                }],
                "UserPromptSubmit": [{
                    "hooks": [{
                        "type": "command",
                        "command": "command -v node >/dev/null 2>&1 && node \".codex/hooks/ponytail/hooks/ponytail-mode-tracker.js\" || exit 0",
                        "timeout": 5,
                        "statusMessage": "Tracking ponytail mode..."
                    }],
                    "_apm_source": "ponytail"
                }]
            }
        });
        fs::write(
            workspace.path().join(".codex/hooks.json"),
            serde_json::to_vec_pretty(&existing).unwrap(),
        )
        .unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(".codex/hooks.json")).unwrap();
        index.write().unwrap();

        let assets = tempfile::tempdir_in(&home).unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        fs::write(
            assets.path().join(ReporterPlatform::Posix.asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: home.join(".orkworks").join("hook-scripts"),
        };
        let context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: &home,
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter,
        };

        let status = handler(&IntegrationBinding::Codex).install(&context);
        let persisted: Value =
            serde_json::from_slice(&fs::read(workspace.path().join(".codex/hooks.json")).unwrap())
                .unwrap();

        assert_eq!(
            status.unwrap().registration,
            IntegrationRegistration::Installed
        );
        let hooks = persisted["hooks"].as_object().unwrap();
        assert!(hooks.contains_key("Stop"), "must preserve APM's Stop hook");
        assert!(
            hooks.contains_key("sessionStart"),
            "must preserve APM's lowercase sessionStart hook"
        );
        assert!(
            hooks.contains_key("userPromptSubmitted"),
            "must preserve APM's userPromptSubmitted hook"
        );
        assert!(
            hooks.contains_key("UserPromptSubmit"),
            "must preserve APM's UserPromptSubmit hook"
        );
        let session_start = hooks["SessionStart"].as_array().unwrap();
        assert_eq!(
            session_start.len(),
            2,
            "must add its own SessionStart group alongside APM's existing one, not replace it"
        );
    }

    #[test]
    fn error_status_surfaces_the_specific_integration_error_message() {
        // libgit2's ignore resolution consults the real machine's global
        // excludes file regardless of the HOME env var (it isn't resolved
        // the way `dirs::home_dir()` is elsewhere in this codebase). A
        // developer machine that happens to globally ignore one of these
        // paths (e.g. a personal `**/.claude/settings.local.json` rule)
        // would silently make that case pass for the wrong reason.
        // Override the test repo's own `core.excludesFile` to a guaranteed-
        // empty file so this test only ever sees the target's real
        // local-ignore state.
        for case in json_cases() {
            let workspace = tempfile::tempdir().unwrap();
            let repo = git2::Repository::init(workspace.path()).unwrap();
            let empty_excludes = workspace.path().join("empty-global-excludes");
            fs::write(&empty_excludes, "").unwrap();
            repo.config()
                .unwrap()
                .set_str("core.excludesFile", empty_excludes.to_str().unwrap())
                .unwrap();
            // Deliberately no .gitignore entry for `case.target`, so
            // `require_local_or_ignored_untracked` rejects it as not ignored.
            let assets = tempfile::tempdir().unwrap();
            fs::write(
                assets.path().join("session-metadata.py"),
                include_str!("../../../scripts/session-metadata.py"),
            )
            .unwrap();
            fs::write(
                assets.path().join(ReporterPlatform::Posix.asset_name()),
                "#!/bin/sh\n",
            )
            .unwrap();
            fs::write(
                assets
                    .path()
                    .join(ReporterPlatform::WindowsPowerShell.asset_name()),
                "# noop\n",
            )
            .unwrap();
            let stable = tempfile::tempdir().unwrap();
            let reporter = ReporterAssetResolver {
                source_dir: assets.path().to_path_buf(),
                stable_dir: stable.path().join("hook-scripts"),
            };
            let context = IntegrationContext {
                workspace: workspace.path(),
                workspace_metadata: None,
                orkworks_root: stable.path(),
                enabled: true,
                detected_tool: None,
                reporter_assets: &reporter,
            };

            let status = handler(&case.binding).status(&context).unwrap();
            assert_eq!(
                status.registration,
                IntegrationRegistration::Error,
                "{}",
                case.name
            );
            assert_eq!(
                status.diagnostics[0].message,
                "Integration configuration is not ignored by Git and will not be edited automatically.",
                "{}",
                case.name
            );
        }
    }

    #[test]
    fn malformed_ambiguous_and_uneligible_json_targets_are_never_mutated() {
        let case = Case {
            name: "claude",
            binding: IntegrationBinding::Claude,
            target: ".claude/settings.local.json",
        };
        let workspace = tempfile::tempdir().unwrap();
        git2::Repository::init(workspace.path()).unwrap();
        let target = workspace.path().join(case.target);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, "{}").unwrap();
        let assets = tempfile::tempdir().unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        fs::write(
            assets.path().join(ReporterPlatform::current().asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        let stable = tempfile::tempdir().unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: stable.path().join("hook-scripts"),
        };
        let context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: stable.path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter,
        };
        let empty_excludes = workspace.path().join("empty-excludes");
        fs::write(&empty_excludes, "").unwrap();
        git2::Repository::open(workspace.path())
            .unwrap()
            .config()
            .unwrap()
            .set_str("core.excludesfile", empty_excludes.to_str().unwrap())
            .unwrap();
        assert_eq!(
            handler(&case.binding).install(&context).unwrap_err().code(),
            "not_ignored_target"
        );

        fs::write(&target, "{bad json").unwrap();
        fs::write(
            workspace.path().join(".gitignore"),
            format!("{}\n", case.target),
        )
        .unwrap();
        let status = handler(&case.binding).status(&context).unwrap();
        assert_eq!(status.registration, IntegrationRegistration::Error);
        assert_eq!(fs::read_to_string(&target).unwrap(), "{bad json");
        assert_eq!(
            handler(&case.binding).install(&context).unwrap_err().code(),
            "invalid_config"
        );

        fs::write(&target, "{}").unwrap();
        let repository = git2::Repository::open(workspace.path()).unwrap();
        let mut index = repository.index().unwrap();
        index.add_path(Path::new(case.target)).unwrap();
        index.write().unwrap();
        assert_eq!(
            handler(&case.binding).install(&context).unwrap_err().code(),
            "tracked_target"
        );
        index.remove_path(Path::new(case.target)).unwrap();
        index.write().unwrap();

        fs::write(&target, r#"{"hooks":{"Notification":[{"hooks":[{"type":"command","args":["orkworks:harness-integration:v2:other"]}]}]}}"#).unwrap();
        assert_eq!(
            handler(&case.binding).install(&context).unwrap_err().code(),
            "ownership_ambiguous"
        );
        assert!(fs::read_to_string(&target).unwrap().contains("v2:other"));
    }

    #[test]
    fn copilot_uses_top_level_inline_hook_version_and_preserves_unrelated_settings() {
        let workspace = tempfile::tempdir().unwrap();
        git2::Repository::init(workspace.path()).unwrap();
        fs::write(
            workspace.path().join(".gitignore"),
            ".github/copilot/settings.local.json\n",
        )
        .unwrap();
        let target = workspace.path().join(".github/copilot/settings.local.json");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, r#"{"unrelated":{"keep":true}}"#).unwrap();
        let assets = tempfile::tempdir().unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        fs::write(
            assets.path().join(ReporterPlatform::Posix.asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        fs::write(
            assets
                .path()
                .join(ReporterPlatform::WindowsPowerShell.asset_name()),
            "# noop\n",
        )
        .unwrap();
        let stable = tempfile::tempdir().unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: stable.path().join("hook-scripts"),
        };
        let context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: stable.path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter,
        };
        handler(&IntegrationBinding::Copilot)
            .install(&context)
            .unwrap();
        let document: Value = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
        assert_eq!(document["version"], 1);
        assert!(document["hooks"].get("version").is_none());
        assert_eq!(document["unrelated"]["keep"], true);
        let hook = &document["hooks"]["notification"][0];
        assert!(hook["bash"]
            .as_str()
            .unwrap()
            .contains("--event 'notification'"));
        assert!(hook["powershell"]
            .as_str()
            .unwrap()
            .contains("-Event 'notification'"));
        let lifecycle = &document["hooks"]["sessionStart"][0];
        assert!(lifecycle["bash"]
            .as_str()
            .unwrap()
            .contains("--event 'sessionStart'"));
        assert!(lifecycle["powershell"]
            .as_str()
            .unwrap()
            .contains("-Event 'sessionStart'"));

        let turn = &document["hooks"]["userPromptSubmitted"][0];
        assert!(turn["bash"]
            .as_str()
            .unwrap()
            .contains("--event 'userPromptSubmitted'"));
        assert!(turn["powershell"]
            .as_str()
            .unwrap()
            .contains("-Event 'userPromptSubmitted'"));
        assert!(document["hooks"].get("agentStop").is_none());
        assert!(document["hooks"].get("postToolUse").is_none());

        fs::write(&target, r#"{"version":2,"unrelated":{"keep":true}}"#).unwrap();
        let before = fs::read_to_string(&target).unwrap();
        assert_eq!(
            handler(&IntegrationBinding::Copilot)
                .install(&context)
                .unwrap_err()
                .code(),
            "invalid_config"
        );
        assert_eq!(fs::read_to_string(target).unwrap(), before);
    }

    #[test]
    fn disabled_and_unknown_activation_remain_independent_axes() {
        let workspace = tempfile::tempdir().unwrap();
        git2::Repository::init(workspace.path()).unwrap();
        fs::write(
            workspace.path().join(".gitignore"),
            ".gemini/settings.json\n",
        )
        .unwrap();
        let assets = tempfile::tempdir().unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        let stable = tempfile::tempdir().unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: stable.path().join("hook-scripts"),
        };
        let context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: stable.path(),
            enabled: false,
            detected_tool: None,
            reporter_assets: &reporter,
        };
        let status = handler(&IntegrationBinding::Gemini)
            .status(&context)
            .unwrap();
        assert_eq!(status.registration, IntegrationRegistration::Absent);
        assert_eq!(
            status.activation,
            crate::harness::integration::IntegrationActivation::Disabled
        );
        let detected = crate::harness::integration::DetectedTool {
            executable: std::path::PathBuf::from("gemini"),
            version: Some("unsupported".into()),
            compatible: false,
        };
        let unsupported_context = IntegrationContext {
            enabled: true,
            detected_tool: Some(&detected),
            ..context
        };
        assert_eq!(
            handler(&IntegrationBinding::Gemini)
                .status(&unsupported_context)
                .unwrap()
                .registration,
            IntegrationRegistration::Absent
        );
        assert_eq!(
            handler(&IntegrationBinding::Gemini)
                .status(&unsupported_context)
                .unwrap()
                .activation,
            IntegrationActivation::Unknown
        );
    }

    #[test]
    fn resolved_generic_shell_status_is_explicitly_unsupported() {
        let workspace = tempfile::tempdir().unwrap();
        let assets = tempfile::tempdir().unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        let stable = tempfile::tempdir().unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: stable.path().join("hook-scripts"),
        };
        let context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: stable.path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter,
        };
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry =
            crate::harness::registry::resolve_document(&builtins, &Default::default()).unwrap();
        let status = registry
            .get("generic-shell")
            .unwrap()
            .integration_status(&context)
            .unwrap();
        assert_eq!(status.registration, IntegrationRegistration::Unsupported);
        assert_eq!(status.ownership, IntegrationOwnership::None);
    }

    #[test]
    fn aider_launch_persists_enablement_without_replacing_native_notifications() {
        let workspace = tempfile::tempdir().unwrap();
        let metadata = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(metadata.path());
        let assets = tempfile::tempdir().unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        fs::write(
            assets.path().join(ReporterPlatform::current().asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        let stable = tempfile::tempdir().unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: stable.path().join("hook-scripts"),
        };
        let context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: Some(store.integration_metadata()),
            orkworks_root: stable.path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter,
        };
        assert_eq!(
            handler(&IntegrationBinding::Aider)
                .install(&context)
                .unwrap()
                .registration,
            IntegrationRegistration::Installed
        );
        let preference: Value = serde_json::from_slice(
            &fs::read(metadata.path().join("integrations/aider.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(preference["version"], 1);
        assert_eq!(preference["enabled"], true);

        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry =
            crate::harness::registry::resolve_document(&builtins, &Default::default()).unwrap();
        let aider = registry.get("aider").unwrap();
        let path = reporter
            .stable_path(ReporterPlatform::current().asset_name())
            .unwrap();
        let mut command = aider.build_launch("/workspace", None);
        let original_args = command.args.clone();
        aider
            .augment_launch_for_integration(&mut command, true, Some(&path))
            .unwrap();
        aider
            .augment_launch_for_integration(&mut command, true, Some(&path))
            .unwrap();
        assert_eq!(
            command.args, original_args,
            "Aider owns its notification defaults"
        );
        assert_eq!(
            handler(&IntegrationBinding::Aider)
                .uninstall(&context)
                .unwrap()
                .ownership,
            IntegrationOwnership::None
        );
    }

    #[cfg(unix)]
    async fn portable_reporter_fixture_home(test: &str) -> Option<PathBuf> {
        let exact = format!("harness::integrations::tests::{test}");
        crate::test_support::isolated_git_fixture::home(
            &exact,
            "orkworks-portable-reporter-",
            "integrations/mod.rs",
        )
        .await
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn portable_reporter_path_rewrites_the_resolved_path_as_home_relative() {
        let Some(home) = portable_reporter_fixture_home(
            "portable_reporter_path_rewrites_the_resolved_path_as_home_relative",
        )
        .await
        else {
            return;
        };

        let reporter = home.join(".orkworks/hook-scripts/report-harness-event.sh");
        let result = portable_reporter_path(&reporter);

        assert_eq!(
            result.unwrap(),
            Path::new("$HOME/.orkworks/hook-scripts/report-harness-event.sh")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn portable_reporter_path_errors_when_reporter_is_not_under_home() {
        let Some(home) = portable_reporter_fixture_home(
            "portable_reporter_path_errors_when_reporter_is_not_under_home",
        )
        .await
        else {
            return;
        };

        let outside = tempfile::tempdir_in(home.parent().unwrap()).unwrap();
        let reporter = outside.path().join("report-harness-event.sh");
        let result = portable_reporter_path(&reporter);

        assert!(matches!(result, Err(IntegrationError::InvalidConfig(_))));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn portable_reporter_invocation_expands_home_and_actually_invokes_the_script() {
        use std::os::unix::fs::PermissionsExt;

        let Some(home) = portable_reporter_fixture_home(
            "portable_reporter_invocation_expands_home_and_actually_invokes_the_script",
        )
        .await
        else {
            return;
        };
        let script_dir = home.join(".orkworks").join("hook-scripts");
        fs::create_dir_all(&script_dir).unwrap();
        let script = script_dir.join("report-harness-event.sh");
        let marker_file = home.join("invoked");
        fs::write(&script, "#!/bin/sh\n: > \"$HOME/invoked\"\n").unwrap();
        let mut perms = fs::metadata(&script).unwrap().permissions();
        perms.set_mode(perms.mode() | 0o111);
        fs::set_permissions(&script, perms).unwrap();

        let invocation =
            portable_reporter_invocation(&script, "orkworks:harness-integration:v2:codex").unwrap();
        let status = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(&invocation.shell_command)
            .status()
            .expect("sh must be available to run the portable command");

        assert!(
            status.success(),
            "portable shell_command failed: {}",
            invocation.shell_command
        );
        assert!(marker_file.exists(), "reporter script was not invoked");
    }

    #[test]
    fn reporter_rendering_is_explicit_for_posix_and_powershell() {
        let posix = reporter_invocation_for_platform(
            ReporterPlatform::Posix,
            Path::new("/stable path/report-harness-event.sh"),
            "marker'value",
        );
        assert_eq!(posix.program, "/stable path/report-harness-event.sh");
        assert_eq!(posix.args, vec!["--marker", "marker'value"]);
        assert!(posix.shell_command.contains("'\\''"));

        let powershell = reporter_invocation_for_platform(
            ReporterPlatform::WindowsPowerShell,
            Path::new(r"C:\stable path\report-harness-event.ps1"),
            "marker'value",
        );
        assert_eq!(powershell.program, "powershell.exe");
        assert_eq!(powershell.args[0], "-NoProfile");
        assert!(powershell.args.contains(&"-File".into()));
        assert!(powershell.shell_command.contains("powershell.exe"));
        assert!(powershell.shell_command.contains("-File"));
        assert!(powershell.shell_command.contains("''"));
    }

    #[cfg(unix)]
    #[test]
    fn shell_quote_produces_syntactically_valid_shell_for_apostrophe_containing_paths() {
        // A real-world trigger: a home directory or workspace path containing
        // an apostrophe (e.g. "/Users/o'brien/..."), which shell_quote must
        // still embed as one syntactically valid, single shell token — this
        // is what feeds Copilot's `bash`/`powershell` hook fields and
        // Gemini's `command` field (copilot.rs, gemini.rs), both of which
        // execute `shell_command` through an actual shell.
        let invocation = reporter_invocation_for_platform(
            ReporterPlatform::Posix,
            Path::new("/Users/o'brien/.orkworks/hook-scripts/report-harness-event.sh"),
            "orkworks:harness-integration:v2:gemini",
        );

        let status = std::process::Command::new("sh")
            .arg("-n")
            .arg("-c")
            .arg(&invocation.shell_command)
            .status()
            .expect("sh must be available to validate shell syntax");
        assert!(
            status.success(),
            "shell_command is not valid shell syntax: {}",
            invocation.shell_command
        );
    }

    #[test]
    fn aider_fallback_preference_does_not_require_an_unused_reporter() {
        let workspace = tempfile::tempdir().unwrap();
        let metadata = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(metadata.path());
        let assets = tempfile::tempdir().unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        let stable = tempfile::tempdir().unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: stable.path().join("hook-scripts"),
        };
        let context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: Some(store.integration_metadata()),
            orkworks_root: stable.path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter,
        };
        assert_eq!(
            handler(&IntegrationBinding::Aider)
                .install(&context)
                .unwrap()
                .registration,
            IntegrationRegistration::Installed
        );
        assert!(metadata.path().join("integrations/aider.json").exists());
        assert!(!stable.path().join("hook-scripts").exists());
    }

    #[test]
    fn aider_refuses_malformed_preference_without_overwriting_it() {
        let workspace = tempfile::tempdir().unwrap();
        let metadata = tempfile::tempdir().unwrap();
        fs::create_dir_all(metadata.path().join("integrations")).unwrap();
        let preference = metadata.path().join("integrations/aider.json");
        fs::write(&preference, "{bad json").unwrap();
        let store = MetadataStore::new(metadata.path());
        let assets = tempfile::tempdir().unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        fs::write(
            assets.path().join(ReporterPlatform::current().asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        let stable = tempfile::tempdir().unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: stable.path().join("hook-scripts"),
        };
        let context = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: Some(store.integration_metadata()),
            orkworks_root: stable.path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter,
        };
        let status = handler(&IntegrationBinding::Aider)
            .status(&context)
            .unwrap();
        assert_eq!(status.registration, IntegrationRegistration::Error);
        assert!(status.confirmation.is_none());
        assert!(handler(&IntegrationBinding::Aider)
            .uninstall(&context)
            .is_err());
        assert_eq!(fs::read_to_string(preference).unwrap(), "{bad json");
    }

    #[test]
    fn aider_launch_preserves_user_notification_command_without_conflict() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry =
            crate::harness::registry::resolve_document(&builtins, &Default::default()).unwrap();
        let aider = registry.get("aider").unwrap();
        let mut command = aider.build_launch("/workspace", None);
        command
            .args
            .extend(["--notifications-command".into(), "user-command".into()]);
        let original_args = command.args.clone();
        aider
            .augment_launch_for_integration(
                &mut command,
                true,
                Some(Path::new("/stable/report-harness-event.sh")),
            )
            .unwrap();
        assert_eq!(command.args, original_args);
        assert_eq!(
            command
                .args
                .windows(2)
                .filter(|pair| pair[0] == "--notifications-command")
                .count(),
            1
        );
    }

    // ----- Plan-path mode (ADR 0038) ------------------------------------

    #[cfg(unix)]
    #[test]
    fn report_harness_event_forwards_plan_path_in_plan_path_mode() {
        let trace = run_report_harness_event_sh_trace_with_args(
            "orkworks:harness-integration:v2:claude-code",
            r#"{"session_id":"abc","cwd":"/tmp/ws","tool_input":{"file_path":"/tmp/ws/specs/plan.md"},"tool_name":"Write"}"#,
            &["--report-plan-path"],
        );
        // The cheap lexical whitelist must let bucketed Markdown through, and
        // the script must POST to the plan-path route — never to /attention.
        assert!(
            trace.contains("/sessions/test-session/plan-path"),
            "expected a /plan-path POST; trace:\n{trace}"
        );
        assert!(
            trace.contains(r#""planPath":"/tmp/ws/specs/plan.md""#),
            "expected the constructed JSON to embed tool_input.file_path; trace:\n{trace}"
        );
        assert!(
            !trace.contains("/sessions/test-session/attention"),
            "plan-path mode must not post the generic attention update; trace:\n{trace}"
        );
        assert!(
            !trace.contains("/sessions/test-session/harness-session"),
            "plan-path mode must not also relay the session-id capture; trace:\n{trace}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn report_harness_event_skips_plan_path_for_non_markdown_files() {
        // The cheap lexical whitelist at the reporter edge is not the
        // authority — the sidecar canonicalizes/rejects — but it must keep
        // unrelated Write/Edit calls from spamming the plan-path route.
        let trace = run_report_harness_event_sh_trace_with_args(
            "orkworks:harness-integration:v2:claude-code",
            r#"{"session_id":"abc","cwd":"/tmp/ws","tool_input":{"file_path":"/tmp/ws/src/main.rs"},"tool_name":"Write"}"#,
            &["--report-plan-path"],
        );
        assert!(
            !trace.contains("/sessions/test-session/plan-path"),
            "must not POST for a non-Markdown file; trace:\n{trace}"
        );
        assert!(
            !trace.contains("/sessions/test-session/attention"),
            "plan-path mode must not regress into an attention POST when it skips; trace:\n{trace}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn report_harness_event_skips_plan_path_for_markdown_outside_plan_roots() {
        // A Markdown file outside the recognized plan/spec roots (e.g. a
        // README under docs/) must also be cheaply filtered out.
        let trace = run_report_harness_event_sh_trace_with_args(
            "orkworks:harness-integration:v2:claude-code",
            r#"{"session_id":"abc","cwd":"/tmp/ws","tool_input":{"file_path":"/tmp/ws/docs/readme.md"},"tool_name":"Edit"}"#,
            &["--report-plan-path"],
        );
        assert!(
            !trace.contains("/sessions/test-session/plan-path"),
            "must not POST for a non-plan Markdown file; trace:\n{trace}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn report_harness_event_ps1_plan_path_mode_uses_native_paths_and_only_the_plan_route() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let temp = tempfile::tempdir().unwrap();
        let wrapper = temp.path().join("run-reporter.ps1");
        let script_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scripts/report-harness-event.ps1");
        fs::write(
            &wrapper,
            r#"function Invoke-RestMethod {
    param($Method, $Uri, $Headers, $ContentType, $Body, $TimeoutSec)
    $record = @{ method = [string]$Method; uri = [string]$Uri; body = [string]$Body } | ConvertTo-Json -Compress
    [IO.File]::AppendAllText($env:ORKWORKS_REQUEST_CAPTURE, $record + [Environment]::NewLine)
}
& $env:ORKWORKS_REPORTER_SCRIPT -Marker 'orkworks:harness-integration:v2:claude-code' -ReportPlanPath"#,
        )
        .unwrap();
        for (index, (path, tool, expect_post)) in [
            (r"C:\fixture\specs\plan.md", "Write", true),
            (r"C:\fixture\specs\main.rs", "Write", false),
            (r"C:\fixture\docs\readme.md", "Edit", false),
        ]
        .into_iter()
        .enumerate()
        {
            let capture = temp.path().join(format!("requests-{index}.jsonl"));
            let payload = serde_json::json!({
                "session_id": "abc",
                "cwd": r"C:\fixture",
                "tool_input": { "file_path": path },
                "tool_name": tool,
            });
            let mut child = Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&wrapper)
                .env("ORKWORKS_REPORTER_SCRIPT", &script_path)
                .env("ORKWORKS_REQUEST_CAPTURE", &capture)
                .env("ORKWORKS_SESSION_ID", "test-session")
                .env("ORKWORKS_PORT", "1")
                .env("ORKWORKS_REPORT_TOKEN", "test-report-token")
                .env_remove("ORKWORKS_CODEX_NATIVE_APPROVAL")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn PowerShell plan-path reporter");
            child
                .stdin
                .take()
                .unwrap()
                .write_all(payload.to_string().as_bytes())
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "PowerShell reporter failed for case {index}"
            );
            let trace = match fs::read_to_string(&capture) {
                Ok(trace) => trace,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => panic!("read fixture request capture: {error}"),
            };
            let requests: Vec<serde_json::Value> = trace
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            if expect_post {
                assert_eq!(requests.len(), 1, "exactly one plan-path request");
                assert_eq!(requests[0]["method"], "Post");
                assert_eq!(
                    requests[0]["uri"],
                    "http://127.0.0.1:1/sessions/test-session/plan-path"
                );
                let body: serde_json::Value =
                    serde_json::from_str(requests[0]["body"].as_str().unwrap()).unwrap();
                assert_eq!(body, serde_json::json!({"planPath": path}));
            } else {
                assert!(
                    requests.is_empty(),
                    "non-plan fixture must not post any request: case {index}"
                );
            }
        }
    }

    #[test]
    fn report_harness_event_ps1_parses_the_plan_path_flag() {
        // Alongside the .sh trace assertions, the PS1 script must declare the
        // counterpart `[switch]$ReportPlanPath` param so the install-time
        // `-ReportPlanPath` flag (emitted by `plan_path_invocation_for_platform`)
        // binds via PowerShell's CmdletBinding param() block without that
        // dash ever appearing in the script source itself (mirroring the
        // existing `[string]$Marker` / `-Marker` convention).
        let script = include_str!("../../../scripts/report-harness-event.ps1");
        assert!(
            script.contains("[switch]$ReportPlanPath"),
            "PS1 script must declare a -ReportPlanPath switch param so install-time flags bind; script:\n{script}"
        );
        assert!(
            script.contains("/plan-path"),
            "PS1 script must POST to the plan-path route in plan-path mode; script:\n{script}"
        );
    }

    #[test]
    fn report_harness_event_ps1_parses_the_rate_limits_flag() {
        let script = include_str!("../../../scripts/report-harness-event.ps1");
        assert!(
            script.contains("[switch]$ReportRateLimits"),
            "PS1 script must declare a -ReportRateLimits switch param so install-time flags bind"
        );
        assert!(
            script.contains("/rate-limits"),
            "PS1 script must POST to the rate-limits route in rate-limits mode"
        );
        assert!(
            script.contains("five_hour") && script.contains("seven_day"),
            "PS1 script must extract five_hour and seven_day rate-limit windows"
        );
    }

    #[tokio::test]
    async fn claude_integration_status_lists_plan_spec_reporting_in_coverage() {
        let Some(home) = isolated_integration_fixture_home(
            "claude_integration_status_lists_plan_spec_reporting_in_coverage",
        )
        .await
        else {
            return;
        };

        // ToolHookContract.reports_plan_path is consumed by base_status to
        // surface plan/spec reporting to the user-facing coverage summary.
        let workspace = tempfile::tempdir_in(&home).unwrap();
        git2::Repository::init(workspace.path()).unwrap();
        fs::write(
            workspace.path().join(".gitignore"),
            ".claude/settings.local.json\n",
        )
        .unwrap();
        fs::create_dir_all(workspace.path().join(".claude")).unwrap();
        fs::write(workspace.path().join(".claude/settings.local.json"), "{}").unwrap();
        let assets = tempfile::tempdir_in(&home).unwrap();
        fs::write(
            assets.path().join("session-metadata.py"),
            include_str!("../../../scripts/session-metadata.py"),
        )
        .unwrap();
        fs::write(
            assets.path().join(ReporterPlatform::Posix.asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        fs::write(
            assets
                .path()
                .join(ReporterPlatform::WindowsPowerShell.asset_name()),
            "# noop\n",
        )
        .unwrap();
        let reporter = ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: home.join(".orkworks/hook-scripts"),
        };
        let ctx = IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: &home,
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter,
        };
        let claude = handler(&IntegrationBinding::Claude).status(&ctx).unwrap();
        let confirmation = claude.confirmation.expect("claude confirmation present");
        assert!(
            confirmation
                .coverage_summary
                .contains("plan & spec reporting"),
            "expected plan & spec reporting in coverage summary; got: {coverage_summary:?}",
            coverage_summary = confirmation.coverage_summary
        );
    }
}
