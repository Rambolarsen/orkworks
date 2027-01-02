//! Login-preserving recommendation profiles, separate from interactive/Peon argv.
//! Optional integrations are disabled; administrator-managed policy remains
//! authoritative (ADR 0054). This is not a guarantee of zero CLI side effects.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use super::{ProviderDefinition, ProviderOperationError, ProviderOperationErrorCode};
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use serde_json::{json, Value};
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use std::{fs, io::Read, path::Path, process::Command};

#[cfg(test)]
mod response_constraints;
#[cfg(all(test, unix))]
mod transport_tests;

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[derive(Clone, Copy)]
enum Profile {
    Codex,
    Claude,
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn profile(definition: &ProviderDefinition) -> Option<Profile> {
    match super::native_inference::NativeProfile::from_provider_definition(definition) {
        Some(super::native_inference::NativeProfile::Codex) => Some(Profile::Codex),
        Some(super::native_inference::NativeProfile::Claude) => Some(Profile::Claude),
        Some(super::native_inference::NativeProfile::Ollama) | None => None,
    }
}

#[cfg(test)]
pub(super) fn supports(definition: &ProviderDefinition) -> bool {
    profile(definition).is_some()
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn invalid(message: &str) -> ProviderOperationError {
    ProviderOperationError {
        code: ProviderOperationErrorCode::Malformed,
        message: message.into(),
    }
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(super) struct PreparedInference {
    pub(super) command: Command,
    #[cfg(test)]
    pub(super) stdin: String,
    profile: Profile,
    // Own all temporary configuration until the process and pipe readers finish.
    _directory: tempfile::TempDir,
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn codex_auth_root_with(
    codex_home: Option<std::ffi::OsString>,
    user_home: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    codex_home
        .map(std::path::PathBuf::from)
        .or_else(|| user_home.map(|home| home.join(".codex")))
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn codex_auth_root() -> Option<std::path::PathBuf> {
    // On Windows `dirs::home_dir()` ignores `HOME`. Only an isolated test
    // child can supply a synthetic Codex home; other tests must never read
    // the real user's `~/.codex/config.toml` or ambient `CODEX_HOME`.
    #[cfg(test)]
    let (codex_home, user_home) =
        match crate::test_support::isolated_git_fixture::installation_home() {
            Some(home) => (None, Some(home.to_path_buf())),
            None if std::env::var_os("INFERENCE_FIXTURE_PROVIDER").is_some() => {
                (std::env::var_os("CODEX_HOME"), None)
            }
            None => (None, None),
        };
    #[cfg(not(test))]
    let (codex_home, user_home) = (std::env::var_os("CODEX_HOME"), dirs::home_dir());
    codex_auth_root_with(codex_home, user_home)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(super) fn prepare(
    definition: &ProviderDefinition,
    model: &str,
    effort: Option<&str>,
    prompt: String,
) -> Result<PreparedInference, ProviderOperationError> {
    let preferences = if matches!(profile(definition), Some(Profile::Codex)) {
        let auth_root = codex_auth_root()
            .ok_or_else(|| invalid("could not locate existing Codex configuration"))?;
        if !auth_root.is_absolute() {
            return Err(invalid("Codex authentication directory must be absolute"));
        }
        read_codex_login_preferences(&auth_root.join("config.toml"))?
    } else {
        Vec::new()
    };
    prepare_with_preferences(definition, model, effort, prompt, &preferences)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn prepare_for_discovery(
    definition: &ProviderDefinition,
    #[cfg(test)] use_fixture_preferences: bool,
) -> Result<PreparedInference, ProviderOperationError> {
    #[cfg(test)]
    if use_fixture_preferences {
        return prepare_with_preferences(definition, "default", None, String::new(), &[]);
    }
    prepare(definition, "default", None, String::new())
}

#[cfg(test)]
pub(super) fn prepare_with_response_shape(
    definition: &ProviderDefinition,
    model: &str,
    effort: Option<&str>,
    prompt: String,
    shape: Option<super::native_inference::NativeResponseShape>,
    use_fixture_preferences: bool,
) -> Result<PreparedInference, ProviderOperationError> {
    if use_fixture_preferences {
        // Fakes still use the native command builder, with no host login preferences.
        return prepare_with_preferences_and_shape(definition, model, effort, prompt, &[], shape);
    }
    apply_response_shape(prepare(definition, model, effort, prompt)?, shape)
}

#[cfg(test)]
fn apply_response_shape(
    mut invocation: PreparedInference,
    shape: Option<super::native_inference::NativeResponseShape>,
) -> Result<PreparedInference, ProviderOperationError> {
    if let Some(shape) = shape {
        if !matches!(invocation.profile, Profile::Codex) {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::UnsupportedCapability,
                message: "native response constraints require the Codex profile".into(),
            });
        }
        let path = response_constraints::write(shape, invocation._directory.path())?;
        invocation.command.arg("--output-schema").arg(path);
    }
    Ok(invocation)
}

pub(crate) fn valid_native_model(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 256
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._/:@+".contains(c))
}

#[cfg(test)]
pub(super) fn native_cli_failure_summary(
    provider: &str,
    stderr: &str,
    stdout: &str,
    executable_missing: bool,
) -> (ProviderOperationErrorCode, &'static str) {
    if executable_missing {
        return (
            ProviderOperationErrorCode::ProviderFailure,
            "CLI unavailable",
        );
    }

    if provider == "codex" {
        // `codex exec --json` reports terminal failures as top-level JSONL
        // events. Read only their message fields; never return that text.
        let mut retry_error = None;
        let mut saw_terminal_failure = false;
        for line in stdout.lines() {
            let Ok(event) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            match event["type"].as_str() {
                Some("turn.failed") => {
                    saw_terminal_failure = true;
                    if let Some(classified) = event["error"]["message"]
                        .as_str()
                        .and_then(classify_known_failure_text)
                    {
                        return classified;
                    }
                }
                Some("error") if retry_error.is_none() => {
                    retry_error = event["message"]
                        .as_str()
                        .and_then(classify_known_failure_text);
                }
                _ => {}
            }
        }
        if !saw_terminal_failure {
            if let Some(classified) = retry_error {
                return classified;
            }
        }
    }

    if let Some(classified) = classify_known_failure_text(stderr) {
        return classified;
    }

    let code = super::classify_invocation_error(stderr);
    let summary = match code {
        ProviderOperationErrorCode::Timeout => "timeout",
        ProviderOperationErrorCode::Unauthorized => "authentication",
        ProviderOperationErrorCode::ModelFailure => "model failure",
        ProviderOperationErrorCode::UnsupportedCapability => "unsupported",
        _ => "provider failure",
    };
    (code, summary)
}

#[cfg(test)]
pub(super) fn native_cli_failure_details(
    provider: &str,
    stderr: &str,
    stdout: &str,
    executable_missing: bool,
    exit_code: Option<i32>,
) -> (ProviderOperationErrorCode, String) {
    let (code, summary) = native_cli_failure_summary(provider, stderr, stdout, executable_missing);
    match exit_code {
        Some(exit_code) => (code, format!("{summary} (CLI exit {exit_code})")),
        None => (code, summary.to_string()),
    }
}

#[cfg(test)]
fn classify_known_failure_text(
    message: &str,
) -> Option<(ProviderOperationErrorCode, &'static str)> {
    let lower = message.to_ascii_lowercase();
    if lower.contains("proxy") && lower.contains("connect") {
        Some((
            ProviderOperationErrorCode::ProviderFailure,
            "network failure",
        ))
    } else if lower.contains("timed out") || lower.contains("timeout") {
        Some((ProviderOperationErrorCode::Timeout, "timeout"))
    } else if lower.contains("insufficient_quota")
        || lower.contains("quota exceeded")
        || lower.contains("exceeded your current quota")
        || lower.contains("usage limit")
        || lower.contains("usage_limit_reached")
        || lower.contains("credit balance")
        || lower.contains("credit_balance_exhausted")
        || lower.contains("spending limit")
    {
        Some((
            ProviderOperationErrorCode::ProviderFailure,
            "quota exceeded",
        ))
    } else if lower.contains("rate limit")
        || lower.contains("too many requests")
        || has_http_status(&lower, 429)
    {
        Some((ProviderOperationErrorCode::ProviderFailure, "rate limited"))
    } else if lower.contains("unauthorized")
        || lower.contains("invalid api key")
        || lower.contains("invalid_api_key")
        || has_http_status(&lower, 401)
    {
        Some((ProviderOperationErrorCode::Unauthorized, "authentication"))
    } else if lower.contains("forbidden")
        || lower.contains("permission denied")
        || lower.contains("not authorized")
        || has_http_status(&lower, 403)
    {
        Some((ProviderOperationErrorCode::ProviderFailure, "access denied"))
    } else if lower.contains("model not found")
        || lower.contains("unknown model")
        || lower.contains("model was not found")
        || lower.contains("model is not supported")
        || has_http_status(&lower, 404)
    {
        Some((ProviderOperationErrorCode::ModelFailure, "model failure"))
    } else if lower.contains("invalid config")
        || lower.contains("configuration error")
        || lower.contains("error loading config.toml")
        || lower.contains("unknown configuration field")
    {
        Some((
            ProviderOperationErrorCode::ProviderFailure,
            "configuration error",
        ))
    } else if has_http_status(&lower, 400)
        || has_http_status(&lower, 422)
        || lower.contains("context_length_exceeded")
        || lower.contains("invalid_request_error")
        || lower.contains("invalid parameter")
        || lower.contains("invalid request")
        || lower.contains("request_validation_error")
    {
        Some((
            ProviderOperationErrorCode::ProviderFailure,
            "request validation error",
        ))
    } else if lower.contains("unsupported") {
        Some((
            ProviderOperationErrorCode::UnsupportedCapability,
            "unsupported",
        ))
    } else if (500..=599).any(|status| has_http_status(&lower, status))
        || lower.contains("server_error")
        || lower.contains("server_overloaded")
        || lower.contains("server overloaded")
        || lower.contains("internal server error")
        || lower.contains("service unavailable")
        || lower.contains("bad gateway")
    {
        Some((
            ProviderOperationErrorCode::ProviderFailure,
            "provider server error",
        ))
    } else if lower.contains("connection refused")
        || lower.contains("failed to connect")
        || lower.contains("network error")
        || lower.contains("connection reset")
        || lower.contains("dns error")
        || lower.contains("tls error")
        || lower.contains("disconnected")
    {
        Some((
            ProviderOperationErrorCode::ProviderFailure,
            "network failure",
        ))
    } else {
        None
    }
}

#[cfg(test)]
fn has_http_status(message: &str, status: u16) -> bool {
    [format!("http {status}"), format!("status {status}")]
        .iter()
        .any(|needle| message.contains(needle))
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn prepare_with_preferences(
    definition: &ProviderDefinition,
    model: &str,
    effort: Option<&str>,
    prompt: String,
    preferences: &[String],
) -> Result<PreparedInference, ProviderOperationError> {
    let profile = profile(definition).ok_or_else(|| ProviderOperationError {
        code: ProviderOperationErrorCode::UnsupportedCapability,
        message: "provider has no verified inference-only transport".into(),
    })?;
    if !valid_native_model(model) {
        return Err(invalid("model contains unsupported characters"));
    }
    if effort.is_some_and(|value| !matches!(value, "low" | "medium" | "high")) {
        return Err(invalid(
            "unsupported reasoning effort for background inference",
        ));
    }
    if prompt.len() > 256 * 1024 {
        return Err(invalid("inference prompt exceeds 256 KiB"));
    }
    let directory = tempfile::Builder::new()
        .prefix("orkworks-inference-")
        .tempdir()
        .map_err(|_| invalid("could not create private inference directory"))?;
    let mut command = Command::new(&definition.command);
    command.current_dir(directory.path());
    super::set_inference_environment(&mut command);
    match profile {
        Profile::Claude => {
            command.args([
                "-p",
                "--safe-mode",
                "--tools",
                "",
                "--no-session-persistence",
                "--output-format",
                "json",
            ]);
            // Safe mode leaves managed policy settings/hooks authoritative.
            // Do not add --strict-mcp-config: Claude rejects that override when
            // a managed MCP file exists, even though no optional MCP is needed.
            command.arg(format!("--model={model}"));
            if let Some(effort) = effort {
                command.args(["--effort", effort]);
            }
        }
        Profile::Codex => {
            for setting in preferences {
                command.args(["--config", setting]);
            }
            let catalog = directory.path().join("models.json");
            let instructions = directory.path().join("instructions.txt");
            fs::write(&catalog, codex_catalog(model).to_string())
                .and_then(|()| fs::write(&instructions, "Honor administrator-managed policy. This task requests recommendations only: analyze the supplied reference data and return the requested JSON. Do not invoke tools, execute commands, edit files, or start coding sessions."))
                .and_then(|()| fs::write(directory.path().join(".orkworks-inference-root"), ""))
                .map_err(|_| invalid("could not prepare inference configuration"))?;
            command.args([
                "exec",
                "--ignore-user-config",
                "--ignore-rules",
                "--strict-config",
                "--ephemeral",
                "--skip-git-repo-check",
                "--sandbox",
                "read-only",
                "--json",
                "--color",
                "never",
            ]);
            command.arg(format!("--model={model}"));
            for setting in [
                "approval_policy=\"never\"",
                "web_search=\"disabled\"",
                // Empty tables do not erase inherited managed MCP entries.
                "mcp_servers={}",
                "notify=[]",
                "project_doc_max_bytes=0",
                "project_root_markers=[\".orkworks-inference-root\"]",
                "include_environment_context=false",
                "model_reasoning_summary=\"none\"",
                "tools.update_plan.enabled=false",
                "tools.experimental_request_user_input.enabled=false",
                "features.skip_host_skill_discovery=true",
            ] {
                command.args(["--config", setting]);
            }
            for feature in [
                "shell_tool",
                "unified_exec",
                "shell_snapshot",
                "code_mode",
                "code_mode_host",
                "apps",
                "plugins",
                "remote_plugin",
                "hooks",
                "memories",
                "external_agent_memory_import",
                "multi_agent",
                "multi_agent_v2",
                "goals",
                "skill_search",
                "workspace_dependencies",
                "browser_use",
                "browser_use_external",
                "in_app_browser",
                "computer_use",
                "image_generation",
                "view_image",
                "search_tool",
                "tool_search",
                "tool_suggest",
                "request_permissions",
                "request_permissions_tool",
                "deferred_executor",
            ] {
                command.args(["--config", &format!("features.{feature}=false")]);
            }
            for (key, path) in [
                ("model_catalog_json", catalog),
                ("model_instructions_file", instructions),
            ] {
                // JSON quoted strings are valid TOML basic strings for these paths.
                let path = path
                    .to_str()
                    .ok_or_else(|| invalid("inference directory is not UTF-8"))?;
                command.args(["--config", &format!("{key}={}", json!(path))]);
            }
            if let Some(effort) = effort {
                command.args([
                    "--config",
                    &format!("model_reasoning_effort={}", json!(effort)),
                ]);
            }
            command.arg("-");
        }
    }
    Ok(PreparedInference {
        command,
        #[cfg(test)]
        stdin: prompt,
        profile,
        _directory: directory,
    })
}

#[cfg(test)]
fn prepare_with_preferences_and_shape(
    definition: &ProviderDefinition,
    model: &str,
    effort: Option<&str>,
    prompt: String,
    preferences: &[String],
    shape: Option<super::native_inference::NativeResponseShape>,
) -> Result<PreparedInference, ProviderOperationError> {
    apply_response_shape(
        prepare_with_preferences(definition, model, effort, prompt, preferences)?,
        shape,
    )
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn codex_catalog(model: &str) -> Value {
    // Explicit selection only: no other model is present to route/fall back to.
    // This describes an inference task, not a coding-agent tool configuration.
    json!({"models": [{
        "slug": model, "display_name": model, "description": null,
        "base_instructions": "Analyze only the supplied reference data and return the requested JSON. Do not take actions.",
        "supported_reasoning_levels": [], "shell_type": "disabled",
        "visibility": "list", "supported_in_api": true, "priority": 0,
        "support_verbosity": false, "default_verbosity": null,
        "apply_patch_tool_type": null, "experimental_supported_tools": [],
        "truncation_policy": {"mode": "tokens", "limit": 10000},
        "include_skills_usage_instructions": false, "include_plugin_usage_instructions": false,
        "include_apps_usage_instructions": false, "supports_reasoning_summary_parameter": false,
        "supports_search_tool": false, "node_repl_disabled": true, "tool_mode": "direct",
        "input_modalities": ["text"]
    }]})
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn read_codex_login_preferences(path: &Path) -> Result<Vec<String>, ProviderOperationError> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(invalid("could not read existing Codex login preferences")),
    };
    let mut config = String::new();
    file.take(64 * 1024 + 1)
        .read_to_string(&mut config)
        .map_err(|_| invalid("could not read existing Codex login preferences"))?;
    if config.len() > 64 * 1024 {
        return Err(invalid("Codex configuration exceeds 64 KiB"));
    }
    parse_codex_login_preferences(&config)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn parse_codex_login_preferences(config: &str) -> Result<Vec<String>, ProviderOperationError> {
    #[derive(serde::Deserialize, Default)]
    struct Features {
        secret_auth_storage: Option<bool>,
    }
    #[derive(serde::Deserialize)]
    struct Preferences {
        cli_auth_credentials_store: Option<String>,
        forced_login_method: Option<String>,
        forced_chatgpt_workspace_id: Option<String>,
        model_provider: Option<String>,
        chatgpt_base_url: Option<String>,
        #[serde(default)]
        features: Features,
    }
    let preferences: Preferences =
        toml::from_str(config).map_err(|_| invalid("invalid existing Codex configuration"))?;
    if preferences
        .model_provider
        .as_deref()
        .is_some_and(|provider| provider != "openai")
        || preferences.chatgpt_base_url.is_some()
    {
        return Err(invalid(
            "custom Codex backend requires a verified inference profile",
        ));
    }
    let mut settings = Vec::new();
    if let Some(store) = preferences.cli_auth_credentials_store {
        if !matches!(store.as_str(), "file" | "keyring" | "auto") {
            return Err(invalid("unsupported Codex login storage"));
        }
        settings.push(format!("cli_auth_credentials_store={}", json!(store)));
    }
    if let Some(method) = preferences.forced_login_method {
        if !matches!(method.as_str(), "chatgpt" | "api") {
            return Err(invalid("unsupported Codex login method"));
        }
        settings.push(format!("forced_login_method={}", json!(method)));
    }
    if let Some(workspace) = preferences.forced_chatgpt_workspace_id {
        if workspace.len() > 256 || workspace.chars().any(char::is_control) {
            return Err(invalid("invalid Codex login workspace"));
        }
        settings.push(format!("forced_chatgpt_workspace_id={}", json!(workspace)));
    }
    if let Some(enabled) = preferences.features.secret_auth_storage {
        settings.push(format!("features.secret_auth_storage={enabled}"));
    }
    Ok(settings)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
impl PreparedInference {
    #[cfg(test)]
    pub(super) fn check_version(
        &self,
        runner: &dyn super::ProviderRunner,
        id: &str,
    ) -> Result<(), ProviderOperationError> {
        self.check_version_controlled(runner, id, None)
    }

    #[cfg(test)]
    pub(super) fn check_version_controlled(
        &self,
        runner: &dyn super::ProviderRunner,
        id: &str,
        control: Option<&super::InferenceControl>,
    ) -> Result<(), ProviderOperationError> {
        let mut probe = self.version_command();
        let result = if let Some(control) = control {
            let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());
            runner.run_prepared_controlled(id, &mut probe, "", 5, None, &mut gate, control)
        } else {
            runner.run_prepared(id, &mut probe, "", 5, None)
        };
        self.validate_version_result(result)
    }

    pub(super) fn version_command(&self) -> Command {
        self.related_command(&["--version"])
    }

    pub(super) fn related_command(&self, args: &[&str]) -> Command {
        let mut probe = Command::new(self.command.get_program());
        probe.args(args).current_dir(self._directory.path());
        probe.env_clear();
        for (key, value) in self.command.get_envs() {
            if let Some(value) = value {
                probe.env(key, value);
            } else {
                probe.env_remove(key);
            }
        }
        probe
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(super) fn bind_registered_program(&mut self, program: &Path) {
        let previous = &self.command;
        let mut command = Command::new(program);
        command
            .args(previous.get_args())
            .current_dir(self._directory.path())
            .env_clear();
        for (key, value) in previous.get_envs() {
            if let Some(value) = value {
                command.env(key, value);
            } else {
                command.env_remove(key);
            }
        }
        self.command = command;
    }

    pub(super) fn validate_version_result(
        &self,
        result: super::InvocationResult,
    ) -> Result<(), ProviderOperationError> {
        if !result.success {
            if result.launch_failure {
                return Err(ProviderOperationError {
                    code: ProviderOperationErrorCode::ProviderFailure,
                    message: "CLI unavailable; check the installed coding tool".into(),
                });
            }
            let exit_detail = result
                .exit_code
                .filter(|code| *code != 0)
                .map(|code| format!(" (CLI exit {code})"))
                .unwrap_or_default();
            return Err(ProviderOperationError {
                code: super::classify_invocation_error(&result.stderr),
                message: format!(
                    "CLI compatibility check failed; check the installed coding tool{exit_detail}"
                ),
            });
        }
        let version = match self.profile {
            Profile::Codex => result.stdout.trim().strip_prefix("codex-cli "),
            Profile::Claude => result.stdout.trim().strip_suffix(" (Claude Code)"),
        };
        let parsed = version.and_then(|version| {
            let parts = version
                .split('.')
                .map(str::parse::<u64>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            <[u64; 3]>::try_from(parts).ok()
        });
        let compatible = parsed.is_some_and(|version| match self.profile {
            Profile::Codex => version[0] == 0 && version >= [0, 153, 4],
            Profile::Claude => version[0] == 2 && version >= [2, 1, 236],
        });
        if compatible {
            Ok(())
        } else {
            Err(ProviderOperationError {
                code: ProviderOperationErrorCode::UnsupportedCapability,
                message: "background analysis requires Codex >=0.153.4 (<1.0) or Claude Code >=2.1.236 (<3.0); unrecognized versions are unsupported".into(),
            })
        }
    }

    #[cfg(test)]
    pub(super) fn decode(&self, stdout: &str) -> Result<String, ProviderOperationError> {
        match self.profile {
            Profile::Claude => {
                let value: Value = serde_json::from_str(stdout)
                    .map_err(|_| invalid("invalid Claude inference response"))?;
                if value["type"] != "result"
                    || value["subtype"] != "success"
                    || value["is_error"] != false
                {
                    return Err(invalid("Claude did not complete inference successfully"));
                }
                value["result"]
                    .as_str()
                    .filter(|text| !text.trim().is_empty())
                    .map(str::to_owned)
                    .ok_or_else(|| invalid("Claude returned no inference text"))
            }
            Profile::Codex => decode_codex(stdout),
        }
    }
}

#[cfg(test)]
fn decode_codex(stdout: &str) -> Result<String, ProviderOperationError> {
    let mut answer = None;
    let mut complete = false;
    let mut turn_started = false;
    for line in stdout.lines().filter(|line| !line.trim().is_empty()) {
        let event: Value =
            serde_json::from_str(line).map_err(|_| invalid("invalid Codex inference event"))?;
        if complete {
            return Err(invalid("unexpected event after Codex completion"));
        }
        match event["type"].as_str() {
            Some("thread.started") => {}
            Some("turn.started") => turn_started = true,
            Some("item.started" | "item.updated" | "item.completed") => {
                match event["item"]["type"].as_str() {
                    Some("reasoning") => {}
                    // Codex reports configuration warnings (deprecated or
                    // under-development features) as `error` items before the
                    // turn starts. Those are diagnostics, not tool actions. An
                    // `error` item once the turn is running is a real failure
                    // and falls through to the rejection below.
                    Some("error") if !turn_started => {}
                    Some("agent_message") => {
                        if event["type"] == "item.completed" {
                            answer = event["item"]["text"].as_str().map(str::to_owned);
                        }
                    }
                    _ => return Err(invalid("unexpected tool event in Codex inference")),
                }
            }
            Some("turn.completed") => complete = true,
            _ => return Err(invalid("Codex did not complete inference successfully")),
        }
    }
    answer
        .filter(|text| complete && !text.trim().is_empty())
        .ok_or_else(|| invalid("Codex returned no completed inference text"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{
        ProcessRunner, ProviderManager, ProviderRunner, ProviderSettingsPayload,
    };

    #[cfg(unix)]
    #[test]
    fn controlled_version_probe_obeys_absolute_deadline() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::{atomic::AtomicBool, Arc};
        use std::time::{Duration, Instant};
        let directory = tempfile::tempdir().unwrap();
        let script = directory.path().join("version-probe");
        std::fs::write(&script, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let prepared = PreparedInference {
            command: Command::new(script),
            stdin: String::new(),
            profile: Profile::Codex,
            _directory: directory,
        };
        let control = crate::providers::InferenceControl::new(
            Instant::now() + Duration::from_millis(150),
            Arc::new(AtomicBool::new(false)),
        );
        let start = Instant::now();
        assert!(prepared
            .check_version_controlled(&ProcessRunner, "codex", Some(&control))
            .is_err());
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn missing_version_probe_executable_reports_fixed_diagnostic() {
        let directory = tempfile::tempdir().unwrap();
        let prepared = PreparedInference {
            command: Command::new(directory.path().join("missing-coding-tool")),
            stdin: String::new(),
            profile: Profile::Codex,
            _directory: directory,
        };
        let error = prepared.check_version(&ProcessRunner, "codex").unwrap_err();
        assert_eq!(error.code, ProviderOperationErrorCode::ProviderFailure);
        assert_eq!(
            error.message,
            "CLI unavailable; check the installed coding tool"
        );
    }

    // Pure command construction tests never inspect the developer's CLI config.
    fn prepare(
        definition: &ProviderDefinition,
        model: &str,
        effort: Option<&str>,
        prompt: String,
    ) -> Result<PreparedInference, ProviderOperationError> {
        prepare_with_preferences(definition, model, effort, prompt, &[])
    }

    fn definition(id: &str) -> ProviderDefinition {
        ProviderManager::for_tests(ProviderSettingsPayload::default(), vec![])
            .definition(id)
            .unwrap()
    }

    #[test]
    #[ignore = "Explicit selected-model response-schema compatibility probe"]
    fn selected_provider_response_shape_probe() {
        use crate::providers::native_inference::{NativeProfile, NativeResponseShape};
        let selection: Value = serde_json::from_slice(
            &fs::read(std::env::var("ORKWORKS_ASSESSMENT_SELECTION_FILE").unwrap()).unwrap(),
        )
        .unwrap();
        let selection = &selection["selection"];
        assert_eq!(selection["provider"], "codex");
        let output =
            std::path::PathBuf::from(std::env::var("ORKWORKS_RESPONSE_SHAPE_PROBE_DIR").unwrap());
        assert!(!output.exists(), "use a fresh explicit evidence directory");
        fs::create_dir_all(&output).unwrap();
        fs::write(
            output.join("selection.json"),
            serde_json::to_vec_pretty(selection).unwrap(),
        )
        .unwrap();
        let auth_root = codex_auth_root_with(std::env::var_os("CODEX_HOME"), dirs::home_dir())
            .expect("explicit live Codex probe requires CODEX_HOME or user home");
        assert!(auth_root.is_absolute(), "Codex auth root must be absolute");
        let preferences = read_codex_login_preferences(&auth_root.join("config.toml")).unwrap();
        for (shape, protocol, outcome) in [
            (
                NativeResponseShape::DiscoveryV1,
                "taskmaster-discovery-v1",
                "no_candidate",
            ),
            (
                NativeResponseShape::AssessmentV1,
                "taskmaster-assessment-v1",
                "no_proposal",
            ),
        ] {
            let prompt = json!({"protocol":protocol, "instruction":format!("This isolated compatibility probe supplies no repository facts or knowledge pages. Return exactly the {outcome} outcome with empty citation arrays, no candidate/proposal and an explained lack of evidence. Do not claim that checks were performed. Obey the response schema; all nullable keys must be present.")}).to_string();
            let mut invocation = prepare_with_preferences_and_shape(
                &NativeProfile::Codex.definition(),
                selection["model"].as_str().unwrap(),
                selection["reasoningEffort"].as_str(),
                prompt,
                &preferences,
                Some(shape),
            )
            .unwrap();
            invocation.check_version(&ProcessRunner, "codex").unwrap();
            let result = ProviderRunner::run_prepared(
                &ProcessRunner,
                "codex",
                &mut invocation.command,
                &invocation.stdin,
                90,
                selection["model"].as_str(),
            );
            assert!(result.success, "selected-model schema invocation failed");
            let text = invocation.decode(&result.stdout).unwrap();
            fs::write(output.join(format!("{protocol}.json")), &text).unwrap();
            let parsed: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(parsed["outcome"], outcome);
        }
    }

    #[test]
    fn native_codex_response_shapes_are_explicit_static_and_owned() {
        use crate::providers::native_inference::NativeResponseShape;
        for (shape, keys, nested, nested_keys) in [
            (
                NativeResponseShape::DiscoveryV1,
                vec![
                    "candidate",
                    "knowledgePageIds",
                    "outcome",
                    "reason",
                    "repositoryFactHashes",
                    "requestedFileIds",
                    "version",
                ],
                "candidate",
                vec!["hypothesis", "targetSurface", "title"],
            ),
            (
                NativeResponseShape::AssessmentV1,
                vec![
                    "knowledgePageIds",
                    "noProposalReason",
                    "outcome",
                    "proposal",
                    "repositoryFactHashes",
                    "summary",
                    "unverifiedChecks",
                    "version",
                ],
                "proposal",
                vec!["summary", "targetSurface", "title"],
            ),
        ] {
            let invocation = prepare_with_preferences_and_shape(
                &definition("codex"),
                "chosen-model",
                Some("medium"),
                "untrusted-private-fixture-context".into(),
                &[],
                Some(shape),
            )
            .unwrap();
            let args = invocation.command.get_args().collect::<Vec<_>>();
            let index = args
                .iter()
                .position(|arg| *arg == "--output-schema")
                .expect("explicit shape must constrain the native response");
            let path = std::path::PathBuf::from(args[index + 1]);
            assert_eq!(path.parent(), Some(invocation._directory.path()));
            let raw = fs::read_to_string(&path).unwrap();
            assert!(raw.len() <= 8192);
            assert!(!raw.contains("untrusted-private-fixture-context"));
            assert_eq!(invocation.stdin, "untrusted-private-fixture-context");
            let schema: Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(schema["type"], "object");
            assert_eq!(schema["additionalProperties"], false);
            assert_eq!(
                schema["properties"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                keys
            );
            let mut required = schema["required"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect::<Vec<_>>();
            required.sort();
            assert_eq!(required, keys);
            let child = &schema["properties"][nested]["anyOf"][0];
            assert_eq!(child["type"], "object");
            assert_eq!(child["additionalProperties"], false);
            assert_eq!(
                child["properties"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                nested_keys
            );
            let mut required = child["required"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect::<Vec<_>>();
            required.sort();
            assert_eq!(required, nested_keys);
            assert!(args.iter().any(|arg| *arg == "--model=chosen-model"));
            assert!(args
                .iter()
                .any(|arg| *arg == "model_reasoning_effort=\"medium\""));
            drop(args);
            drop(invocation);
            assert!(!path.exists(), "schema follows owned invocation lifetime");
        }
    }

    #[test]
    fn response_shapes_do_not_apply_to_ordinary_or_other_native_inference() {
        use crate::providers::native_inference::NativeResponseShape;
        let ordinary = prepare_with_preferences_and_shape(
            &definition("codex"),
            "chosen-model",
            None,
            "context".into(),
            &[],
            None,
        )
        .unwrap();
        assert!(!ordinary
            .command
            .get_args()
            .any(|arg| arg == "--output-schema"));
        let result = prepare_with_preferences_and_shape(
            &definition("claude-code"),
            "chosen-model",
            None,
            "context".into(),
            &[],
            Some(NativeResponseShape::DiscoveryV1),
        );
        assert!(matches!(
            result,
            Err(ProviderOperationError {
                code: ProviderOperationErrorCode::UnsupportedCapability,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn profiles_preserve_auth_and_never_reuse_interactive_arguments() {
        const NAME: &str = "providers::inference::tests::profiles_preserve_auth_and_never_reuse_interactive_arguments";
        const CHILD: &str = "ORKWORKS_INFERENCE_PROFILE_FIXTURE_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let home = tempfile::Builder::new()
                .prefix("orkworks-inference-profile-")
                .tempdir()
                .unwrap();
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args(["--exact", NAME, "--nocapture"])
                .current_dir(home.path())
                .env_clear()
                .env(CHILD, NAME)
                .env("HOME", home.path())
                .env("CODEX_HOME", home.path().join("codex"))
                .env("CLAUDE_CONFIG_DIR", home.path().join("claude"))
                .env("ANTHROPIC_API_KEY", "synthetic-anthropic")
                .env("OPENAI_API_KEY", "synthetic-openai")
                .env("TMPDIR", home.path())
                .env("TEMP", home.path())
                .env("TMP", home.path());
            #[cfg(windows)]
            command.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
            let (output, ok) = crate::probe_process::ProbeService::new()
                .unwrap()
                .run_allowing_failure(
                    &mut command,
                    crate::probe_process::ProbePolicy {
                        max_bytes: 1024 * 1024,
                        reject_overflow: true,
                        require_success: false,
                    },
                    std::time::Duration::from_secs(30),
                )
                .await
                .expect("bounded exact inference profile child");
            let restored = String::from_utf8_lossy(&output.stdout)
                .contains("inference profile fixture home restored");
            let poisoned = String::from_utf8_lossy(&output.stderr).contains("PoisonError");
            assert!(
                ok && restored && String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed; 0 failed;"),
                "isolated inference profile fixture failed (home restored: {restored}, poison error: {poisoned})"
            );
            return;
        }
        assert_eq!(std::env::var(CHILD).as_deref(), Ok(NAME));
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        assert!(home.is_absolute());
        assert!(home
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("orkworks-inference-profile-"));
        // The OS may resolve a temporary-directory alias (e.g. /var) in cwd.
        let canonical_home = home.canonicalize().unwrap();
        assert_eq!(
            std::env::current_dir().unwrap().canonicalize().unwrap(),
            canonical_home
        );
        assert_eq!(std::env::temp_dir().canonicalize().unwrap(), canonical_home);
        let login_env = [
            ("HOME", home.clone().into_os_string()),
            ("CODEX_HOME", home.join("codex").into_os_string()),
            ("CLAUDE_CONFIG_DIR", home.join("claude").into_os_string()),
            ("ANTHROPIC_API_KEY", "synthetic-anthropic".into()),
            ("OPENAI_API_KEY", "synthetic-openai".into()),
        ];
        for (key, expected) in &login_env {
            assert!(
                std::env::var_os(key).as_deref() == Some(expected.as_os_str()),
                "expected synthetic login environment"
            );
        }
        // Poison only the dedicated child's guard to show that the fixture
        // neither reacquires the lock nor relies on a test-runner HOME change.
        let unrelated = tempfile::tempdir().unwrap();
        let failure = std::panic::catch_unwind(|| {
            let _home = crate::test_support::FakeHome::set(unrelated.path());
            panic!("intentional unrelated inference profile fixture failure");
        });
        assert_eq!(
            failure.unwrap_err().downcast_ref::<&str>().copied(),
            Some("intentional unrelated inference profile fixture failure")
        );
        assert_eq!(std::env::var_os("HOME").as_deref(), Some(home.as_os_str()));
        println!("inference profile fixture home restored");
        for id in ["codex", "claude-code"] {
            let mut definition = definition(id);
            definition.default_args = vec![
                "--dangerously-bypass-approvals-and-sandbox".into(),
                "--resume=old-session".into(),
            ];
            let invocation = prepare(
                &definition,
                "chosen-model",
                Some("high"),
                "supplied context".into(),
            )
            .unwrap();
            let args: Vec<_> = invocation
                .command
                .get_args()
                .map(|arg| arg.to_str().unwrap())
                .collect();
            assert!(!args
                .iter()
                .any(|arg| arg.contains("dangerously") || arg.contains("resume")));
            assert!(args.contains(&"--model=chosen-model"));
            assert_eq!(invocation.stdin, "supplied context");
            let working_dir = invocation.command.get_current_dir().unwrap();
            assert!(working_dir.is_dir());
            assert!(
                working_dir
                    .canonicalize()
                    .unwrap()
                    .starts_with(&canonical_home),
                "invocation must stay inside synthetic fixture"
            );
            for (key, expected) in &login_env {
                assert!(
                    invocation
                        .command
                        .get_envs()
                        .any(|(name, value)| name == *key && value == Some(expected.as_os_str())),
                    "synthetic login environment missing or changed"
                );
            }
            if id == "claude-code" {
                assert!(args.contains(&"--safe-mode"));
                assert!(args.windows(2).any(|pair| pair == ["--tools", ""]));
            } else {
                assert!(args.contains(&"--ignore-user-config"));
                assert!(args.contains(&"--ignore-rules"));
                assert!(args.contains(&"features.hooks=false"));
                assert!(args.contains(&"features.plugins=false"));
                let catalog: Value = serde_json::from_str(
                    &fs::read_to_string(invocation._directory.path().join("models.json")).unwrap(),
                )
                .unwrap();
                assert_eq!(catalog["models"].as_array().unwrap().len(), 1);
                assert_eq!(catalog["models"][0]["slug"], "chosen-model");
                assert_eq!(catalog["models"][0]["shell_type"], "disabled");
                assert!(catalog["models"][0]["apply_patch_tool_type"].is_null());
                assert_eq!(
                    catalog["models"][0]["experimental_supported_tools"],
                    json!([])
                );
            }
            let path = invocation._directory.path().to_path_buf();
            drop(invocation);
            assert!(!path.exists());
        }
    }

    #[test]
    fn rejects_command_wrappers_and_argument_injection_before_dispatch() {
        for (id, command) in [("codex", "/tmp/codex"), ("claude-code", "./claude")] {
            let mut wrapper = definition(id);
            wrapper.command = command.into();
            assert!(profile(&wrapper).is_none());
        }
        let mut wrapper = definition("codex");
        wrapper.command = "sh".into();
        assert!(!supports(&wrapper));
        assert!(prepare(&wrapper, "chosen", None, "context".into()).is_err());
        for model in ["", "a\n--config=notify", "a;touch /tmp/x", "$(id)"] {
            assert!(prepare(&definition("codex"), model, None, "context".into()).is_err());
        }
        assert!(prepare(
            &definition("codex"),
            "chosen",
            Some("high;run"),
            "context".into()
        )
        .is_err());
    }

    #[test]
    fn decoder_rejects_tool_events_errors_and_incomplete_results() {
        for output in [
            "{\"type\":\"item.completed\",\"item\":{\"type\":\"file_change\"}}\n{\"type\":\"turn.completed\"}",
            "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"{}\"}}",
            "{\"type\":\"turn.failed\"}",
            "{\"type\":\"turn.completed\"}", "not json",
        ] { assert!(decode_codex(output).is_err(), "{output}"); }
        let claude = prepare(&definition("claude-code"), "chosen", None, "context".into()).unwrap();
        assert!(claude.decode("{\"type\":\"result\",\"subtype\":\"error_max_turns\",\"is_error\":true,\"result\":\"{}\"}").is_err());
    }

    #[test]
    fn decoder_ignores_codex_diagnostic_error_items() {
        // Verbatim stream shape from codex-cli 0.159.3: configuration warnings
        // arrive as `error` items before an otherwise ordinary completed turn.
        let output = [
            r#"{"type":"thread.started","thread_id":"t"}"#,
            r#"{"type":"item.completed","item":{"id":"item_0","type":"error","message":"`[features].request_permissions` is deprecated."}}"#,
            r#"{"type":"item.completed","item":{"id":"item_1","type":"error","message":"Under-development features enabled: skip_host_skill_discovery."}}"#,
            r#"{"type":"turn.started"}"#,
            r#"{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"{\"proposals\":[]}"}}"#,
            r#"{"type":"turn.completed","usage":{}}"#,
        ]
        .join("\n");
        assert_eq!(decode_codex(&output).unwrap(), r#"{"proposals":[]}"#);
        // Diagnostics alone are still not an answer.
        let only_errors = [
            r#"{"type":"item.completed","item":{"type":"error","message":"warn"}}"#,
            r#"{"type":"turn.completed"}"#,
        ]
        .join("\n");
        assert!(decode_codex(&only_errors).is_err());
        // An error raised during the turn is a real failure, not a config warning,
        // even if a stray answer and completion follow it.
        let mid_turn = [
            r#"{"type":"turn.started"}"#,
            r#"{"type":"item.completed","item":{"type":"error","message":"API error"}}"#,
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"{}"}}"#,
            r#"{"type":"turn.completed"}"#,
        ]
        .join("\n");
        assert!(decode_codex(&mid_turn).is_err());
    }

    #[test]
    fn codex_failure_summary_classifies_only_error_events_and_never_returns_the_message() {
        let cases = [
            (
                r#"{"type":"error","message":"HTTP 401 Unauthorized; account=user@example.test request_id=secret-123"}"#,
                ProviderOperationErrorCode::Unauthorized,
                "authentication",
            ),
            (
                r#"{"type":"turn.failed","error":{"message":"HTTP 429 rate limit exceeded; retry-after=30"}}"#,
                ProviderOperationErrorCode::ProviderFailure,
                "rate limited",
            ),
            (
                r#"{"type":"turn.failed","error":{"message":"The selected model was not found; /Users/private/path"}}"#,
                ProviderOperationErrorCode::ModelFailure,
                "model failure",
            ),
            (
                r#"{"type":"turn.failed","error":{"message":"HTTP 422 context_length_exceeded; /Users/private/path"}}"#,
                ProviderOperationErrorCode::ProviderFailure,
                "request validation error",
            ),
        ];

        for (event, expected_code, expected_summary) in cases {
            let (code, summary) = super::native_cli_failure_summary("codex", "", event, false);
            assert_eq!(code, expected_code);
            assert_eq!(summary, expected_summary);
            assert!(!summary.contains('@'));
            assert!(!summary.contains("secret-123"));
            assert!(!summary.contains("/Users"));
        }
    }

    #[test]
    fn codex_failure_summary_ignores_non_error_events_and_unknown_text() {
        let assistant_message = r#"{"type":"item.completed","item":{"type":"agent_message","text":"HTTP 401 Unauthorized"}}"#;
        let unknown = r#"{"type":"turn.failed","error":{"message":"private detail user@example.test /Users/private"}}"#;

        for stdout in [assistant_message, unknown] {
            let (code, summary) = super::native_cli_failure_summary("codex", "", stdout, false);
            assert_eq!(code, ProviderOperationErrorCode::ProviderFailure);
            assert_eq!(summary, "provider failure");
            assert!(!summary.contains("private"));
            assert!(!summary.contains('@'));
        }
    }

    #[test]
    fn native_cli_failure_summary_uses_known_stderr_categories_without_echoing_text() {
        let (code, summary) = super::native_cli_failure_summary(
            "codex",
            "Permission denied for account user@example.test at /private/path",
            "",
            false,
        );
        assert_eq!(code, ProviderOperationErrorCode::ProviderFailure);
        assert_eq!(summary, "access denied");
        assert!(!summary.contains('@'));
        assert!(!summary.contains("/private"));
    }

    #[test]
    fn native_cli_failure_summary_classifies_missing_cli_from_stderr_only() {
        let (code, summary) = super::native_cli_failure_summary(
            "codex",
            "No such file or directory (os error 2): /private/tooling/codex",
            "",
            true,
        );
        assert_eq!(code, ProviderOperationErrorCode::ProviderFailure);
        assert_eq!(summary, "CLI unavailable");

        let (code, summary) = super::native_cli_failure_summary(
            "codex",
            "",
            r#"{"type":"turn.failed","error":{"message":"No such file or directory (os error 2): /private/tooling/codex"}}"#,
            false,
        );
        assert_eq!(code, ProviderOperationErrorCode::ProviderFailure);
        assert_eq!(summary, "provider failure");

        let (code, summary) = super::native_cli_failure_summary(
            "codex",
            "No such file or directory (os error 2): /private/config.toml",
            "",
            false,
        );
        assert_eq!(code, ProviderOperationErrorCode::ProviderFailure);
        assert_eq!(summary, "provider failure");
    }

    #[test]
    fn codex_unsupported_model_is_a_redacted_model_failure() {
        let message =
            "The 'GPT-6.1-Sol' model is not supported when using Codex with a ChatGPT account.";
        let terminal = json!({"type":"turn.failed", "error":{"message":message}}).to_string();
        for (stderr, stdout) in [(message, ""), ("", terminal.as_str())] {
            let (code, summary) =
                super::native_cli_failure_details("codex", stderr, stdout, false, Some(1));
            assert_eq!(code, ProviderOperationErrorCode::ModelFailure);
            assert_eq!(summary, "model failure (CLI exit 1)");
        }
    }

    #[test]
    fn native_cli_failure_summary_maps_known_categories_to_fixed_labels() {
        for (message, expected) in [
            (
                "insufficient_quota for account private-account",
                "quota exceeded",
            ),
            ("invalid_api_key for private-account", "authentication"),
            ("HTTP 429 You exceeded your current quota", "quota exceeded"),
            ("HTTP 429 usage_limit_reached", "quota exceeded"),
            ("HTTP 429 credit_balance_exhausted", "quota exceeded"),
            (
                "Proxy connection failed: HTTP CONNECT failed with status 403",
                "network failure",
            ),
            (
                "Proxy connection failed: HTTP CONNECT failed with status 401",
                "network failure",
            ),
            (
                "HTTP 503 internal server error at https://private.example",
                "provider server error",
            ),
            ("server_overloaded", "provider server error"),
            ("Server overloaded; retry later.", "provider server error"),
            (
                "DNS error while connecting to private.example",
                "network failure",
            ),
            (
                "invalid config at /Users/private/config.toml",
                "configuration error",
            ),
            (
                "Error loading config.toml: unknown configuration field model_reasoning_effort",
                "configuration error",
            ),
            (
                "HTTP 400 context_length_exceeded for private prompt",
                "request validation error",
            ),
            (
                "HTTP 400 unsupported parameter `reasoning_summary`",
                "request validation error",
            ),
            (
                "HTTP 422 invalid parameter at /Users/private/request.json",
                "request validation error",
            ),
            (
                "unsupported feature at /Users/private/project",
                "unsupported",
            ),
            ("request timed out after 90s", "timeout"),
        ] {
            let (_, summary) = super::native_cli_failure_summary("codex", message, "", false);
            assert_eq!(summary, expected);
            assert!(!summary.contains("private"));
            assert!(!summary.contains("https://"));
            assert!(!summary.contains("90s"));
        }
    }

    #[test]
    fn codex_failure_summary_prefers_terminal_turn_failure_over_reconnect_errors() {
        let stdout = [
            r#"{"type":"error","message":"disconnected while reconnecting"}"#,
            r#"{"type":"turn.failed","error":{"message":"HTTP 401 Unauthorized"}}"#,
        ]
        .join("\n");

        let (code, summary) = super::native_cli_failure_summary("codex", "", &stdout, false);

        assert_eq!(code, ProviderOperationErrorCode::Unauthorized);
        assert_eq!(summary, "authentication");
    }

    #[test]
    fn codex_failure_summary_does_not_use_retry_error_when_terminal_failure_is_unknown() {
        let stdout = [
            r#"{"type":"error","message":"request timed out while reconnecting"}"#,
            r#"{"type":"turn.failed","error":{"message":"unrecognized private diagnostic"}}"#,
        ]
        .join("\n");

        let (code, summary) = super::native_cli_failure_summary("codex", "", &stdout, false);

        assert_eq!(code, ProviderOperationErrorCode::ProviderFailure);
        assert_eq!(summary, "provider failure");
    }

    #[test]
    fn native_cli_failure_details_include_exit_status_without_echoing_cli_output() {
        // Codex exec JSONL currently emits message-only terminal failures.
        let stdout = r#"{"type":"turn.failed","error":{"message":"private account user@example.test at /Users/private"}}"#;

        let (code, summary) =
            super::native_cli_failure_details("codex", "", stdout, false, Some(1));

        assert_eq!(code, ProviderOperationErrorCode::ProviderFailure);
        assert_eq!(summary, "provider failure (CLI exit 1)");
        assert!(!summary.contains("private"));
        assert!(!summary.contains('@'));
        assert!(!summary.contains("/Users"));
    }

    #[test]
    fn native_cli_failure_details_omit_exit_status_when_process_has_none() {
        let stdout = r#"{"type":"turn.failed","error":{"message":"private diagnostic"}}"#;

        let (_, summary) = super::native_cli_failure_details("codex", "", stdout, false, None);

        assert_eq!(summary, "provider failure");
        assert!(!summary.contains("private"));
        assert!(!summary.contains('@'));
    }

    #[test]
    fn codex_keeps_the_feature_name_every_supported_version_accepts() {
        // `--strict-config` rejects unknown feature names, so renaming to a flag an
        // older supported Codex (>=0.153.4) lacks would fail every call. The
        // deprecated alias still works on current Codex and only warns, which the
        // decoder tolerates before the turn starts.
        let invocation = prepare(&definition("codex"), "chosen", None, "context".into()).unwrap();
        let settings: Vec<_> = invocation
            .command
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect();
        assert!(settings.contains(&"features.request_permissions=false"));
        assert!(!settings.contains(&"features.exec_permission_approvals=false"));
    }

    #[test]
    #[ignore = "requires installed Codex; validates local configuration only, never runs inference"]
    fn installed_codex_accepts_inference_configuration_without_new_login() {
        let invocation =
            prepare_with_preferences(&definition("codex"), "probe-model", None, "".into(), &[])
                .unwrap();
        let args: Vec<_> = invocation.command.get_args().collect();
        let mut command = Command::new("codex");
        command.args(["features", "list"]);
        command.current_dir(invocation._directory.path());
        for pair in args.windows(2) {
            if pair[0] == "--config" {
                command.args(pair);
            }
        }
        let result = ProcessRunner.run_prepared("codex", &mut command, "", 10, None);
        assert!(result.success, "{}", result.stderr);
        for feature in [
            "shell_tool",
            "plugins",
            "hooks",
            "view_image",
            "multi_agent",
        ] {
            let fields: Vec<_> = result
                .stdout
                .lines()
                .find(|line| line.split_whitespace().next() == Some(feature))
                .unwrap()
                .split_whitespace()
                .collect();
            assert_eq!(fields.last(), Some(&"false"), "{feature}");
        }
    }

    #[test]
    fn oversized_prompt_is_rejected_before_any_cli_can_run() {
        assert!(prepare(
            &definition("codex"),
            "chosen",
            None,
            "x".repeat(256 * 1024 + 1)
        )
        .is_err());
    }

    #[test]
    fn preserves_only_nonsecret_codex_login_preferences() {
        let settings = parse_codex_login_preferences("cli_auth_credentials_store = 'keyring'\nforced_login_method = 'chatgpt'\nforced_chatgpt_workspace_id = 'existing-workspace'\nnotify = ['untrusted-command']\n[features]\nsecret_auth_storage = true\n[model_providers.custom]\nexperimental_bearer_token = 'must-not-copy'\n").unwrap();
        assert_eq!(
            settings,
            vec![
                "cli_auth_credentials_store=\"keyring\"",
                "forced_login_method=\"chatgpt\"",
                "forced_chatgpt_workspace_id=\"existing-workspace\"",
                "features.secret_auth_storage=true",
            ]
        );
        assert!(parse_codex_login_preferences("model_provider='custom'").is_err());
        assert!(parse_codex_login_preferences("cli_auth_credentials_store='unsupported'").is_err());
    }

    #[test]
    fn codex_auth_root_with_prefers_codex_home_over_user_home() {
        let custom_codex = std::path::PathBuf::from("synthetic-codex-home");
        let user_home = std::path::PathBuf::from("synthetic-user-home");

        assert_eq!(
            codex_auth_root_with(
                Some(custom_codex.clone().into_os_string()),
                Some(user_home.clone()),
            ),
            Some(custom_codex)
        );
        assert_eq!(
            codex_auth_root_with(None, Some(user_home.clone())),
            Some(user_home.join(".codex"))
        );
        assert_eq!(codex_auth_root_with(None, None), None);
    }

    #[test]
    fn codex_auth_root_fails_closed_in_unbound_tests_without_reading_user_profile() {
        assert_eq!(codex_auth_root(), None);
        let error = super::prepare(&definition("codex"), "chosen", None, "context".into())
            .err()
            .expect("unbound Codex prepare must fail closed");
        assert!(
            error
                .message
                .contains("could not locate existing Codex configuration"),
            "unexpected error: {}",
            error.message
        );
    }

    #[tokio::test]
    async fn prepare_uses_bound_isolated_fixture_home_without_native_profile() {
        let Some(home) = crate::test_support::isolated_git_fixture::home(
            "providers::inference::tests::prepare_uses_bound_isolated_fixture_home_without_native_profile",
            "orkworks-inference-codex-home-",
            "providers/inference.rs",
        )
        .await
        else {
            return;
        };

        // Even inside an isolated child whose HOME is synthetic, native profile
        // lookup stays disabled until the child explicitly binds its synthetic root.
        assert_eq!(codex_auth_root(), None);
        assert!(super::prepare(&definition("codex"), "chosen", None, "context".into()).is_err());

        crate::test_support::isolated_git_fixture::bind_installation_home(&home);
        let expected_auth_root = home.join(".codex");
        assert_eq!(
            codex_auth_root().as_deref(),
            Some(expected_auth_root.as_path())
        );

        std::fs::create_dir_all(&expected_auth_root).unwrap();
        std::fs::write(
            expected_auth_root.join("config.toml"),
            "forced_login_method = 'chatgpt'\n",
        )
        .unwrap();

        let invocation =
            super::prepare(&definition("codex"), "chosen", None, "context".into()).unwrap();
        let args: Vec<_> = invocation
            .command
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect();
        assert!(args.contains(&"forced_login_method=\"chatgpt\""));
        assert!(args.contains(&"features.request_permissions=false"));

        // Negative control: invalid synthetic config fails closed instead of falling back.
        std::fs::write(
            expected_auth_root.join("config.toml"),
            "model_provider = 'custom'\n",
        )
        .unwrap();
        assert!(super::prepare(&definition("codex"), "chosen", None, "context".into()).is_err());
    }
}
