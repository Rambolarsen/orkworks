use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io::Write as IoWrite;
use std::io::{BufRead, Read};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, RwLock};

use std::time::{Duration, Instant};

/// Absolute deadline and caller-owned cancellation for a single inference run.
#[derive(Clone)]
pub(crate) struct InferenceControl {
    deadline: Instant,
    cancelled: Arc<std::sync::atomic::AtomicBool>,
}
impl InferenceControl {
    pub(crate) fn new(deadline: Instant, cancelled: Arc<std::sync::atomic::AtomicBool>) -> Self {
        Self {
            deadline,
            cancelled,
        }
    }
    pub(crate) fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::Acquire)
    }
    fn stopped(&self) -> bool {
        self.is_cancelled() || self.remaining().is_zero()
    }
}
fn stopped(control: Option<&InferenceControl>) -> bool {
    control.is_some_and(InferenceControl::stopped)
}
fn invocation_error(stderr: impl Into<String>) -> InvocationResult {
    InvocationResult {
        launch_failure: false,
        success: false,
        exit_code: None,
        stdout: String::new(),
        stderr: stderr.into(),
    }
}

fn control_failure() -> InvocationResult {
    invocation_error("timed out or cancelled")
}

pub(crate) type ProviderDispatchGate<'a> =
    dyn FnMut(&mut dyn FnMut() -> std::io::Result<()>) -> Option<std::io::Result<()>> + 'a;

#[cfg(unix)]
use std::os::unix::process::CommandExt;

use reqwest::Client as HttpClient;
use serde::{Deserialize, Serialize};

#[cfg(test)]
use crate::harness::definition::{BuiltinDocument, HarnessUserDocument, EMBEDDED_BUILTINS};
use crate::harness::definition::{DefinitionOrigin, ModelCapability, PromptTransport};
#[cfg(test)]
use crate::harness::registry::resolve_document;
use crate::harness::registry::HarnessCatalog;
use crate::peon;

// --- Ollama API types ---

#[derive(Deserialize)]
struct OllamaTagsResponse {
    models: Vec<OllamaModelEntry>,
}

#[derive(Deserialize)]
struct OllamaModelEntry {
    name: String,
}

#[derive(Deserialize)]
struct OllamaGenerateResponse {
    response: String,
    #[allow(dead_code)]
    done: bool,
}

// --- Enums ---

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCapacityState {
    Healthy,
    Degraded,
    Capped,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderEffectiveState {
    Healthy,
    Degraded,
    Capped,
    Unknown,
    Disabled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttemptOutcome {
    SkippedDisabled,
    SkippedCapped,
    BlockedPrivacy,
    Succeeded,
    Failed,
}

pub(crate) enum PeonProviderRunState {
    Missing,
    Disabled,
    Capped,
    Ready {
        label: String,
        state_str: &'static str,
        timeout_secs: u64,
    },
}

// --- Settings types ---

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeonSelection {
    pub provider: String,
    pub model: String,
    #[serde(
        rename = "reasoningEffort",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub reasoning_effort: Option<String>,
    #[serde(rename = "ollamaBaseUrl", default)]
    pub ollama_base_url: Option<String>,
}

pub(crate) fn normalize_peon_selection(
    selection: Option<PeonSelection>,
    valid_provider_ids: &HashSet<String>,
) -> Option<PeonSelection> {
    let mut selection = selection?;
    selection.provider = selection.provider.trim().to_string();
    selection.model = selection.model.trim().to_string();
    selection.reasoning_effort = selection
        .reasoning_effort
        .map(|effort| effort.trim().to_string())
        .filter(|effort| !effort.is_empty());
    if selection.provider.is_empty() || !valid_provider_ids.contains(&selection.provider) {
        return None;
    }
    if selection.model.is_empty() && selection.provider != "codex" {
        return None;
    }
    if selection.provider == "ollama" {
        let base_url = selection
            .ollama_base_url
            .as_deref()
            .unwrap_or_else(|| "http://127.0.0.1:11434");
        selection.ollama_base_url = normalize_ollama_base_url(base_url).ok();
        if selection.ollama_base_url.is_none() {
            return None;
        }
    } else {
        selection.ollama_base_url = None;
    }
    Some(selection)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderSettingsEntry {
    pub id: String,
    pub enabled: bool,
    #[serde(rename = "fallbackOrder")]
    pub fallback_order: usize,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(rename = "defaultState")]
    pub default_state: ProviderCapacityState,
    #[serde(rename = "overrideState")]
    pub override_state: Option<ProviderCapacityState>,
}

impl ProviderSettingsEntry {
    pub fn effective_state(&self) -> ProviderEffectiveState {
        if !self.enabled {
            return ProviderEffectiveState::Disabled;
        }
        let state = self.override_state.as_ref().unwrap_or(&self.default_state);
        match state {
            ProviderCapacityState::Healthy => ProviderEffectiveState::Healthy,
            ProviderCapacityState::Degraded => ProviderEffectiveState::Degraded,
            ProviderCapacityState::Capped => ProviderEffectiveState::Capped,
            ProviderCapacityState::Unknown => ProviderEffectiveState::Unknown,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderSettingsPayload {
    pub version: u8,
    pub revision: u64,
    #[serde(rename = "peonModel", default)]
    pub peon_model: Option<String>,
    #[serde(rename = "peonSelection", default)]
    pub peon_selection: Option<PeonSelection>,
    #[serde(rename = "ollamaBaseUrl", default = "default_ollama_base_url")]
    pub ollama_base_url: String,
    pub providers: Vec<ProviderSettingsEntry>,
}

pub(crate) fn default_ollama_base_url() -> String {
    "http://127.0.0.1:11434".to_string()
}

fn normalize_provider_model(model: Option<String>) -> Option<String> {
    model.and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

impl Default for ProviderSettingsPayload {
    fn default() -> Self {
        Self {
            version: 2,
            revision: 0,
            peon_model: None,
            peon_selection: None,
            ollama_base_url: default_ollama_base_url(),
            providers: vec![],
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ProviderApplyStatus {
    #[serde(rename = "appliedRevision")]
    pub applied_revision: Option<u64>,
    #[serde(rename = "appliedAt")]
    pub applied_at: Option<String>,
    #[serde(rename = "lastApplyError")]
    pub last_apply_error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderOperationErrorCode {
    Malformed,
    UnknownProvider,
    Unauthorized,
    ProviderFailure,
    ModelFailure,
    Timeout,
    UnsupportedCapability,
    StaleGeneration,
    VerificationRequired,
    PrivacyRevocationRequired,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderOperationError {
    pub code: ProviderOperationErrorCode,
    pub message: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProviderOperationErrorResponse {
    pub error: ProviderOperationError,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilities {
    pub connectivity: bool,
    pub model_discovery: bool,
    pub provider_default: bool,
    pub test_inference: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PeonProviderVerifyRequest {
    pub provider: String,
    #[serde(rename = "ollamaBaseUrl", alias = "baseUrl", default)]
    pub ollama_base_url: Option<String>,
    #[serde(default)]
    pub generation: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct PeonProviderVerificationResponse {
    pub ok: bool,
    pub provider: String,
    pub capabilities: ProviderCapabilities,
    pub models: Vec<String>,
    #[serde(rename = "modelOptions")]
    pub model_options: Vec<ProviderModelOption>,
    #[serde(rename = "ollamaBaseUrl")]
    pub ollama_base_url: Option<String>,
    pub generation: u64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PeonTestAndApplyRequest {
    pub selection: PeonSelection,
    pub generation: u64,
    /// Restoring a persisted selection must not depend on the model's
    /// nondeterministic inference output (issue #444): the selection was
    /// smoke-tested when the user saved it. Only the restore path sets this.
    #[serde(rename = "skipTest", default)]
    pub skip_test: bool,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct PeonAppliedState {
    pub provider: Option<String>,
    pub model: Option<String>,
    #[serde(rename = "reasoningEffort")]
    pub reasoning_effort: Option<String>,
    #[serde(rename = "ollamaBaseUrl")]
    pub ollama_base_url: Option<String>,
    #[serde(rename = "appliedAt")]
    pub applied_at: Option<String>,
    #[serde(rename = "connectionRevision")]
    pub connection_revision: u64,
}

/// Qualified transport details for a Peon privacy route (direct Ollama HTTP or CLI process).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PeonPrivacyTransport {
    Ollama {
        origin: String,
    },
    Cli {
        command: String,
        default_args: Vec<String>,
        model_arg_template: Option<String>,
        supports_model: bool,
        prompt_transport: PromptTransport,
        reasoning_effort: Option<String>,
        reasoning_effort_args: Vec<String>,
    },
}

/// Exact model/route snapshot, not a persisted grant or admission token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PeonPrivacySelection {
    pub(crate) provider: String,
    pub(crate) model: String,
    pub(crate) explicit_model: Option<String>,
    pub(crate) transport: PeonPrivacyTransport,
    pub(crate) connection_revision: u64,
    pub(crate) settings_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SelectionFingerprint {
    provider: String,
    connection: Option<String>,
}

#[derive(Clone, Debug)]
struct SuccessfulVerification {
    generation: u64,
    fingerprint: SelectionFingerprint,
}

#[derive(Default)]
struct ProviderOperationState {
    latest_generation: u64,
    verification: Option<SuccessfulVerification>,
    applied: PeonAppliedState,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OllamaVerificationStatus {
    Connected,
    ConnectedEmpty,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OllamaVerificationReasonCode {
    Connected,
    NoModelsReturned,
    AllModelsFiltered,
    InvalidUrl,
    Unauthorized,
    Unreachable,
    Timeout,
    HttpError,
    ParseError,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OllamaVerificationResponse {
    pub ok: bool,
    #[serde(rename = "normalizedBaseUrl")]
    pub normalized_base_url: String,
    pub status: OllamaVerificationStatus,
    #[serde(rename = "reasonCode")]
    pub reason_code: OllamaVerificationReasonCode,
    #[serde(rename = "httpStatus")]
    pub http_status: Option<u16>,
    pub models: Vec<String>,
    #[serde(rename = "excludedModels")]
    pub excluded_models: Vec<String>,
    pub diagnostic: Option<String>,
}

pub(crate) fn normalize_ollama_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let parsed = reqwest::Url::parse(trimmed).map_err(|_| "invalid Ollama URL".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Ollama URL must start with http:// or https://".to_string());
    }
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err("Ollama URL must be origin-only with no path, query, or fragment".to_string());
    }
    Ok(parsed.origin().unicode_serialization())
}

pub(crate) fn filter_peon_candidate_models(mut models: Vec<String>) -> (Vec<String>, Vec<String>) {
    models.sort();
    let (excluded, included): (Vec<_>, Vec<_>) = models.into_iter().partition(|name| {
        let lower = name.to_ascii_lowercase();
        lower.contains("embed") || lower.contains("embedding")
    });
    (included, excluded)
}

#[derive(Clone, Debug, Deserialize)]
pub struct OllamaVerifyRequest {
    #[serde(rename = "baseUrl")]
    pub base_url: String,
}

fn build_ollama_verification_response(
    normalized_base_url: String,
    raw_models: Vec<String>,
) -> OllamaVerificationResponse {
    let (models, excluded_models) = filter_peon_candidate_models(raw_models);
    let reason_code = if models.is_empty() {
        if excluded_models.is_empty() {
            OllamaVerificationReasonCode::NoModelsReturned
        } else {
            OllamaVerificationReasonCode::AllModelsFiltered
        }
    } else {
        OllamaVerificationReasonCode::Connected
    };
    let status = if models.is_empty() {
        OllamaVerificationStatus::ConnectedEmpty
    } else {
        OllamaVerificationStatus::Connected
    };

    OllamaVerificationResponse {
        ok: true,
        normalized_base_url,
        status,
        reason_code,
        http_status: Some(200),
        models,
        excluded_models,
        diagnostic: None,
    }
}

fn failed_ollama_verification(
    normalized_base_url: String,
    error: reqwest::Error,
) -> OllamaVerificationResponse {
    let (reason_code, diagnostic) = if error.is_connect() {
        (
            OllamaVerificationReasonCode::Unreachable,
            format!("Ollama endpoint unreachable at {normalized_base_url}"),
        )
    } else if error.is_timeout() {
        (
            OllamaVerificationReasonCode::Timeout,
            "Ollama request timed out".to_string(),
        )
    } else {
        (
            OllamaVerificationReasonCode::HttpError,
            format!("Ollama request failed: {error}"),
        )
    };

    OllamaVerificationResponse {
        ok: false,
        normalized_base_url,
        status: OllamaVerificationStatus::Failed,
        reason_code,
        http_status: None,
        models: vec![],
        excluded_models: vec![],
        diagnostic: Some(diagnostic),
    }
}

// --- Registry types ---

const CODEX_APP_SERVER_ARGS: [&str; 2] = ["app-server", "--stdio"];

#[derive(Clone, Debug)]
pub struct ProviderDefinition {
    pub id: String,
    pub label: String,
    pub command: String,
    pub default_args: Vec<String>,
    pub model_arg_template: Option<String>,
    pub supports_model: bool,
    pub timeout_secs: u64,
    pub prompt_transport: PromptTransport,
    pub reasoning_effort_args: Vec<String>,
    pub(crate) model_discovery: Option<ModelCapability>,
}

impl ProviderDefinition {
    pub(crate) fn supports_model_discovery(&self) -> bool {
        match &self.model_discovery {
            Some(ModelCapability::Static { models }) => !models.is_empty(),
            Some(ModelCapability::Command { command, .. }) => !command.trim().is_empty(),
            Some(ModelCapability::CodexAppServer) => self.codex_app_server_command().is_some(),
            Some(ModelCapability::Http) => true,
            None => false,
        }
    }

    pub(crate) fn is_codex_app_server(&self) -> bool {
        matches!(self.model_discovery, Some(ModelCapability::CodexAppServer))
    }

    #[cfg(test)]
    pub(crate) fn is_http_model_discovery(&self) -> bool {
        matches!(self.model_discovery, Some(ModelCapability::Http))
    }

    pub(crate) fn static_models(&self) -> &[String] {
        match &self.model_discovery {
            Some(ModelCapability::Static { models }) => models.as_slice(),
            _ => &[],
        }
    }

    pub(crate) fn codex_app_server_command(&self) -> Option<&str> {
        self.is_codex_app_server()
            .then_some(self.command.as_str())
            .filter(|command| !command.trim().is_empty())
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderReasoningEffort {
    pub id: String,
    pub description: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelOption {
    pub id: String,
    pub display_name: String,
    pub reasoning_efforts: Vec<ProviderReasoningEffort>,
    pub default_reasoning_effort: Option<String>,
}

fn parse_codex_model_list(payload: &str) -> Result<Vec<ProviderModelOption>, String> {
    let value: serde_json::Value = serde_json::from_str(payload)
        .map_err(|error| format!("failed to parse Codex app-server response: {error}"))?;
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Codex app-server returned an error");
        return Err(message.to_string());
    }
    let data = value
        .get("result")
        .and_then(|result| result.get("data"))
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "Codex app-server response did not contain model data".to_string())?;
    data.iter()
        .map(|entry| {
            let id = entry
                .get("id")
                .or_else(|| entry.get("model"))
                .and_then(serde_json::Value::as_str)
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(|| "Codex model entry did not contain an id".to_string())?
                .to_string();
            let display_name = entry
                .get("displayName")
                .and_then(serde_json::Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(&id)
                .to_string();
            let reasoning_efforts = entry
                .get("supportedReasoningEfforts")
                .and_then(serde_json::Value::as_array)
                .unwrap_or(&Vec::new())
                .iter()
                .filter_map(|effort| {
                    let id = effort.get("reasoningEffort")?.as_str()?.to_string();
                    Some(ProviderReasoningEffort {
                        id,
                        description: effort
                            .get("description")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect();
            let default_reasoning_effort = entry
                .get("defaultReasoningEffort")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            Ok(ProviderModelOption {
                id,
                display_name,
                reasoning_efforts,
                default_reasoning_effort,
            })
        })
        .collect()
}

pub(crate) fn supports_inference_definition(definition: &ProviderDefinition) -> bool {
    native_inference::NativeProfile::from_provider_definition(definition).is_some()
}

pub(crate) fn simple_model_options(models: Vec<String>) -> Vec<ProviderModelOption> {
    models
        .into_iter()
        .map(|id| ProviderModelOption {
            display_name: id.clone(),
            id,
            reasoning_efforts: Vec::new(),
            default_reasoning_effort: None,
        })
        .collect()
}

const ANTIGRAVITY_MODEL_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(10);

fn antigravity_fallback_display_name(id: &str) -> &str {
    match id {
        "gemini-pro-orchestrator-neon" => "Orchestrator (Neon)",
        "gemini-pro-orchestrator" => "Orchestrator (Carbon)",
        "gemini-pro-orchestrator-argon" => "Orchestrator (Argon)",
        _ => id,
    }
}

pub(crate) fn antigravity_fallback_model_options(models: Vec<String>) -> Vec<ProviderModelOption> {
    models
        .into_iter()
        .map(|id| {
            let display_name = antigravity_fallback_display_name(&id).to_owned();
            ProviderModelOption {
                id,
                display_name,
                reasoning_efforts: Vec::new(),
                default_reasoning_effort: None,
            }
        })
        .collect()
}

fn is_valid_antigravity_model_id(token: &str) -> bool {
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':'))
        && !token.ends_with(':')
        && (token.contains('-') || token.contains('.') || token.contains('/'))
}

fn strip_ansi_csi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            let _ = chars.next();
            for seq_ch in chars.by_ref() {
                if ('@'..='~').contains(&seq_ch) {
                    break;
                }
            }
            continue;
        }
        out.push(ch);
    }
    out
}

pub(crate) fn parse_antigravity_models_output(
    stdout: &str,
) -> Result<Vec<ProviderModelOption>, String> {
    let mut seen = HashSet::new();
    let mut options = Vec::new();
    for raw_line in stdout.lines() {
        let stripped = strip_ansi_csi(raw_line);
        let line = stripped
            .trim_end_matches('\r')
            .rsplit('\r')
            .next()
            .unwrap_or(&stripped)
            .trim();
        if line.is_empty() {
            continue;
        }
        let delimiter = match (line.find('\t'), line.find("  ")) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let parsed = if let Some(split_idx) = delimiter {
            let id = line[..split_idx].trim();
            let display_name = line[split_idx..].trim();
            if is_valid_antigravity_model_id(id)
                && !id.contains(char::is_whitespace)
                && !display_name.is_empty()
            {
                Some((id.to_owned(), display_name.to_owned()))
            } else {
                None
            }
        } else if !line.contains(char::is_whitespace) && is_valid_antigravity_model_id(line) {
            Some((line.to_owned(), line.to_owned()))
        } else {
            None
        };

        if let Some((id, display_name)) = parsed {
            if seen.insert(id.clone()) {
                options.push(ProviderModelOption {
                    id,
                    display_name,
                    reasoning_efforts: Vec::new(),
                    default_reasoning_effort: None,
                });
            }
        }
    }
    if options.is_empty() {
        return Err("antigravity model list was empty".into());
    }
    Ok(options)
}

pub(crate) fn discover_antigravity_session_models(
    executable: &str,
) -> Result<Vec<ProviderModelOption>, String> {
    discover_antigravity_session_models_with_timeout(
        executable,
        ANTIGRAVITY_MODEL_DISCOVERY_TIMEOUT,
    )
}

fn discover_antigravity_session_models_with_timeout(
    executable: &str,
    timeout: Duration,
) -> Result<Vec<ProviderModelOption>, String> {
    let mut command = harness_provider_command(executable);
    command
        .arg("models")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(unix)]
    command.process_group(0);

    #[cfg(windows)]
    let job = {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_SUSPENDED);
        windows_process::ProcessJob::new()
            .map_err(|error| format!("failed to prepare {executable} job: {error}"))?
    };

    let mut child = command
        .spawn()
        .map_err(|error| format!("failed to run {executable}: {error}"))?;

    let terminate_child = |child: &mut std::process::Child| {
        #[cfg(unix)]
        kill_owned_process_group(child);
        #[cfg(windows)]
        {
            let _ = job.terminate();
            let _ = child.kill();
        }
        #[cfg(not(any(unix, windows)))]
        let _ = child.kill();
        let _ = child.wait();
    };

    #[cfg(windows)]
    if let Err(error) = job.attach_and_resume_with(&child, || Ok(())) {
        terminate_child(&mut child);
        return Err(format!("failed to start {executable}: {error}"));
    }

    let Some(mut child_stdout) = child.stdout.take() else {
        terminate_child(&mut child);
        return Err(format!("{executable} stdout was unavailable"));
    };
    let Some(mut child_stderr) = child.stderr.take() else {
        terminate_child(&mut child);
        return Err(format!("{executable} stderr was unavailable"));
    };

    let (out_tx, out_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = out_tx.send(read_limited(&mut child_stdout));
    });
    let (err_tx, err_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = err_tx.send(read_limited(&mut child_stderr));
    });

    let deadline = Instant::now() + timeout;
    let observed = loop {
        match observe_exit(&mut child) {
            Ok(Some(observed)) => break observed,
            Ok(None) => {
                if Instant::now() >= deadline {
                    terminate_child(&mut child);
                    return Err(format!("{executable} models timed out"));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                terminate_child(&mut child);
                return Err(format!("failed to wait on {executable}: {error}"));
            }
        }
    };

    // Terminate any lingering background helpers in the process group / Job
    // before reaping the leader so stdout/stderr readers observe EOF promptly.
    terminate_child(&mut child);

    if observed.code != Some(0) {
        let stderr = err_rx
            .recv_timeout(remaining_until(deadline))
            .ok()
            .and_then(Result::ok)
            .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
            .unwrap_or_default();
        return Err(if stderr.is_empty() {
            match observed.code {
                Some(code) => format!("{executable} models exited with status {code}"),
                None => format!("{executable} models terminated by signal"),
            }
        } else {
            stderr
        });
    }

    let stdout_bytes = match out_rx.recv_timeout(remaining_until(deadline)) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(error)) => {
            return Err(format!("failed to read {executable} output: {error}"));
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            return Err(format!("{executable} models timed out"));
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            return Err(format!("failed to read {executable} output"));
        }
    };

    let stdout = String::from_utf8_lossy(&stdout_bytes);
    parse_antigravity_models_output(&stdout)
}

pub fn builtin_provider_registry() -> Vec<ProviderDefinition> {
    let ollama = native_inference::NativeProfile::Ollama;
    vec![ProviderDefinition {
        id: ollama.id().into(),
        label: ollama.label().into(),
        command: String::new(),
        default_args: vec![],
        model_arg_template: None,
        supports_model: false,
        timeout_secs: 30,
        prompt_transport: PromptTransport::Stdin,
        reasoning_effort_args: vec![],
        model_discovery: ollama.model_discovery(),
    }]
}

// --- Runtime types ---

#[derive(Clone, Debug, Default, Serialize)]
pub struct ProviderRuntimeEntry {
    #[serde(skip)]
    pub provider_model: Option<String>,
    #[serde(rename = "lastErrorSummary")]
    pub last_error_summary: Option<String>,
    #[serde(rename = "resetHint")]
    pub reset_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderObservation {
    #[serde(rename = "providerId")]
    pub provider_id: String,
    #[serde(rename = "providerLabel")]
    pub provider_label: String,
    #[serde(rename = "providerModel")]
    pub provider_model: Option<String>,
    #[serde(rename = "providerState")]
    pub provider_state: String,
}

pub struct AttemptRecord {
    #[allow(dead_code)]
    pub provider_id: String,
    #[allow(dead_code)]
    pub outcome: AttemptOutcome,
}

pub struct ProviderRunResult {
    pub inference: Option<peon::PeonInference>,
    pub observation: Option<ProviderObservation>,
    #[allow(dead_code)]
    pub attempts: Vec<AttemptRecord>,
    #[allow(dead_code)]
    pub runtime: HashMap<String, ProviderRuntimeEntry>,
}

// --- GET /providers response type ---

#[derive(Serialize)]
pub struct ProviderEntry {
    pub id: String,
    #[serde(rename = "inferenceOnly")]
    pub inference_only: bool,
    pub label: String,
    pub origin: String,
    #[serde(rename = "harnessId", skip_serializing_if = "Option::is_none")]
    pub harness_id: Option<String>,
    pub enabled: bool,
    #[serde(rename = "fallbackOrder")]
    pub fallback_order: usize,
    #[serde(rename = "effectiveState")]
    pub effective_state: String,
    pub runtime: ProviderRuntimeEntry,
}

#[derive(Serialize)]
pub struct ProvidersResponse {
    pub providers: Vec<ProviderEntry>,
    #[serde(rename = "appliedRevision")]
    pub applied_revision: Option<u64>,
}

// --- Invocation abstraction ---

pub(crate) struct InvocationResult {
    launch_failure: bool,
    pub(crate) success: bool,
    #[cfg_attr(not(any(test, all(windows, target_arch = "x86_64"))), allow(dead_code))]
    exit_code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

const MAX_PROVIDER_OUTPUT_BYTES: usize = 64 * 1024;
const PROMPT_WRITE_EXIT_GRACE: Duration = Duration::from_millis(250);

fn read_limited(reader: &mut impl Read) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            return Ok(bytes);
        }
        if bytes.len().saturating_add(count) > MAX_PROVIDER_OUTPUT_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "provider output exceeded {} bytes",
                    MAX_PROVIDER_OUTPUT_BYTES
                ),
            ));
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
}

fn block_on_http<F: std::future::Future>(f: F) -> F::Output {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => handle.block_on(f),
        Err(_) => {
            let rt =
                tokio::runtime::Runtime::new().expect("failed to create tokio runtime for HTTP");
            rt.block_on(f)
        }
    }
}

#[cfg(test)]
pub(crate) mod custom_inference;
mod inference;
pub(crate) use inference::valid_native_model;
pub(crate) mod native_inference;
#[cfg(windows)]
mod windows_process;

/// Freeze login/configuration environment without sidecar or shell capabilities.
pub(crate) fn set_inference_environment(command: &mut Command) {
    command.env_clear();
    for (key, value) in std::env::vars_os() {
        let normalized = key.to_string_lossy().to_ascii_uppercase();
        if !normalized.starts_with("ORKWORKS_")
            && !matches!(normalized.as_str(), "BASH_ENV" | "ENV")
        {
            command.env(key, value);
        }
    }
}

struct ProviderRunRequest<'a> {
    id: &'a str,
    command: &'a str,
    args: &'a [String],
    prompt: &'a str,
    timeout_secs: u64,
    model: Option<&'a str>,
    connection: Option<&'a str>,
}

trait ProviderRunner: Send + Sync {
    #[cfg(test)]
    fn uses_fake_provider(&self, _id: &str) -> bool {
        false
    }

    fn run_prepared(
        &self,
        _id: &str,
        _command: &mut Command,
        _prompt: &str,
        _timeout_secs: u64,
        _model: Option<&str>,
    ) -> InvocationResult {
        InvocationResult {
            launch_failure: false,
            success: false,
            exit_code: None,
            stdout: String::new(),
            stderr: "runner does not support isolated inference".into(),
        }
    }
    #[cfg(test)]
    fn run_prepared_with_dispatch_gate(
        &self,
        id: &str,
        command: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        model: Option<&str>,
        gate: &mut ProviderDispatchGate<'_>,
    ) -> InvocationResult {
        let mut entered = false;
        let mut start = || {
            entered = true;
            Ok(())
        };
        if gate(&mut start).is_none() || !entered {
            return InvocationResult {
                launch_failure: false,
                success: false,
                exit_code: None,
                stdout: String::new(),
                stderr: "workspace changed before provider dispatch".into(),
            };
        }
        self.run_prepared(id, command, prompt, timeout_secs, model)
    }
    #[cfg(test)]
    fn run_prepared_controlled(
        &self,
        _id: &str,
        _command: &mut Command,
        _prompt: &str,
        _timeout_secs: u64,
        _model: Option<&str>,
        _gate: &mut ProviderDispatchGate<'_>,
        _control: &InferenceControl,
    ) -> InvocationResult {
        InvocationResult {
            stderr: "unsupported controlled inference runner".into(),
            ..control_failure()
        }
    }
    #[cfg(test)]
    fn run_connection_controlled(
        &self,
        _id: &str,
        _prompt: &str,
        _timeout_secs: u64,
        _model: Option<&str>,
        _connection: Option<&str>,
        _gate: &mut ProviderDispatchGate<'_>,
        _control: &InferenceControl,
    ) -> InvocationResult {
        InvocationResult {
            stderr: "unsupported controlled inference runner".into(),
            ..control_failure()
        }
    }
    fn run(
        &self,
        id: &str,
        command: &str,
        args: &[String],
        prompt: &str,
        timeout_secs: u64,
        model: Option<&str>,
    ) -> InvocationResult;

    fn run_with_connection(&self, request: ProviderRunRequest<'_>) -> InvocationResult {
        self.run(
            request.id,
            request.command,
            request.args,
            request.prompt,
            request.timeout_secs,
            request.model,
        )
    }

    #[cfg(test)]
    fn run_with_connection_and_dispatch_gate(
        &self,
        id: &str,
        command: &str,
        args: &[String],
        prompt: &str,
        timeout_secs: u64,
        model: Option<&str>,
        connection: Option<&str>,
        gate: &mut ProviderDispatchGate<'_>,
    ) -> InvocationResult {
        let mut entered = false;
        let mut start = || {
            entered = true;
            Ok(())
        };
        if gate(&mut start).is_none() || !entered {
            return invocation_error("workspace changed before provider dispatch");
        }
        self.run_with_connection(ProviderRunRequest {
            id,
            command,
            args,
            prompt,
            timeout_secs,
            model,
            connection,
        })
    }
}

struct CompositeRunner {
    process: ProcessRunner,
    http: HttpRunner,
}

impl ProviderRunner for CompositeRunner {
    fn run_prepared(
        &self,
        id: &str,
        command: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        model: Option<&str>,
    ) -> InvocationResult {
        self.process
            .run_prepared(id, command, prompt, timeout_secs, model)
    }
    #[cfg(test)]
    fn run_prepared_with_dispatch_gate(
        &self,
        id: &str,
        command: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        model: Option<&str>,
        gate: &mut ProviderDispatchGate<'_>,
    ) -> InvocationResult {
        ProviderRunner::run_prepared_with_dispatch_gate(
            &self.process,
            id,
            command,
            prompt,
            timeout_secs,
            model,
            gate,
        )
    }
    #[cfg(test)]
    fn run_prepared_controlled(
        &self,
        id: &str,
        command: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        model: Option<&str>,
        gate: &mut ProviderDispatchGate<'_>,
        control: &InferenceControl,
    ) -> InvocationResult {
        self.process.run_prepared_controlled(
            id,
            command,
            prompt,
            timeout_secs,
            model,
            gate,
            control,
        )
    }
    #[cfg(test)]
    fn run_connection_controlled(
        &self,
        id: &str,
        prompt: &str,
        timeout_secs: u64,
        model: Option<&str>,
        connection: Option<&str>,
        gate: &mut ProviderDispatchGate<'_>,
        control: &InferenceControl,
    ) -> InvocationResult {
        if id != "ollama" {
            return control_failure();
        }
        self.http.run_at_with_dispatch_gate(
            HttpRunRequest {
                id,
                prompt,
                timeout_secs,
                model,
                connection,
            },
            Some(gate),
            Some(control),
        )
    }
    fn run(
        &self,
        id: &str,
        command: &str,
        args: &[String],
        prompt: &str,
        timeout_secs: u64,
        model: Option<&str>,
    ) -> InvocationResult {
        match id {
            "ollama" => self
                .http
                .run(id, command, args, prompt, timeout_secs, model),
            _ => self
                .process
                .run(id, command, args, prompt, timeout_secs, model),
        }
    }

    fn run_with_connection(&self, request: ProviderRunRequest<'_>) -> InvocationResult {
        match request.id {
            "ollama" => self.http.run_at(HttpRunRequest {
                id: request.id,
                prompt: request.prompt,
                timeout_secs: request.timeout_secs,
                model: request.model,
                connection: request.connection,
            }),
            _ => self.process.run(
                request.id,
                request.command,
                request.args,
                request.prompt,
                request.timeout_secs,
                request.model,
            ),
        }
    }

    #[cfg(test)]
    fn run_with_connection_and_dispatch_gate(
        &self,
        id: &str,
        command: &str,
        _args: &[String],
        prompt: &str,
        timeout_secs: u64,
        model: Option<&str>,
        connection: Option<&str>,
        gate: &mut ProviderDispatchGate<'_>,
    ) -> InvocationResult {
        match id {
            "ollama" => self.http.run_at_with_dispatch_gate(
                HttpRunRequest {
                    id,
                    prompt,
                    timeout_secs,
                    model,
                    connection,
                },
                Some(gate),
                None,
            ),
            _ => ProviderRunner::run_prepared_with_dispatch_gate(
                &self.process,
                id,
                &mut Command::new(command),
                prompt,
                timeout_secs,
                model,
                gate,
            ),
        }
    }
}

struct ProcessRunner;

fn harness_provider_command(command: &str) -> Command {
    let mut command = resolve_harness_provider_command(command);
    crate::probe_process::withhold_sidecar_environment(&mut command);
    command
}

#[tokio::test]
async fn harness_provider_commands_do_not_receive_sidecar_tokens() {
    let _token = crate::test_support::open_plan_token::set("provider-secret").await;
    let command = harness_provider_command("codex");
    assert!(command
        .get_envs()
        .any(|(key, value)| key == "ORKWORKS_OPEN_PLAN_TOKEN" && value.is_none()));
}

fn resolve_harness_provider_command(command: &str) -> Command {
    // Only bare names participate in PATH lookup. Keep explicit relative paths intact.
    #[cfg(windows)]
    if std::path::Path::new(command).file_name() == Some(std::ffi::OsStr::new(command)) {
        if let Some(tool) = crate::harness::detect::probe_installed_tool(command) {
            return Command::new(tool.executable);
        }
    }
    Command::new(command)
}

enum ProcessOutcome {
    Finished(InvocationResult),
    TimedOut,
}

fn remaining_until(deadline: std::time::Instant) -> Duration {
    deadline.saturating_duration_since(std::time::Instant::now())
}

/// A finished child, seen before the runner is done with its process tree.
struct ObservedExit {
    /// `None` when a signal ended the child.
    code: Option<i32>,
}

// Keep the group leader unreaped until cleanup is over. Its PID cannot be
// reused before then, so group termination still targets this child.
#[cfg(unix)]
fn observe_exit(child: &mut std::process::Child) -> std::io::Result<Option<ObservedExit>> {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        libc::waitid(
            libc::P_PID,
            child.id() as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if rc == -1 {
        return Err(std::io::Error::last_os_error());
    }
    if unsafe { info.si_pid() } == 0 {
        return Ok(None);
    }
    // macOS can report more than the low eight bits that `ExitStatus` keeps.
    let code = (info.si_code == libc::CLD_EXITED).then(|| unsafe { info.si_status() } & 0xff);
    Ok(Some(ObservedExit { code }))
}

// Reaping is harmless here: Windows cleanup goes through the Job object.
#[cfg(not(unix))]
fn observe_exit(child: &mut std::process::Child) -> std::io::Result<Option<ObservedExit>> {
    child.try_wait().map(|status| {
        status.map(|status| ObservedExit {
            code: status.code(),
        })
    })
}

/// Kills the child's process group unless something else already reaped the
/// child. Its number may then belong to an unrelated group.
#[cfg(unix)]
fn kill_owned_process_group(child: &mut std::process::Child) {
    if observe_exit(child).is_err_and(|error| error.raw_os_error() == Some(libc::ECHILD)) {
        return;
    }
    let _ = unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
}

fn join_until(thread: std::thread::JoinHandle<()>, deadline: std::time::Instant) -> bool {
    while !thread.is_finished() {
        let remaining = remaining_until(deadline);
        if remaining.is_zero() {
            return false;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
    thread.join().is_ok()
}

#[test]
fn process_cleanup_does_not_join_a_pipe_thread_past_its_deadline() {
    let thread = std::thread::spawn(|| std::thread::sleep(Duration::from_millis(100)));
    assert!(!join_until(thread, std::time::Instant::now()));
}

#[cfg(unix)]
#[test]
fn controlled_process_does_not_spawn_after_cancellation() {
    use std::sync::atomic::AtomicBool;
    let marker = tempfile::tempdir().unwrap();
    let path = marker.path().join("spawned");
    let mut command = Command::new("sh");
    command.arg("-c").arg("touch \"$1\"").arg("sh").arg(&path);
    let control = InferenceControl::new(
        std::time::Instant::now() + Duration::from_secs(5),
        Arc::new(AtomicBool::new(true)),
    );
    let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());
    let result = ProviderRunner::run_prepared_controlled(
        &ProcessRunner,
        "test",
        &mut command,
        "",
        5,
        None,
        &mut gate,
        &control,
    );
    assert!(!result.success);
    assert!(!path.exists());
}

#[cfg(unix)]
#[test]
fn controlled_process_interrupts_child_wait_and_backpressured_stdin() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for prompt in [String::new(), "x".repeat(4 * 1024 * 1024)] {
        let marker = tempfile::tempdir().unwrap();
        let path = marker.path().join("started");
        let cancelled = Arc::new(AtomicBool::new(false));
        let control =
            InferenceControl::new(Instant::now() + Duration::from_secs(10), cancelled.clone());
        let path_for_child = path.clone();
        let worker = std::thread::spawn(move || {
            let mut command = Command::new("sh");
            command
                .arg("-c")
                .arg("echo $$ > \"$1\"; exec sleep 30")
                .arg("sh")
                .arg(path_for_child);
            let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());
            ProcessRunner.run_prepared_controlled(
                "test",
                &mut command,
                &prompt,
                30,
                None,
                &mut gate,
                &control,
            )
        });
        let limit = Instant::now() + Duration::from_secs(3);
        while !path.exists() && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(5));
        }
        let pid: libc::pid_t = loop {
            if let Ok(value) = std::fs::read_to_string(&path) {
                if let Ok(pid) = value.trim().parse() {
                    break pid;
                }
            }
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(5));
        };
        cancelled.store(true, Ordering::Release);
        let started = Instant::now();
        assert!(!worker.join().unwrap().success);
        assert!(started.elapsed() < Duration::from_secs(3));
        let mut status = 0;
        assert_eq!(
            unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) },
            -1
        );
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
    }
}

#[cfg(unix)]
#[test]
fn controlled_process_interrupts_inherited_output_pipes_and_deadline() {
    let mut command = Command::new("sh");
    command.args(["-c", "sleep 30 & exit 0"]);
    let control = InferenceControl::new(
        Instant::now() + Duration::from_millis(150),
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
    );
    let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());
    let started = Instant::now();
    let result = ProcessRunner.run_prepared_controlled(
        "test",
        &mut command,
        "",
        30,
        None,
        &mut gate,
        &control,
    );
    assert!(!result.success);
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[cfg(unix)]
#[test]
fn controlled_process_retains_caller_until_inherited_pipe_closes() {
    let mut command = Command::new("python3");
    command.args([
        "-c",
        "import os,time
pid=os.fork()
if pid == 0:
 os.setsid()
 time.sleep(1.5)
 os._exit(0)
time.sleep(0.1)
os._exit(0)",
    ]);
    let control = InferenceControl::new(
        Instant::now() + Duration::from_millis(300),
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
    );
    let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());
    let started = Instant::now();
    let result = ProcessRunner.run_prepared_controlled(
        "test",
        &mut command,
        "",
        10,
        None,
        &mut gate,
        &control,
    );
    assert!(!result.success);
    assert!(started.elapsed() >= Duration::from_secs(1));
}

#[test]
fn controlled_http_cancels_body_wait_and_respects_dispatch_gate() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let runner = HttpRunner {
        settings: Arc::new(RwLock::new(ProviderSettingsPayload::default())),
    };
    let control = InferenceControl::new(
        Instant::now() + Duration::from_secs(5),
        Arc::new(AtomicBool::new(false)),
    );
    let mut denied = |_start: &mut dyn FnMut() -> std::io::Result<()>| None;
    assert!(
        !runner
            .run_at_with_dispatch_gate(
                HttpRunRequest {
                    id: "ollama",
                    prompt: "prompt",
                    timeout_secs: 5,
                    model: Some("model"),
                    connection: Some(&url),
                },
                Some(&mut denied),
                Some(&control),
            )
            .success
    );
    listener.set_nonblocking(true).unwrap();
    assert!(matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
    listener.set_nonblocking(false).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        let _ = stream.read(&mut request).unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{")
            .unwrap();
        tx.send(()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut b = [0; 1];
        let _ = stream.read(&mut b);
    });
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = cancelled.clone();
    let cancel = std::thread::spawn(move || {
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        flag.store(true, Ordering::Release);
    });
    let control = InferenceControl::new(Instant::now() + Duration::from_secs(5), cancelled);
    let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());
    let started = Instant::now();
    assert!(
        !runner
            .run_at_with_dispatch_gate(
                HttpRunRequest {
                    id: "ollama",
                    prompt: "prompt",
                    timeout_secs: 5,
                    model: Some("model"),
                    connection: Some(&url),
                },
                Some(&mut gate),
                Some(&control),
            )
            .success
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    cancel.join().unwrap();
    server.join().unwrap();
}

#[cfg(unix)]
#[test]
fn process_runner_preserves_the_child_exit_code() {
    let mut command = Command::new("sh");
    command.args(["-c", "exit 17"]);

    let result = ProcessRunner.run_prepared("codex", &mut command, "", 2, None);

    assert!(!result.success);
    assert_eq!(result.exit_code, Some(17));
}

#[cfg(unix)]
#[test]
fn process_runner_preserves_nonzero_exit_code_when_output_capture_fails() {
    let mut command = Command::new("sh");
    command.args(["-c", "head -c 65537 /dev/zero; exit 17"]);

    let result = ProcessRunner.run_prepared("codex", &mut command, "", 2, None);

    assert!(!result.success);
    assert_eq!(result.exit_code, Some(17));
    assert!(result.stderr.contains("provider output exceeded"));
}

impl ProviderRunner for ProcessRunner {
    #[cfg(test)]
    fn run_prepared_controlled(
        &self,
        _id: &str,
        command: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        _model: Option<&str>,
        gate: &mut ProviderDispatchGate<'_>,
        control: &InferenceControl,
    ) -> InvocationResult {
        self.run_prepared_with_control_and_gate(
            command,
            PreparedProcessOptions {
                prompt,
                timeout_secs,
                strict_stdout: false,
                control: Some(control),
                verify_child: None,
            },
            gate,
        )
    }
    fn run(
        &self,
        id: &str,
        command: &str,
        args: &[String],
        prompt: &str,
        timeout_secs: u64,
        _model: Option<&str>,
    ) -> InvocationResult {
        let mut cmd = harness_provider_command(command);
        for arg in args {
            cmd.arg(arg);
        }
        self.run_prepared(id, &mut cmd, prompt, timeout_secs, _model)
    }

    fn run_prepared(
        &self,
        _id: &str,
        cmd: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        _model: Option<&str>,
    ) -> InvocationResult {
        match self.run_prepared_with_encoding(cmd, prompt, timeout_secs, false) {
            ProcessOutcome::Finished(result) => result,
            ProcessOutcome::TimedOut => InvocationResult {
                launch_failure: false,
                success: false,
                exit_code: None,
                stdout: String::new(),
                stderr: "timed out".into(),
            },
        }
    }

    #[cfg(test)]
    fn run_prepared_with_dispatch_gate(
        &self,
        _id: &str,
        command: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        _model: Option<&str>,
        gate: &mut ProviderDispatchGate<'_>,
    ) -> InvocationResult {
        ProcessRunner::run_prepared_with_dispatch_gate(
            self,
            command,
            prompt,
            timeout_secs,
            false,
            gate,
        )
    }
}

pub(super) struct PreparedProcessOptions<'a> {
    pub(super) prompt: &'a str,
    pub(super) timeout_secs: u64,
    pub(super) strict_stdout: bool,
    pub(super) control: Option<&'a InferenceControl>,
    pub(super) verify_child: Option<&'a dyn Fn(&std::process::Child) -> std::io::Result<()>>,
}

fn reap_terminated_child(child: &mut std::process::Child, control: Option<&InferenceControl>) {
    if control.is_some() {
        let _ = child.wait();
    } else {
        let cleanup_deadline = std::time::Instant::now() + Duration::from_secs(1);
        while matches!(child.try_wait(), Ok(None)) && !remaining_until(cleanup_deadline).is_zero() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn spawn_capture_threads(child: &mut std::process::Child) -> CaptureThreads {
    let (tx, rx) = std::sync::mpsc::channel();
    let stdout = child.stdout.take().map(|mut stdout| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let result = read_limited(&mut stdout);
            let _ = tx.send((true, result));
        })
    });
    let stderr = child.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let result = read_limited(&mut stderr);
            let _ = tx.send((false, result));
        })
    });
    CaptureThreads { stdout, stderr, rx }
}

fn decode_process_stdout(stdout: Vec<u8>, strict_stdout: bool) -> Result<String, ProcessOutcome> {
    if !strict_stdout {
        return Ok(String::from_utf8_lossy(&stdout).into_owned());
    }
    String::from_utf8(stdout)
        .map_err(|_| failed_outcome("provider stdout is not UTF-8".into(), None))
}

impl ProcessRunner {
    #[cfg(all(windows, target_arch = "x86_64"))]
    fn run_verified_prepared(
        &self,
        cmd: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        gate: &mut ProviderDispatchGate<'_>,
        control: Option<&InferenceControl>,
        verify_child: &dyn Fn(&std::process::Child) -> std::io::Result<()>,
    ) -> InvocationResult {
        self.run_prepared_with_control_and_gate(
            cmd,
            PreparedProcessOptions {
                prompt,
                timeout_secs,
                strict_stdout: false,
                control,
                verify_child: Some(verify_child),
            },
            gate,
        )
    }

    #[cfg(test)]
    fn run_prepared_with_dispatch_gate(
        &self,
        cmd: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        strict_stdout: bool,
        gate: &mut ProviderDispatchGate<'_>,
    ) -> InvocationResult {
        self.run_prepared_with_control_and_gate(
            cmd,
            PreparedProcessOptions {
                prompt,
                timeout_secs,
                strict_stdout,
                control: None,
                verify_child: None,
            },
            gate,
        )
    }

    fn run_prepared_with_control_and_gate(
        &self,
        cmd: &mut Command,
        options: PreparedProcessOptions<'_>,
        gate: &mut ProviderDispatchGate<'_>,
    ) -> InvocationResult {
        let control = options.control;
        if stopped(control) {
            return control_failure();
        }
        let mut launch_failure = false;
        let outcome = self.run_prepared_with_spawn(cmd, options, |command, prepare_child| {
            let mut child = None;
            let mut spawn = || {
                if stopped(control) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Interrupted,
                        "cancelled",
                    ));
                }
                let spawn_result = command.spawn();
                launch_failure = matches!(
                    &spawn_result,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound
                );
                child = Some(spawn_result.and_then(|mut child| {
                    prepare_child(&mut child)?;
                    Ok(child)
                }));
                child
                    .as_ref()
                    .expect("spawn result was recorded")
                    .as_ref()
                    .map(|_| ())
                    .map_err(|error| std::io::Error::new(error.kind(), error.to_string()))
            };
            match gate(&mut spawn) {
                None => Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "workspace changed before provider dispatch",
                )),
                Some(Err(error)) => Err(error),
                Some(Ok(())) => child.ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::Other,
                        "dispatch gate accepted without spawning provider",
                    )
                }),
            }
        });
        match outcome {
            Ok(ProcessOutcome::Finished(mut result)) => {
                result.launch_failure = launch_failure;
                result
            }
            Ok(ProcessOutcome::TimedOut) => invocation_error("timed out"),
            Err(error) => InvocationResult {
                launch_failure,
                success: false,
                exit_code: None,
                stdout: String::new(),
                stderr: error.to_string(),
            },
        }
    }

    fn run_prepared_with_encoding(
        &self,
        cmd: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        strict_stdout: bool,
    ) -> ProcessOutcome {
        let mut launch_failure = false;
        let mut outcome = self
            .run_prepared_with_spawn(
                cmd,
                PreparedProcessOptions {
                    prompt,
                    timeout_secs,
                    strict_stdout,
                    control: None,
                    verify_child: None,
                },
                |cmd, prepare_child| {
                    let spawn_result = cmd.spawn();
                    launch_failure = matches!(
                        &spawn_result,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound
                    );
                    let child = spawn_result.and_then(|mut child| {
                        prepare_child(&mut child)?;
                        Ok(child)
                    });
                    Ok::<_, std::convert::Infallible>(child)
                },
            )
            .unwrap_or_else(|never| match never {});
        if launch_failure {
            if let ProcessOutcome::Finished(result) = &mut outcome {
                result.launch_failure = true;
            }
        }
        outcome
    }

    /// The callback keeps its dispatch guard through spawn and child setup.
    /// Waiting and pipe I/O happen only after this boundary returns.
    fn run_prepared_with_spawn<E>(
        &self,
        cmd: &mut Command,
        options: PreparedProcessOptions<'_>,
        spawn: impl FnOnce(
            &mut Command,
            &mut dyn FnMut(&mut std::process::Child) -> std::io::Result<()>,
        ) -> Result<std::io::Result<std::process::Child>, E>,
    ) -> Result<ProcessOutcome, E> {
        let PreparedProcessOptions {
            prompt,
            timeout_secs,
            strict_stdout,
            control,
            verify_child,
        } = options;
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(unix)]
        cmd.process_group(0);

        #[cfg(windows)]
        let job = {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_SUSPENDED);
            match windows_process::ProcessJob::new() {
                Ok(job) => job,
                Err(error) => return Ok(failed_outcome(error.to_string(), None)),
            }
        };

        #[cfg(windows)]
        let mut prepare_child = |child: &mut std::process::Child| {
            let setup = job.attach_and_resume_with(child, || {
                verify_child.map_or(Ok(()), |verify| verify(child))
            });
            if let Err(error) = setup {
                let _ = job.terminate();
                let _ = child.kill();
                reap_terminated_child(child, control);
                return Err(error);
            }
            Ok(())
        };
        #[cfg(not(windows))]
        let mut prepare_child =
            |child: &mut std::process::Child| verify_child.map_or(Ok(()), |verify| verify(child));
        let child = match spawn(cmd, &mut prepare_child)? {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(error_kind = ?e.kind(), "peon: failed to spawn");
                return Ok(failed_outcome(e.to_string(), None));
            }
        };

        Ok(self.finish_child(
            child,
            prompt,
            timeout_secs,
            strict_stdout,
            control,
            #[cfg(windows)]
            job,
        ))
    }

    fn finish_child(
        &self,
        mut child: std::process::Child,
        prompt: &str,
        timeout_secs: u64,
        strict_stdout: bool,
        control: Option<&InferenceControl>,
        #[cfg(windows)] job: windows_process::ProcessJob,
    ) -> ProcessOutcome {
        let terminate_child = |child: &mut std::process::Child| {
            #[cfg(unix)]
            kill_owned_process_group(child);
            #[cfg(windows)]
            {
                if let Err(error) = job.terminate() {
                    tracing::warn!(error_kind = ?error.kind(), "provider tree cleanup failed");
                    let _ = child.kill();
                }
            }
            #[cfg(not(any(unix, windows)))]
            let _ = child.kill();
            reap_terminated_child(child, control);
        };

        let deadline = std::time::Instant::now()
            .checked_add(Duration::from_secs(timeout_secs))
            .unwrap_or_else(std::time::Instant::now);
        let deadline = control.map_or(deadline, |control| deadline.min(control.deadline));

        if let Some(outcome) = write_prompt(&mut child, prompt, deadline, control, &terminate_child)
        {
            return outcome;
        }
        let mut threads = spawn_capture_threads(&mut child);

        let exit = match wait_for_exit(
            &mut child,
            deadline,
            control,
            &terminate_child,
            &mut threads,
        ) {
            Ok(exit) => exit,
            Err(outcome) => return outcome,
        };
        let (stdout, stderr) = match collect_output(
            &mut child,
            deadline,
            control,
            &terminate_child,
            &mut threads,
            exit.code.filter(|code| *code != 0),
        ) {
            Ok(output) => output,
            Err(outcome) => return outcome,
        };

        threads.join(control);
        let status = match child.wait() {
            Ok(status) => status,
            Err(error) => return failed_outcome(error.to_string(), None),
        };

        let stdout = match decode_process_stdout(stdout.unwrap_or_default(), strict_stdout) {
            Ok(text) => text,
            Err(outcome) => return outcome,
        };
        ProcessOutcome::Finished(InvocationResult {
            launch_failure: false,
            success: status.success(),
            exit_code: status.code(),
            stdout,
            stderr: String::from_utf8_lossy(&stderr.unwrap_or_default()).into_owned(),
        })
    }
}

type TerminateChild<'a> = &'a dyn Fn(&mut std::process::Child);
type CaptureMessage = (bool, std::io::Result<Vec<u8>>);

fn failed_outcome(stderr: String, exit_code: Option<i32>) -> ProcessOutcome {
    ProcessOutcome::Finished(InvocationResult {
        launch_failure: false,
        success: false,
        exit_code,
        stdout: String::new(),
        stderr,
    })
}

// Controlled calls wait indefinitely so the reserved process identity is never
// abandoned; legacy calls give a thread one second before moving on.
fn join_thread(
    thread: std::thread::JoinHandle<()>,
    control: Option<&InferenceControl>,
    deadline: std::time::Instant,
) {
    if control.is_some() {
        let _ = thread.join();
    } else {
        join_until(thread, deadline);
    }
}

struct CaptureThreads {
    stdout: Option<std::thread::JoinHandle<()>>,
    stderr: Option<std::thread::JoinHandle<()>>,
    rx: std::sync::mpsc::Receiver<CaptureMessage>,
}

impl CaptureThreads {
    fn join(&mut self, control: Option<&InferenceControl>) {
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        for thread in [self.stdout.take(), self.stderr.take()]
            .into_iter()
            .flatten()
        {
            join_thread(thread, control, deadline);
        }
    }
}

fn recv_timeout_for(rx_wait: Duration, control: Option<&InferenceControl>) -> Duration {
    if control.is_some() {
        rx_wait.min(Duration::from_millis(10))
    } else {
        rx_wait
    }
}

// Writes the prompt on a helper thread. Returns an outcome only when the call
// must end here; `None` means the prompt was delivered (or there was no stdin).
fn write_prompt(
    child: &mut std::process::Child,
    prompt: &str,
    deadline: std::time::Instant,
    control: Option<&InferenceControl>,
    terminate_child: TerminateChild<'_>,
) -> Option<ProcessOutcome> {
    let mut stdin = child.stdin.take()?;
    let prompt = prompt.as_bytes().to_vec();
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let result = stdin.write_all(&prompt);
        drop(stdin);
        let _ = tx.send(result);
    });
    let join_writer = |thread| {
        join_thread(
            thread,
            control,
            std::time::Instant::now() + Duration::from_secs(1),
        );
    };

    let write_result = loop {
        if control.is_some() && (stopped(control) || remaining_until(deadline).is_zero()) {
            break Err(std::sync::mpsc::RecvTimeoutError::Timeout);
        }
        let wait = recv_timeout_for(remaining_until(deadline), control);
        match rx.recv_timeout(wait) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                if !stopped(control) && !remaining_until(deadline).is_zero() =>
            {
                continue
            }
            result => break result,
        }
    };
    match write_result {
        Ok(Ok(())) => {
            join_writer(thread);
            None
        }
        Ok(Err(e)) => {
            let exit_code = exit_code_after_write_failure(child, deadline, control);
            terminate_child(child);
            join_writer(thread);
            tracing::warn!(error_kind = ?e.kind(), "peon: failed to write prompt");
            Some(failed_outcome(e.to_string(), exit_code))
        }
        Err(_) => {
            terminate_child(child);
            join_writer(thread);
            tracing::warn!("peon: prompt write timed out");
            Some(ProcessOutcome::TimedOut)
        }
    }
}

// Legacy calls briefly look for the exit status that explains a failed prompt
// write; controlled calls go straight to cleanup.
fn exit_code_after_write_failure(
    child: &mut std::process::Child,
    deadline: std::time::Instant,
    control: Option<&InferenceControl>,
) -> Option<i32> {
    if control.is_some() {
        return None;
    }
    let exit_status_deadline =
        std::time::Instant::now() + PROMPT_WRITE_EXIT_GRACE.min(remaining_until(deadline));
    loop {
        match observe_exit(child) {
            Ok(Some(exit)) => return exit.code.filter(|code| *code != 0),
            Ok(None) => {
                let remaining = remaining_until(exit_status_deadline);
                if remaining.is_zero() {
                    return None;
                }
                std::thread::sleep(remaining.min(Duration::from_millis(10)));
            }
            Err(_) => return None,
        }
    }
}

fn wait_for_exit(
    child: &mut std::process::Child,
    deadline: std::time::Instant,
    control: Option<&InferenceControl>,
    terminate_child: TerminateChild<'_>,
    threads: &mut CaptureThreads,
) -> Result<ObservedExit, ProcessOutcome> {
    loop {
        match observe_exit(child) {
            Ok(Some(exit)) => return Ok(exit),
            Ok(None) => {
                let remaining = remaining_until(deadline);
                if remaining.is_zero() || stopped(control) {
                    terminate_child(child);
                    threads.join(control);
                    tracing::warn!("peon: provider timed out");
                    return Err(ProcessOutcome::TimedOut);
                }
                std::thread::sleep(remaining.min(Duration::from_millis(10)));
            }
            Err(e) => {
                terminate_child(child);
                threads.join(control);
                return Err(failed_outcome(e.to_string(), None));
            }
        }
    }
}

type CapturedOutput = (Option<Vec<u8>>, Option<Vec<u8>>);

fn collect_output(
    child: &mut std::process::Child,
    deadline: std::time::Instant,
    control: Option<&InferenceControl>,
    terminate_child: TerminateChild<'_>,
    threads: &mut CaptureThreads,
    exit_code: Option<i32>,
) -> Result<CapturedOutput, ProcessOutcome> {
    let mut stdout = None;
    let mut stderr = None;
    while stdout.is_none() || stderr.is_none() {
        let wait = recv_timeout_for(remaining_until(deadline), control);
        if control.is_some() && (stopped(control) || remaining_until(deadline).is_zero()) {
            terminate_child(child);
            threads.join(control);
            return Err(ProcessOutcome::TimedOut);
        }
        match threads.rx.recv_timeout(wait) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                if control.is_some()
                    && !stopped(control)
                    && !remaining_until(deadline).is_zero() =>
            {
                continue
            }
            Ok((true, Ok(bytes))) => stdout = Some(bytes),
            Ok((false, Ok(bytes))) => stderr = Some(bytes),
            Ok((_, Err(e))) => {
                terminate_child(child);
                threads.join(control);
                return Err(failed_outcome(e.to_string(), exit_code));
            }
            Err(_) => {
                terminate_child(child);
                threads.join(control);
                tracing::warn!("peon: provider timed out");
                return Err(ProcessOutcome::TimedOut);
            }
        }
    }
    Ok((stdout, stderr))
}

// Model descriptors can be larger than a normal provider reply. Bound total
// bytes, including a single unterminated line, and the number of queued
// messages before the consumer reads them.
const MAX_MODEL_LIST_BYTES: usize = 1024 * 1024;

fn spawn_bounded_line_reader(
    stdout: impl std::io::Read + Send + 'static,
    limit: usize,
) -> std::sync::mpsc::Receiver<std::io::Result<String>> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<std::io::Result<String>>(8);
    std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(stdout.take((limit + 1) as u64));
        let mut total = 0usize;
        loop {
            let mut line = String::new();
            let outcome = match reader.read_line(&mut line) {
                Ok(0) => return,
                Ok(count) => {
                    total += count;
                    if total > limit {
                        Err(std::io::Error::other("model-list output exceeded limit"))
                    } else {
                        Ok(line)
                    }
                }
                Err(error) => Err(error),
            };
            let failed = outcome.is_err();
            if tx.send(outcome).is_err() || failed {
                return;
            }
        }
    });
    rx
}

fn read_initialize_response(
    receive_line: &dyn Fn() -> Result<String, String>,
) -> Result<(), String> {
    loop {
        let line = receive_line()?;
        let value: serde_json::Value = serde_json::from_str(line.trim())
            .map_err(|error| format!("failed to parse Codex app-server response: {error}"))?;
        if value.get("id").and_then(serde_json::Value::as_i64) != Some(1) {
            continue;
        }
        if let Some(error) = value.get("error") {
            let message = error
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Codex app-server initialization failed");
            return Err(message.to_string());
        }
        return Ok(());
    }
}

fn read_model_list_response(
    receive_line: &dyn Fn() -> Result<String, String>,
) -> Result<Vec<ProviderModelOption>, String> {
    loop {
        let line = receive_line()?;
        match parse_codex_model_list(line.trim()) {
            Ok(models) => return Ok(models),
            Err(_error) if !line.contains("\"error\"") => continue,
            Err(error) => return Err(error),
        }
    }
}

struct HttpRunner {
    settings: Arc<RwLock<ProviderSettingsPayload>>,
}

enum HttpReadError {
    Request(reqwest::Error),
    OutputExceeded,
    DispatchRejected,
    DispatchFailed(std::io::Error),
}

fn poll_http_send_with_dispatch_gate<F>(
    mut send_fut: std::pin::Pin<&mut F>,
    cx: &mut std::task::Context<'_>,
    gate: &mut ProviderDispatchGate<'_>,
    control: Option<&InferenceControl>,
) -> std::task::Poll<Result<reqwest::Response, HttpReadError>>
where
    F: Future<Output = Result<reqwest::Response, reqwest::Error>> + ?Sized,
{
    let mut polled = None;
    let mut start = || {
        if stopped(control) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        polled = Some(send_fut.as_mut().poll(cx));
        Ok(())
    };
    match gate(&mut start) {
        None => std::task::Poll::Ready(Err(HttpReadError::DispatchRejected)),
        Some(Err(error)) => std::task::Poll::Ready(Err(HttpReadError::DispatchFailed(error))),
        Some(Ok(())) => polled
            .expect("dispatch gate polled the HTTP request")
            .map_err(HttpReadError::Request),
    }
}

async fn read_http_body_limited(mut response: reqwest::Response) -> Result<Vec<u8>, HttpReadError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(HttpReadError::Request)? {
        if body.len().saturating_add(chunk.len()) > MAX_PROVIDER_OUTPUT_BYTES {
            return Err(HttpReadError::OutputExceeded);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

impl ProviderRunner for HttpRunner {
    fn run(
        &self,
        id: &str,
        _command: &str,
        _args: &[String],
        prompt: &str,
        timeout_secs: u64,
        model: Option<&str>,
    ) -> InvocationResult {
        let settings = self.settings.read().unwrap().clone();
        self.run_at(HttpRunRequest {
            id,
            prompt,
            timeout_secs,
            model,
            connection: Some(&settings.ollama_base_url),
        })
    }

    fn run_with_connection(&self, request: ProviderRunRequest<'_>) -> InvocationResult {
        self.run_at(HttpRunRequest {
            id: request.id,
            prompt: request.prompt,
            timeout_secs: request.timeout_secs,
            model: request.model,
            connection: request.connection,
        })
    }
}

struct HttpRunRequest<'a> {
    id: &'a str,
    prompt: &'a str,
    timeout_secs: u64,
    model: Option<&'a str>,
    connection: Option<&'a str>,
}

fn map_ollama_http_error(
    base_url: &str,
    result: Result<
        Result<(reqwest::StatusCode, Vec<u8>), HttpReadError>,
        tokio::time::error::Elapsed,
    >,
) -> Result<(reqwest::StatusCode, Vec<u8>), InvocationResult> {
    match result {
        Ok(Ok(response)) => Ok(response),
        Ok(Err(HttpReadError::OutputExceeded)) => Err(invocation_error(format!(
            "provider output exceeded {MAX_PROVIDER_OUTPUT_BYTES} bytes"
        ))),
        Ok(Err(HttpReadError::DispatchRejected)) => Err(invocation_error(
            "workspace changed before provider dispatch",
        )),
        Ok(Err(HttpReadError::DispatchFailed(error))) => Err(invocation_error(error.to_string())),
        Ok(Err(HttpReadError::Request(e))) => {
            let msg = if e.is_connect() {
                format!("Ollama endpoint unreachable at {base_url}")
            } else if e.is_timeout() {
                "Ollama generate request timed out".to_string()
            } else {
                format!("Ollama generate request failed: {e}")
            };
            Err(invocation_error(msg))
        }
        Err(_) => Err(invocation_error("Ollama generate request timed out")),
    }
}

fn decode_ollama_http_response(
    status: reqwest::StatusCode,
    response_body: &[u8],
) -> InvocationResult {
    if response_body.len() > MAX_PROVIDER_OUTPUT_BYTES {
        return invocation_error(format!(
            "provider output exceeded {MAX_PROVIDER_OUTPUT_BYTES} bytes"
        ));
    }
    if !status.is_success() {
        let err_body = String::from_utf8_lossy(response_body);
        let prefix = match status {
            reqwest::StatusCode::UNAUTHORIZED => "unauthorized: ",
            reqwest::StatusCode::NOT_FOUND => "model failure: ",
            _ => "",
        };
        return invocation_error(format!(
            "{prefix}Ollama returned HTTP {}: {}",
            status.as_u16(),
            err_body.trim()
        ));
    }

    let text = String::from_utf8_lossy(response_body);
    match serde_json::from_str::<OllamaGenerateResponse>(&text) {
        Ok(gen) => InvocationResult {
            launch_failure: false,
            success: true,
            exit_code: None,
            stdout: gen.response,
            stderr: String::new(),
        },
        Err(e) => invocation_error(format!("failed to parse Ollama generate response: {e}")),
    }
}

impl HttpRunner {
    fn resolve_ollama_endpoint<'a>(
        &self,
        request: &HttpRunRequest<'a>,
    ) -> Result<(String, &'a str), InvocationResult> {
        let base_url = match request.id {
            "ollama" => request
                .connection
                .map(str::to_owned)
                .unwrap_or_else(|| self.settings.read().unwrap().ollama_base_url.clone()),
            id => {
                return Err(invocation_error(format!(
                    "HttpRunner does not support provider {id}"
                )))
            }
        };
        let Some(model) = request.model.filter(|model| !model.is_empty()) else {
            return Err(invocation_error(
                "no Ollama model selected in Peon settings",
            ));
        };
        Ok((base_url, model))
    }

    fn run_at(&self, request: HttpRunRequest<'_>) -> InvocationResult {
        self.run_at_with_dispatch_gate(request, None, None)
    }

    fn run_at_with_dispatch_gate(
        &self,
        request: HttpRunRequest<'_>,
        mut dispatch_gate: Option<&mut ProviderDispatchGate<'_>>,
        control: Option<&InferenceControl>,
    ) -> InvocationResult {
        if stopped(control) {
            return control_failure();
        }
        let (base_url, model) = match self.resolve_ollama_endpoint(&request) {
            Ok(endpoint) => endpoint,
            Err(error) => return error,
        };

        let url = format!("{base_url}/api/generate");
        let body = serde_json::json!({
            "model": model,
            "prompt": request.prompt,
            "stream": false,
        });

        let client = HttpClient::new();
        let mut send_fut = Box::pin(client.post(&url).json(&body).send());
        let request_fut = std::future::poll_fn(|cx| {
            if stopped(control) {
                return std::task::Poll::Ready(Err(HttpReadError::DispatchRejected));
            }
            if let Some(gate) = dispatch_gate.as_deref_mut() {
                poll_http_send_with_dispatch_gate(send_fut.as_mut(), cx, gate, control)
            } else {
                send_fut.as_mut().poll(cx).map_err(HttpReadError::Request)
            }
        });
        let raw_result = block_on_http(async {
            let duration = control.map_or(Duration::from_secs(request.timeout_secs), |c| {
                c.remaining().min(Duration::from_secs(request.timeout_secs))
            });
            tokio::time::timeout(duration, async {
                let request = async {
                    let response = request_fut.await?;
                    let status = response.status();
                    let body = read_http_body_limited(response).await?;
                    Ok::<_, HttpReadError>((status, body))
                };
                if let Some(control) = control {
                    tokio::select! {
                        result = request => result,
                        _ = async { while !control.is_cancelled() { tokio::time::sleep(Duration::from_millis(10)).await; } } => Err(HttpReadError::DispatchRejected),
                    }
                } else {
                    request.await
                }
            })
            .await
        });
        let (status, response_body) = match map_ollama_http_error(&base_url, raw_result) {
            Ok(response) => response,
            Err(error) => return error,
        };
        decode_ollama_http_response(status, &response_body)
    }
}

// --- ProviderManager ---

const PEON_PRIVACY_REVOCATION_FAILED: &str =
    "Peon authority could not be durably revoked. Inspect provider authority and retry.";

#[cfg(test)]
struct TaskmasterInvokeSpec<'a> {
    definition: &'a ProviderDefinition,
    model: &'a str,
    reasoning_effort: Option<&'a str>,
    ollama_base_url: Option<&'a str>,
    response_shape: Option<native_inference::NativeResponseShape>,
}

#[derive(Clone)]
pub struct ProviderManager {
    registry: Vec<ProviderDefinition>,
    harness_catalog: Option<HarnessCatalog>,
    settings: Arc<RwLock<ProviderSettingsPayload>>,
    applied_revision: Arc<RwLock<Option<u64>>>,
    runtime: Arc<RwLock<HashMap<String, ProviderRuntimeEntry>>>,
    runner: Arc<dyn ProviderRunner>,
    session_capped: Arc<RwLock<HashMap<String, bool>>>,
    session_reset_hint: Arc<RwLock<HashMap<String, String>>>,
    session_checking: Arc<RwLock<HashSet<String>>>,
    operation_state: Arc<Mutex<ProviderOperationState>>,
    apply_lock: Arc<Mutex<()>>,
    privacy_authority: Option<Arc<crate::privacy_authority::Store>>,
    #[cfg(test)]
    apply_parse_hook: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl ProviderManager {
    #[cfg(test)]
    pub fn new() -> Self {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry =
            Arc::new(resolve_document(&builtins, &HarnessUserDocument::default()).unwrap());
        Self::new_with_catalog(Arc::new(RwLock::new(registry)))
    }

    pub fn new_with_catalog(catalog: HarnessCatalog) -> Self {
        let settings = Arc::new(RwLock::new(ProviderSettingsPayload::default()));
        let runtime = Arc::new(RwLock::new(HashMap::new()));
        let manager = Self {
            registry: builtin_provider_registry(),
            harness_catalog: Some(catalog),
            settings: settings.clone(),
            applied_revision: Arc::new(RwLock::new(None)),
            runtime,
            runner: Arc::new(CompositeRunner {
                process: ProcessRunner,
                http: HttpRunner { settings },
            }),
            session_capped: Arc::new(RwLock::new(HashMap::new())),
            session_reset_hint: Arc::new(RwLock::new(HashMap::new())),
            session_checking: Arc::new(RwLock::new(HashSet::new())),
            operation_state: Arc::new(Mutex::new(ProviderOperationState::default())),
            apply_lock: Arc::new(Mutex::new(())),
            #[cfg(not(test))]
            privacy_authority: dirs::home_dir()
                .map(|home| Arc::new(crate::privacy_authority::Store::new(home.join(".orkworks")))),
            #[cfg(test)]
            privacy_authority: None,
            #[cfg(test)]
            apply_parse_hook: None,
        };
        manager.reconcile_harness_provider_settings();
        manager
    }

    pub(crate) fn privacy_authority(&self) -> Option<Arc<crate::privacy_authority::Store>> {
        self.privacy_authority.clone()
    }

    #[cfg(test)]
    pub(crate) fn set_privacy_authority_for_tests(
        &mut self,
        store: Arc<crate::privacy_authority::Store>,
    ) {
        self.privacy_authority = Some(store);
    }

    /// Call only at a revalidated preference mutation boundary, with the
    /// corresponding settings/operation owner held. Authority is innermost.
    fn revoke_peon_before_preference_change(&self) -> Result<(), crate::privacy_authority::Error> {
        use crate::privacy_authority::Purpose;
        let Some(store) = &self.privacy_authority else {
            #[cfg(test)]
            return Ok(()); // Ordinary provider fixtures have no real profile store.
            #[cfg(not(test))]
            return Err(crate::privacy_authority::Error::Unavailable);
        };
        // Even a failed inspection must enter the revoke owner so an
        // unsuccessful denial retains the local fence. An unobserved existing
        // document cannot match the missing-document revision.
        let expected = store
            .inspect()
            .map(|snapshot| snapshot.revision)
            .unwrap_or(None);
        store.revoke_purpose(expected, Purpose::Peon).map(|_| ())
    }

    fn validate_applied_peon_entry<'a>(
        applied: &'a PeonAppliedState,
        configured: &PeonSelection,
        settings: &ProviderSettingsPayload,
        definition: &ProviderDefinition,
    ) -> Result<&'a str, crate::privacy_authority::Error> {
        use crate::privacy_authority::Error;
        let applied_provider = applied.provider.as_deref().ok_or(Error::Unavailable)?;
        if applied.connection_revision == 0
            || applied_provider != configured.provider
            || applied_provider != definition.id
            || applied_provider.is_empty()
            || applied_provider.len() > 256
            || applied_provider.chars().any(char::is_control)
        {
            return Err(Error::Unavailable);
        }
        let expected_applied_model =
            (!configured.model.is_empty()).then_some(configured.model.as_str());
        if applied.model.as_deref() != expected_applied_model
            || applied.reasoning_effort != configured.reasoning_effort
            || applied.ollama_base_url != configured.ollama_base_url
        {
            return Err(Error::Conflict);
        }
        let mut entries = settings
            .providers
            .iter()
            .filter(|entry| entry.id == applied_provider);
        let entry = entries.next().ok_or(Error::Unavailable)?;
        if entries.next().is_some()
            || matches!(
                entry.effective_state(),
                ProviderEffectiveState::Disabled | ProviderEffectiveState::Capped
            )
        {
            return Err(Error::Unavailable);
        }
        Ok(applied_provider)
    }

    fn build_ollama_privacy_selection(
        applied: &PeonAppliedState,
        configured: &PeonSelection,
        settings_revision: u64,
    ) -> Result<PeonPrivacySelection, crate::privacy_authority::Error> {
        use crate::privacy_authority::Error;
        if applied.reasoning_effort.is_some()
            || configured.reasoning_effort.is_some()
            || configured.model.is_empty()
        {
            return Err(Error::Unavailable);
        }
        let origin = applied.ollama_base_url.clone().ok_or(Error::Unavailable)?;
        Ok(PeonPrivacySelection {
            provider: "ollama".into(),
            model: configured.model.clone(),
            explicit_model: Some(configured.model.clone()),
            transport: PeonPrivacyTransport::Ollama { origin },
            connection_revision: applied.connection_revision,
            settings_revision,
        })
    }

    fn build_cli_privacy_selection(
        applied_provider: &str,
        applied: &PeonAppliedState,
        configured: &PeonSelection,
        definition: &ProviderDefinition,
        settings_revision: u64,
    ) -> Result<PeonPrivacySelection, crate::privacy_authority::Error> {
        use crate::privacy_authority::Error;
        if applied.ollama_base_url.is_some() || configured.ollama_base_url.is_some() {
            return Err(Error::Unavailable);
        }
        if configured.model.is_empty() && applied_provider != "codex" && definition.supports_model {
            return Err(Error::Unavailable);
        }
        if applied.reasoning_effort.is_some() && definition.reasoning_effort_args.is_empty() {
            return Err(Error::Unavailable);
        }
        let explicit_model = (!configured.model.is_empty()).then(|| configured.model.clone());
        let display_model = explicit_model
            .clone()
            .unwrap_or_else(|| "provider-default".into());
        Ok(PeonPrivacySelection {
            provider: applied_provider.to_string(),
            model: display_model,
            explicit_model,
            transport: PeonPrivacyTransport::Cli {
                command: definition.command.clone(),
                default_args: definition.default_args.clone(),
                model_arg_template: definition.model_arg_template.clone(),
                supports_model: definition.supports_model,
                prompt_transport: definition.prompt_transport.clone(),
                reasoning_effort: applied.reasoning_effort.clone(),
                reasoning_effort_args: definition.reasoning_effort_args.clone(),
            },
            connection_revision: applied.connection_revision,
            settings_revision,
        })
    }

    fn extract_peon_privacy_selection(
        applied: &PeonAppliedState,
        settings: &ProviderSettingsPayload,
        definition: &ProviderDefinition,
    ) -> Result<PeonPrivacySelection, crate::privacy_authority::Error> {
        let configured = settings
            .peon_selection
            .as_ref()
            .ok_or(crate::privacy_authority::Error::Unavailable)?;
        let applied_provider =
            Self::validate_applied_peon_entry(applied, configured, settings, definition)?;
        if applied_provider == "ollama" {
            Self::build_ollama_privacy_selection(applied, configured, settings.revision)
        } else {
            Self::build_cli_privacy_selection(
                applied_provider,
                applied,
                configured,
                definition,
                settings.revision,
            )
        }
    }

    fn resolve_peon_privacy_definition(
        &self,
        provider_id: &str,
    ) -> Result<ProviderDefinition, crate::privacy_authority::Error> {
        use crate::privacy_authority::Error;
        // No nested workspace/provider/catalog locks. The resolved provider
        // definition must be unambiguous, not an overlapping duplicate.
        let definitions = self.definitions();
        let mut matches = definitions
            .iter()
            .filter(|definition| definition.id == provider_id);
        let definition = matches.next().ok_or(Error::Unavailable)?;
        if matches.next().is_some() {
            return Err(Error::Unavailable);
        }
        if provider_id == "ollama" {
            if !definition.command.is_empty()
                || !definition.default_args.is_empty()
                || definition.supports_model
                || definition.model_arg_template.is_some()
                || definition.prompt_transport != PromptTransport::Stdin
                || !definition.reasoning_effort_args.is_empty()
                || !matches!(definition.model_discovery, Some(ModelCapability::Http))
            {
                return Err(Error::Unavailable);
            }
        } else if definition.command.trim().is_empty()
            || definition.command.chars().any(char::is_control)
        {
            return Err(Error::Unavailable);
        }
        Ok(definition.clone())
    }

    /// Capture the current applied Peon selection (Ollama or CLI), only when
    /// the saved selection agrees and the provider definition is unambiguous.
    pub(crate) fn privacy_peon_selection(
        &self,
    ) -> Result<PeonPrivacySelection, crate::privacy_authority::Error> {
        use crate::privacy_authority::Error;
        let applied_provider = self
            .operation_state
            .lock()
            .map_err(|_| Error::Unavailable)?
            .applied
            .provider
            .clone()
            .ok_or(Error::Unavailable)?;
        let definition = self.resolve_peon_privacy_definition(&applied_provider)?;
        let applied = self
            .operation_state
            .lock()
            .map_err(|_| Error::Unavailable)?
            .applied
            .clone();
        let settings = self.settings.read().map_err(|_| Error::Unavailable)?;
        let selection = Self::extract_peon_privacy_selection(&applied, &settings, &definition)?;
        drop(settings);
        let rechecked_definition = self.resolve_peon_privacy_definition(&selection.provider)?;
        if rechecked_definition.command != definition.command
            || rechecked_definition.default_args != definition.default_args
            || rechecked_definition.model_arg_template != definition.model_arg_template
            || rechecked_definition.supports_model != definition.supports_model
            || rechecked_definition.prompt_transport != definition.prompt_transport
            || rechecked_definition.reasoning_effort_args != definition.reasoning_effort_args
        {
            return Err(Error::Conflict);
        }
        if self
            .operation_state
            .lock()
            .map_err(|_| Error::Unavailable)?
            .applied
            != applied
        {
            return Err(Error::Conflict);
        }
        Ok(selection)
    }

    /// Revalidate the exact Peon selection under the live provider mutation
    /// owners (`operation_state` -> `settings`) before invoking an innermost
    /// authority store operation.
    pub(crate) fn with_peon_privacy_selection_locked<T>(
        &self,
        expected: &PeonPrivacySelection,
        operation: impl FnOnce() -> Result<T, crate::privacy_authority::Error>,
    ) -> Result<T, crate::privacy_authority::Error> {
        use crate::privacy_authority::Error;
        let definition = self.resolve_peon_privacy_definition(&expected.provider)?;
        let applied_guard = self
            .operation_state
            .lock()
            .map_err(|_| Error::Unavailable)?;
        let settings_guard = self.settings.read().map_err(|_| Error::Unavailable)?;
        let current = Self::extract_peon_privacy_selection(
            &applied_guard.applied,
            &settings_guard,
            &definition,
        )?;
        if current != *expected {
            return Err(Error::Conflict);
        }
        operation()
    }

    #[cfg(test)]
    pub(crate) fn set_peon_applied_for_privacy_tests(&self, applied: PeonAppliedState) {
        self.operation_state.lock().unwrap().applied = applied;
    }

    #[cfg(test)]
    pub(crate) fn saved_peon_selection_for_tests(&self) -> Option<PeonSelection> {
        self.settings.read().unwrap().peon_selection.clone()
    }

    fn definitions(&self) -> Vec<ProviderDefinition> {
        let mut definitions = self
            .harness_catalog
            .as_ref()
            .map(|catalog| {
                catalog
                    .read()
                    .expect("harness catalog lock poisoned")
                    .providers()
                    .to_vec()
            })
            .unwrap_or_default();
        definitions.extend(self.registry.clone());
        definitions
    }

    fn provider_metadata(&self, provider_id: &str) -> (String, Option<String>) {
        if provider_id == "ollama" {
            return ("standalone".into(), None);
        }
        if let Some(catalog) = &self.harness_catalog {
            if let Some(harness) = catalog
                .read()
                .expect("harness catalog lock poisoned")
                .get(provider_id)
            {
                let origin = match harness.origin {
                    DefinitionOrigin::Builtin => "builtin",
                    DefinitionOrigin::Override => "override",
                    DefinitionOrigin::Custom => "custom",
                };
                return (origin.into(), Some(harness.definition.id.clone()));
            }
        }
        ("builtin".into(), Some(provider_id.into()))
    }

    /// Called by list_sessions after each peon scan cycle to keep provider
    /// capacity state in sync with what sessions actually observe.
    pub fn update_session_capping(
        &self,
        capped: HashMap<String, bool>,
        reset_hints: HashMap<String, String>,
        checking: HashSet<String>,
    ) {
        *self.session_capped.write().unwrap() = capped;
        *self.session_reset_hint.write().unwrap() = reset_hints;
        *self.session_checking.write().unwrap() = checking;
    }

    pub fn apply_settings(&self, mut settings: ProviderSettingsPayload) -> ProviderApplyStatus {
        settings.peon_model = normalize_provider_model(settings.peon_model);
        let valid_ids: HashSet<String> = self
            .definitions()
            .into_iter()
            .map(|definition| definition.id)
            .collect();
        settings.peon_selection = normalize_peon_selection(settings.peon_selection, &valid_ids);
        let has_canonical_copilot = settings.providers.iter().any(|entry| entry.id == "copilot");
        let mut migrated_legacy_copilot = false;
        settings.providers = settings
            .providers
            .into_iter()
            .filter_map(|mut entry| {
                if entry.id == "gh-copilot" {
                    if has_canonical_copilot || migrated_legacy_copilot {
                        return None;
                    }
                    entry.id = "copilot".into();
                    migrated_legacy_copilot = true;
                }
                entry.model = normalize_provider_model(entry.model);
                valid_ids.contains(&entry.id).then_some(entry)
            })
            .collect();
        let revision = settings.revision;
        {
            let mut guard = self.settings.write().unwrap();
            let mut applied_revision = self.applied_revision.write().unwrap();
            let available = |settings: &ProviderSettingsPayload| {
                settings.peon_selection.as_ref().is_some_and(|selection| {
                    settings
                        .providers
                        .iter()
                        .find(|entry| entry.id == selection.provider)
                        .is_none_or(|entry| {
                            !matches!(
                                entry.effective_state(),
                                ProviderEffectiveState::Disabled | ProviderEffectiveState::Capped
                            )
                        })
                })
            };
            // First ordinary restoration has no previous sidecar preference
            // to replace. Backup/ambiguous restoration is a separate gate.
            if applied_revision.is_some()
                && (guard.peon_selection != settings.peon_selection
                    || available(&guard) != available(&settings))
                && self.revoke_peon_before_preference_change().is_err()
            {
                return ProviderApplyStatus {
                    applied_revision: *applied_revision,
                    applied_at: None,
                    last_apply_error: Some(PEON_PRIVACY_REVOCATION_FAILED.into()),
                };
            }
            *guard = settings;
            *applied_revision = Some(revision);
        }
        self.reconcile_harness_provider_settings();
        ProviderApplyStatus {
            applied_revision: Some(revision),
            applied_at: Some(chrono_now()),
            last_apply_error: None,
        }
    }

    /// Reconciles persisted settings with the current harness-projected provider
    /// catalog. Entries with stable IDs retain their user-selected state; new
    /// provider IDs are appended with the standard enabled/unknown defaults.
    pub fn reconcile_harness_provider_settings(&self) {
        let definitions = self.definitions();
        let valid_ids: HashSet<&str> = definitions
            .iter()
            .map(|definition| definition.id.as_str())
            .collect();
        let mut settings = self.settings.write().unwrap();
        let applied_revision = self.applied_revision.read().unwrap();
        let mut next_providers = settings.providers.clone();
        let mut retained_ids = HashSet::new();
        next_providers.retain(|entry| {
            valid_ids.contains(entry.id.as_str()) && retained_ids.insert(entry.id.clone())
        });

        let mut next_fallback_order = next_providers
            .iter()
            .map(|entry| entry.fallback_order)
            .max()
            .map_or(0, |order| order.saturating_add(1));
        let mut existing_ids: HashSet<String> = next_providers
            .iter()
            .map(|entry| entry.id.clone())
            .collect();
        for definition in definitions {
            if !existing_ids.insert(definition.id.clone()) {
                continue;
            }
            next_providers.push(ProviderSettingsEntry {
                id: definition.id,
                enabled: true,
                fallback_order: next_fallback_order,
                model: None,
                default_state: ProviderCapacityState::Unknown,
                override_state: None,
            });
            next_fallback_order = next_fallback_order.saturating_add(1);
        }

        let valid_ids: HashSet<String> = next_providers
            .iter()
            .map(|entry| entry.id.clone())
            .collect();
        let next_peon_selection =
            normalize_peon_selection(settings.peon_selection.clone(), &valid_ids);
        let available = |selection: &Option<PeonSelection>, providers: &[ProviderSettingsEntry]| {
            selection.as_ref().is_some_and(|selection| {
                providers
                    .iter()
                    .find(|entry| entry.id == selection.provider)
                    .is_none_or(|entry| {
                        !matches!(
                            entry.effective_state(),
                            ProviderEffectiveState::Disabled | ProviderEffectiveState::Capped
                        )
                    })
            })
        };
        if applied_revision.is_some()
            && (settings.peon_selection != next_peon_selection
                || available(&settings.peon_selection, &settings.providers)
                    != available(&next_peon_selection, &next_providers))
            && self.revoke_peon_before_preference_change().is_err()
        {
            return;
        }
        settings.providers = next_providers;
        settings.peon_selection = next_peon_selection;
    }

    pub(crate) fn latest_generation(&self) -> u64 {
        self.operation_state.lock().unwrap().latest_generation
    }

    fn accept_generation(&self, generation: u64) -> Result<(), ProviderOperationError> {
        if generation == 0 {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::Malformed,
                message: "selection generation must be greater than zero".into(),
            });
        }
        let mut state = self.operation_state.lock().unwrap();
        if generation < state.latest_generation {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::StaleGeneration,
                message: format!(
                    "selection generation {generation} is stale; current generation is {}",
                    state.latest_generation
                ),
            });
        }
        if generation > state.latest_generation {
            state.latest_generation = generation;
            state.verification = None;
        }
        Ok(())
    }

    fn ensure_current_generation(&self, generation: u64) -> Result<(), ProviderOperationError> {
        let state = self.operation_state.lock().unwrap();
        if state.latest_generation != generation {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::StaleGeneration,
                message: format!(
                    "selection generation {generation} was superseded by generation {}",
                    state.latest_generation
                ),
            });
        }
        Ok(())
    }

    fn selection_fingerprint(selection: &PeonSelection) -> SelectionFingerprint {
        SelectionFingerprint {
            provider: selection.provider.clone(),
            connection: selection.ollama_base_url.clone(),
        }
    }

    fn record_successful_verification(
        &self,
        generation: u64,
        fingerprint: SelectionFingerprint,
    ) -> Result<(), ProviderOperationError> {
        let mut state = self.operation_state.lock().unwrap();
        if state.latest_generation != generation {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::StaleGeneration,
                message: format!(
                    "selection generation {generation} was superseded by generation {}",
                    state.latest_generation
                ),
            });
        }
        state.verification = Some(SuccessfulVerification {
            generation,
            fingerprint,
        });
        Ok(())
    }

    fn require_matching_verification(
        &self,
        generation: u64,
        fingerprint: &SelectionFingerprint,
    ) -> Result<(), ProviderOperationError> {
        let state = self.operation_state.lock().unwrap();
        if state.latest_generation != generation {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::StaleGeneration,
                message: format!(
                    "selection generation {generation} was superseded by generation {}",
                    state.latest_generation
                ),
            });
        }
        match state.verification.as_ref() {
            Some(verification)
                if verification.generation == generation
                    && verification.fingerprint == *fingerprint =>
            {
                Ok(())
            }
            _ => Err(ProviderOperationError {
                code: ProviderOperationErrorCode::VerificationRequired,
                message: "a matching successful provider verification is required before Apply"
                    .into(),
            }),
        }
    }

    fn validate_apply_capability(
        &self,
        definition: &ProviderDefinition,
    ) -> Result<(), ProviderOperationError> {
        if definition.id == "ollama" {
            return Ok(());
        }
        if !definition.supports_model {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::UnsupportedCapability,
                message: format!(
                    "provider {} does not support explicit model selection",
                    definition.id
                ),
            });
        }
        let Some(template) = definition.model_arg_template.as_deref() else {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::UnsupportedCapability,
                message: format!(
                    "provider {} declares model selection without a model argument template",
                    definition.id
                ),
            });
        };
        if !template.contains("{model}") {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::UnsupportedCapability,
                message: format!(
                    "provider {} model argument template does not deliver the selected model",
                    definition.id
                ),
            });
        }
        Ok(())
    }

    fn staged_selection(
        &self,
        mut selection: PeonSelection,
    ) -> Result<PeonSelection, ProviderOperationError> {
        if selection.provider.trim() == "ollama" && selection.ollama_base_url.is_none() {
            selection.ollama_base_url = Some(self.settings.read().unwrap().ollama_base_url.clone());
        }
        let valid_ids: HashSet<String> = self
            .definitions()
            .into_iter()
            .map(|definition| definition.id)
            .collect();
        normalize_peon_selection(Some(selection), &valid_ids).ok_or(ProviderOperationError {
            code: ProviderOperationErrorCode::Malformed,
            message: "provider, model, or Ollama URL is invalid".into(),
        })
    }

    fn definition(&self, provider_id: &str) -> Result<ProviderDefinition, ProviderOperationError> {
        self.definitions()
            .into_iter()
            .find(|definition| definition.id == provider_id)
            .ok_or_else(|| ProviderOperationError {
                code: ProviderOperationErrorCode::UnknownProvider,
                message: format!("unknown provider: {provider_id}"),
            })
    }

    fn invoke_provider(
        &self,
        definition: &ProviderDefinition,
        model: Option<&str>,
        reasoning_effort: Option<&str>,
        ollama_base_url: Option<&str>,
    ) -> InvocationResult {
        self.invoke_prompt(
            definition,
            model,
            reasoning_effort,
            ollama_base_url,
            peon::build_prompt(&[]),
        )
    }

    /// Runs an explicit prompt through a transport whose authority has been
    /// reviewed for Taskmaster. Unlike `invoke_provider`, this never builds a
    /// Peon prompt or mutates Peon/provider state.
    fn invoke_prompt(
        &self,
        definition: &ProviderDefinition,
        model: Option<&str>,
        reasoning_effort: Option<&str>,
        ollama_base_url: Option<&str>,
        prompt: String,
    ) -> InvocationResult {
        let model_arg = if definition.supports_model {
            model.and_then(|model| {
                definition
                    .model_arg_template
                    .as_deref()
                    .map(|template| template.replace("{model}", model))
            })
        } else {
            None
        };
        let effort_args = if let Some(effort) = reasoning_effort {
            definition
                .reasoning_effort_args
                .iter()
                .map(|arg| arg.replace("{effort}", effort))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let mut args = Vec::with_capacity(
            definition.default_args.len()
                + effort_args.len()
                + model_arg.as_ref().map_or(0, |_| 1)
                + 1,
        );
        match (&model_arg, &definition.prompt_transport) {
            (Some(rendered), PromptTransport::Argument) => {
                args.push(rendered.clone());
                args.extend(effort_args);
                args.extend(definition.default_args.iter().cloned());
            }
            _ => {
                args.extend(definition.default_args.iter().cloned());
                args.extend(effort_args);
                if let Some(rendered) = &model_arg {
                    args.push(rendered.clone());
                }
            }
        }
        let invocation_prompt = match definition.prompt_transport {
            PromptTransport::Stdin => prompt,
            PromptTransport::Argument => {
                args.push(prompt);
                String::new()
            }
        };
        let runner_model = if definition.id == "ollama" || definition.supports_model {
            model
        } else {
            None
        };
        self.runner.run_with_connection(ProviderRunRequest {
            id: &definition.id,
            command: &definition.command,
            args: &args,
            prompt: &invocation_prompt,
            timeout_secs: definition.timeout_secs,
            model: runner_model,
            connection: ollama_base_url,
        })
    }

    /// Shared provider capability; consumers never maintain their own provider allowlists.
    pub(crate) fn supports_inference_only(&self, provider: &str) -> bool {
        self.definition(provider)
            .is_ok_and(|definition| supports_inference_definition(&definition))
    }

    /// Explicit selection with no Peon state mutation, model routing, or fallback.
    #[cfg(test)]
    pub(crate) fn invoke_taskmaster_prompt(
        &self,
        provider: &str,
        model: &str,
        reasoning_effort: Option<&str>,
        ollama_base_url: Option<&str>,
        prompt: String,
    ) -> Result<String, ProviderOperationError> {
        let definition = self.definition(provider)?;
        if !self.supports_inference_only(provider) {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::UnsupportedCapability,
                message: "provider has no verified inference-only transport".into(),
            });
        }
        self.invoke_taskmaster_definition(
            &definition,
            model,
            reasoning_effort,
            ollama_base_url,
            prompt,
            None,
            None,
            None,
        )
    }

    /// Production native inference consumes the captured code-owned profile,
    /// never re-resolves a mutable Peon definition by provider ID.
    #[cfg(test)]
    pub(crate) fn invoke_native_taskmaster_prompt(
        &self,
        profile: native_inference::NativeProfile,
        model: &str,
        reasoning_effort: Option<&str>,
        ollama_base_url: Option<&str>,
        prompt: String,
    ) -> Result<String, ProviderOperationError> {
        let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());
        self.invoke_native_taskmaster_prompt_with_dispatch_gate(
            profile,
            model,
            reasoning_effort,
            ollama_base_url,
            prompt,
            &mut gate,
        )
    }

    /// Keep workspace admission locked through the native transport's actual
    /// process or HTTP dispatch boundary, then release it while inference runs.
    #[cfg(test)]
    pub(crate) fn invoke_native_taskmaster_prompt_with_dispatch_gate(
        &self,
        profile: native_inference::NativeProfile,
        model: &str,
        reasoning_effort: Option<&str>,
        ollama_base_url: Option<&str>,
        prompt: String,
        dispatch_gate: &mut ProviderDispatchGate<'_>,
    ) -> Result<String, ProviderOperationError> {
        self.invoke_native_taskmaster_prompt_with_response_shape(
            profile,
            model,
            reasoning_effort,
            ollama_base_url,
            prompt,
            None,
            dispatch_gate,
        )
    }

    /// Explicit code-owned shape; arbitrary schemas and prompt-derived selection
    /// never cross this interface. Kept test-only after ADR 0133 removed legacy
    /// Taskmaster model evaluation so no unguarded production Taskmaster
    /// inference entry point remains in `ProviderManager`.
    #[cfg(test)]
    pub(crate) fn invoke_native_taskmaster_prompt_with_response_shape(
        &self,
        profile: native_inference::NativeProfile,
        model: &str,
        reasoning_effort: Option<&str>,
        ollama_base_url: Option<&str>,
        prompt: String,
        response_shape: Option<native_inference::NativeResponseShape>,
        dispatch_gate: &mut ProviderDispatchGate<'_>,
    ) -> Result<String, ProviderOperationError> {
        self.invoke_taskmaster_definition(
            &profile.definition(),
            model,
            reasoning_effort,
            ollama_base_url,
            prompt,
            Some(dispatch_gate),
            response_shape,
            None,
        )
    }

    #[cfg(all(test, windows, target_arch = "x86_64"))]
    pub(crate) fn invoke_registered_codex_taskmaster_prompt(
        &self,
        binding: &native_inference::RegisteredCodexBinding,
        model: &str,
        reasoning_effort: Option<&str>,
        prompt: String,
        response_shape: Option<native_inference::NativeResponseShape>,
        dispatch_gate: &mut ProviderDispatchGate<'_>,
        control: Option<&InferenceControl>,
    ) -> Result<String, ProviderOperationError> {
        let stale = || ProviderOperationError {
            code: ProviderOperationErrorCode::StaleGeneration,
            message: "registered Codex executable changed".into(),
        };
        if stopped(control) {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::Timeout,
                message: "inference cancelled or timed out".into(),
            });
        }
        if !binding.is_current() {
            return Err(stale());
        }
        let definition = native_inference::NativeProfile::Codex.definition();
        let mut invocation = inference::prepare_with_response_shape(
            &definition,
            model,
            reasoning_effort,
            prompt,
            response_shape,
            self.runner.uses_fake_provider("codex"),
        )?;
        invocation.bind_registered_program(binding.program());
        self.check_registered_codex_version(binding, &invocation, control)?;
        let result = self.run_registered_prepared(
            binding,
            &mut invocation.command,
            &invocation.stdin,
            definition.timeout_secs,
            dispatch_gate,
            control,
            Some(model),
        );
        if !binding.is_current() {
            return Err(stale());
        }
        if !result.success {
            let (code, reason) = inference::native_cli_failure_details(
                "codex",
                &result.stderr,
                &result.stdout,
                result.launch_failure,
                result.exit_code,
            );
            return Err(ProviderOperationError {
                code,
                message: format!("inference-only CLI invocation failed ({reason})"),
            });
        }
        invocation.decode(&result.stdout)
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    fn check_registered_codex_version(
        &self,
        binding: &native_inference::RegisteredCodexBinding,
        invocation: &inference::PreparedInference,
        control: Option<&InferenceControl>,
    ) -> Result<(), ProviderOperationError> {
        let mut rejected = false;
        let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| {
            if binding.is_current() {
                Some(start())
            } else {
                rejected = true;
                None
            }
        };
        let result = self.run_registered_prepared(
            binding,
            &mut invocation.version_command(),
            "",
            5,
            &mut gate,
            control,
            None,
        );
        if rejected || !binding.is_current() {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::StaleGeneration,
                message: "registered Codex executable changed".into(),
            });
        }
        invocation.validate_version_result(result)
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    fn run_registered_prepared(
        &self,
        binding: &native_inference::RegisteredCodexBinding,
        command: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        gate: &mut ProviderDispatchGate<'_>,
        control: Option<&InferenceControl>,
        _model: Option<&str>,
    ) -> InvocationResult {
        #[cfg(test)]
        if self.runner.uses_fake_provider("codex") {
            if let Some(control) = control {
                return self.runner.run_prepared_controlled(
                    "codex",
                    command,
                    prompt,
                    timeout_secs,
                    _model,
                    gate,
                    control,
                );
            }
            return self.runner.run_prepared_with_dispatch_gate(
                "codex",
                command,
                prompt,
                timeout_secs,
                _model,
                gate,
            );
        }
        ProcessRunner.run_verified_prepared(
            command,
            prompt,
            timeout_secs,
            gate,
            control,
            &|child| binding.verify_child(child),
        )
    }

    #[cfg(test)]
    fn invoke_taskmaster_cli_definition(
        &self,
        spec: TaskmasterInvokeSpec<'_>,
        prompt: String,
        mut dispatch_gate: Option<&mut ProviderDispatchGate<'_>>,
        control: Option<&InferenceControl>,
    ) -> Result<String, ProviderOperationError> {
        let provider = spec.definition.id.as_str();
        let mut invocation = inference::prepare_with_response_shape(
            spec.definition,
            spec.model,
            spec.reasoning_effort,
            prompt,
            spec.response_shape,
            self.runner.uses_fake_provider(provider),
        )?;
        invocation.check_version_controlled(self.runner.as_ref(), provider, control)?;
        let result = if let Some(control) = control {
            let gate = dispatch_gate
                .as_deref_mut()
                .expect("controlled inference requires a dispatch gate");
            self.runner.run_prepared_controlled(
                provider,
                &mut invocation.command,
                &invocation.stdin,
                spec.definition.timeout_secs,
                Some(spec.model),
                gate,
                control,
            )
        } else if let Some(gate) = dispatch_gate.as_deref_mut() {
            self.runner.run_prepared_with_dispatch_gate(
                provider,
                &mut invocation.command,
                &invocation.stdin,
                spec.definition.timeout_secs,
                Some(spec.model),
                gate,
            )
        } else {
            self.runner.run_prepared(
                provider,
                &mut invocation.command,
                &invocation.stdin,
                spec.definition.timeout_secs,
                Some(spec.model),
            )
        };
        if !result.success {
            // Only a fixed category is surfaced: raw CLI diagnostics may
            // carry account, prompt, provider, or path details.
            let (code, reason) = inference::native_cli_failure_details(
                provider,
                &result.stderr,
                &result.stdout,
                result.launch_failure,
                result.exit_code,
            );
            return Err(ProviderOperationError {
                code,
                message: format!("inference-only CLI invocation failed ({reason})"),
            });
        }
        invocation.decode(&result.stdout)
    }

    #[cfg(test)]
    fn invoke_taskmaster_ollama_definition(
        &self,
        spec: TaskmasterInvokeSpec<'_>,
        prompt: String,
        mut dispatch_gate: Option<&mut ProviderDispatchGate<'_>>,
        control: Option<&InferenceControl>,
    ) -> Result<String, ProviderOperationError> {
        let provider = spec.definition.id.as_str();
        let base_url = spec
            .ollama_base_url
            .map(normalize_ollama_base_url)
            .transpose()
            .map_err(|message| ProviderOperationError {
                code: ProviderOperationErrorCode::Malformed,
                message,
            })?
            .unwrap_or_else(|| "http://127.0.0.1:11434".into());
        let result = if let Some(control) = control {
            let gate = dispatch_gate
                .as_deref_mut()
                .expect("controlled inference requires a dispatch gate");
            self.runner.run_connection_controlled(
                provider,
                &prompt,
                spec.definition.timeout_secs,
                Some(spec.model),
                Some(&base_url),
                gate,
                control,
            )
        } else if let Some(gate) = dispatch_gate.as_deref_mut() {
            self.runner.run_with_connection_and_dispatch_gate(
                provider,
                "",
                &[],
                &prompt,
                spec.definition.timeout_secs,
                Some(spec.model),
                Some(&base_url),
                gate,
            )
        } else {
            self.invoke_prompt(
                spec.definition,
                Some(spec.model),
                spec.reasoning_effort,
                Some(&base_url),
                prompt,
            )
        };
        if result.success {
            Ok(result.stdout)
        } else {
            Err(ProviderOperationError {
                code: classify_invocation_error(&result.stderr),
                message: result.stderr,
            })
        }
    }

    /// Legacy Taskmaster inference helper kept test-only after ADR 0133
    /// (`taskmaster/brain_analysis.rs` is the sole live Taskmaster LLM engine).
    /// Restricting this path out of production builds guarantees no unguarded
    /// Taskmaster Ollama/CLI bypass exists in `ProviderManager`.
    #[cfg(test)]
    fn invoke_taskmaster_definition(
        &self,
        definition: &ProviderDefinition,
        model: &str,
        reasoning_effort: Option<&str>,
        ollama_base_url: Option<&str>,
        prompt: String,
        dispatch_gate: Option<&mut ProviderDispatchGate<'_>>,
        response_shape: Option<native_inference::NativeResponseShape>,
        control: Option<&InferenceControl>,
    ) -> Result<String, ProviderOperationError> {
        if stopped(control) {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::Timeout,
                message: "inference cancelled or timed out".into(),
            });
        }
        let provider = definition.id.as_str();
        if response_shape.is_some() && provider != "codex" {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::UnsupportedCapability,
                message: "native response constraints require the Codex profile".into(),
            });
        }
        if model.trim().is_empty() || model.len() > 256 {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::Malformed,
                message: "model must be nonempty and at most 256 bytes".into(),
            });
        }
        let spec = TaskmasterInvokeSpec {
            definition,
            model,
            reasoning_effort,
            ollama_base_url,
            response_shape,
        };
        if provider != "ollama" {
            return self.invoke_taskmaster_cli_definition(spec, prompt, dispatch_gate, control);
        }
        self.invoke_taskmaster_ollama_definition(spec, prompt, dispatch_gate, control)
    }

    pub fn capabilities(
        &self,
        provider_id: &str,
    ) -> Result<ProviderCapabilities, ProviderOperationError> {
        let definition = self.definition(provider_id)?;
        Ok(ProviderCapabilities {
            connectivity: true,
            model_discovery: definition.supports_model_discovery(),
            provider_default: definition.id != "ollama",
            test_inference: self.validate_apply_capability(&definition).is_ok(),
        })
    }

    /// Interactive Codex effort discovery uses the actual launch executable,
    /// independently of mutable background-inference model commands.
    pub(crate) fn discover_codex_session_models(
        &self,
        executable: &str,
    ) -> Result<Vec<ProviderModelOption>, String> {
        let mut definition = native_inference::NativeProfile::Codex.definition();
        definition.command = executable.to_owned();
        self.discover_codex_models(&definition)
    }

    pub fn discover_provider_model_options(
        &self,
        provider_id: &str,
        ollama_base_url: Option<&str>,
    ) -> Result<Vec<ProviderModelOption>, ProviderOperationError> {
        let definition = self.definition(provider_id)?;
        if definition.id == "ollama" {
            let base_url = ollama_base_url
                .map(str::to_owned)
                .unwrap_or_else(|| self.settings.read().unwrap().ollama_base_url.clone());
            let response = self.verify_ollama(&base_url);
            if !response.ok {
                return Err(ollama_operation_error(&response));
            }
            return Ok(simple_model_options(response.models));
        }
        let discovered = if definition.is_codex_app_server() {
            self.discover_codex_models(&definition)
        } else {
            self.discover_models(&definition.id)
                .map(simple_model_options)
        };
        discovered.map_err(|message| ProviderOperationError {
            code: classify_invocation_error(&message),
            message,
        })
    }

    /// Discover models through Taskmaster's code-owned provider contract. This
    /// deliberately does not consult mutable Peon model-list commands.
    pub fn discover_taskmaster_models(
        &self,
        profile: native_inference::NativeProfile,
        ollama_base_url: Option<&str>,
    ) -> Result<Vec<ProviderModelOption>, ProviderOperationError> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if profile == native_inference::NativeProfile::Codex {
            use native_inference::InstalledCodexSelection;
            let unavailable = || ProviderOperationError {
                code: ProviderOperationErrorCode::VerificationRequired,
                message: "installed Codex selection could not be verified".into(),
            };
            return match native_inference::RegisteredCodexBinding::resolve_current()
                .map_err(|_| unavailable())?
            {
                InstalledCodexSelection::Registered(binding) => {
                    self.discover_registered_codex_models(&binding)
                }
                InstalledCodexSelection::Inherited => {
                    let tool = crate::harness::detect::probe_inherited_tool("codex")
                        .filter(|tool| tool.executable.is_absolute())
                        .ok_or_else(unavailable)?;
                    self.discover_taskmaster_models_with_codex_command(
                        profile,
                        ollama_base_url,
                        tool.executable.to_str().ok_or_else(unavailable)?,
                    )
                    .map_err(|error| ProviderOperationError {
                        code: error.code,
                        message: "Codex model discovery failed".into(),
                    })
                }
                InstalledCodexSelection::Missing | InstalledCodexSelection::Indeterminate => {
                    Err(unavailable())
                }
            };
        }
        self.discover_taskmaster_models_with_codex_command(
            profile,
            ollama_base_url,
            native_inference::NativeProfile::Codex
                .cli_command()
                .expect("Codex profile defines a CLI command"),
        )
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    fn discover_registered_codex_models(
        &self,
        binding: &native_inference::RegisteredCodexBinding,
    ) -> Result<Vec<ProviderModelOption>, ProviderOperationError> {
        use std::os::windows::process::CommandExt;
        let stale = || ProviderOperationError {
            code: ProviderOperationErrorCode::StaleGeneration,
            message: "registered Codex executable changed".into(),
        };
        let unavailable = || ProviderOperationError {
            code: ProviderOperationErrorCode::ProviderFailure,
            message: "registered Codex model discovery failed".into(),
        };
        if !binding.is_current() {
            return Err(stale());
        }
        let definition = native_inference::NativeProfile::Codex.definition();
        // No selected model or workspace prompt is sent by model discovery.
        // Reuse the native private directory, frozen environment and version gate.
        let mut invocation = inference::prepare_for_discovery(
            &definition,
            #[cfg(test)]
            self.runner.uses_fake_provider("codex"),
        )?;
        invocation.bind_registered_program(binding.program());
        self.check_registered_codex_version(binding, &invocation, None)?;
        let job = windows_process::ProcessJob::new().map_err(|_| unavailable())?;
        let mut command = invocation.related_command(&CODEX_APP_SERVER_ARGS);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_SUSPENDED);
        if !binding.is_current() {
            return Err(stale());
        }
        let mut child = command.spawn().map_err(|_| unavailable())?;
        let selection_current = binding.is_current();
        if !selection_current
            || job
                .attach_and_resume_with(&child, || binding.verify_child(&child))
                .is_err()
        {
            let _ = job.terminate();
            let _ = child.kill();
            let _ = child.wait();
            return Err(if !selection_current || !binding.is_current() {
                stale()
            } else {
                unavailable()
            });
        }
        let result = Self::read_codex_model_list(&mut child, "codex", definition.timeout_secs);
        let _ = job.terminate();
        let _ = child.wait();
        if !binding.is_current() {
            return Err(stale());
        }
        result.map_err(|message| ProviderOperationError {
            code: classify_invocation_error(&message),
            message: "registered Codex model discovery failed".into(),
        })
    }

    fn discover_taskmaster_models_with_codex_command(
        &self,
        profile: native_inference::NativeProfile,
        ollama_base_url: Option<&str>,
        codex_command: &str,
    ) -> Result<Vec<ProviderModelOption>, ProviderOperationError> {
        match profile {
            native_inference::NativeProfile::Codex => {
                let mut definition = profile.definition();
                definition.command = codex_command.to_string();
                self.discover_codex_models(&definition)
                    .map_err(|message| ProviderOperationError {
                        code: classify_invocation_error(&message),
                        message,
                    })
            }
            native_inference::NativeProfile::Ollama => {
                let base_url = ollama_base_url.unwrap_or("http://127.0.0.1:11434");
                let response = self.verify_ollama(base_url);
                if response.ok {
                    Ok(simple_model_options(response.models))
                } else {
                    Err(ollama_operation_error(&response))
                }
            }
            native_inference::NativeProfile::Claude => Err(ProviderOperationError {
                code: ProviderOperationErrorCode::UnsupportedCapability,
                message: "Taskmaster model discovery is not supported for Claude Code".into(),
            }),
        }
    }

    pub fn verify_provider(
        &self,
        request: PeonProviderVerifyRequest,
    ) -> Result<PeonProviderVerificationResponse, ProviderOperationError> {
        self.accept_generation(request.generation)?;
        let provider_id = request.provider.trim();
        if provider_id.is_empty() {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::Malformed,
                message: "provider is required".into(),
            });
        }
        let definition = self.definition(provider_id)?;
        let capabilities = self.capabilities(&definition.id)?;
        let mut normalized_url = None;
        let model_options = if definition.id == "ollama" {
            let base_url = request
                .ollama_base_url
                .as_deref()
                .unwrap_or(&self.settings.read().unwrap().ollama_base_url)
                .to_string();
            let response = self.verify_ollama(&base_url);
            normalized_url = Some(response.normalized_base_url.clone());
            if !response.ok {
                let error = ollama_operation_error(&response);
                self.ensure_current_generation(request.generation)?;
                return Err(error);
            }
            simple_model_options(response.models)
        } else {
            let result = self.invoke_provider(&definition, None, None, None);
            if !result.success {
                let error = invocation_operation_error(&result.stderr);
                self.ensure_current_generation(request.generation)?;
                return Err(error);
            }
            let discovered = if definition.is_codex_app_server() {
                self.discover_codex_models(&definition)
            } else {
                self.discover_models(&definition.id)
                    .map(simple_model_options)
            };
            match discovered {
                Ok(models) => models,
                Err(_) if definition.is_codex_app_server() => {
                    // A live Codex process is still usable with its own default
                    // when an older CLI cannot answer model/list yet.
                    tracing::warn!("Codex model discovery unavailable");
                    Vec::new()
                }
                Err(error) => {
                    self.ensure_current_generation(request.generation)?;
                    return Err(ProviderOperationError {
                        code: classify_invocation_error(&error),
                        message: error,
                    });
                }
            }
        };
        self.ensure_current_generation(request.generation)?;
        let fingerprint = SelectionFingerprint {
            provider: definition.id.clone(),
            connection: normalized_url.clone(),
        };
        self.record_successful_verification(request.generation, fingerprint)?;
        let models = model_options.iter().map(|model| model.id.clone()).collect();
        Ok(PeonProviderVerificationResponse {
            ok: true,
            provider: definition.id,
            capabilities,
            models,
            model_options,
            ollama_base_url: normalized_url,
            generation: request.generation,
        })
    }

    fn ensure_provider_enabled_and_uncapped(
        &self,
        provider_id: &str,
    ) -> Result<(), ProviderOperationError> {
        let settings = self.settings.read().unwrap();
        let Some(entry) = settings
            .providers
            .iter()
            .find(|entry| entry.id == provider_id)
        else {
            return Ok(());
        };
        match entry.effective_state() {
            ProviderEffectiveState::Disabled => Err(ProviderOperationError {
                code: ProviderOperationErrorCode::UnsupportedCapability,
                message: "selected provider is disabled".into(),
            }),
            ProviderEffectiveState::Capped => Err(ProviderOperationError {
                code: ProviderOperationErrorCode::UnsupportedCapability,
                message: "selected provider is capped".into(),
            }),
            _ => Ok(()),
        }
    }

    fn run_apply_smoke_test(
        &self,
        definition: &ProviderDefinition,
        selection: &PeonSelection,
        generation: u64,
    ) -> Result<(), ProviderOperationError> {
        let result = self.invoke_provider(
            definition,
            (!selection.model.is_empty()).then_some(selection.model.as_str()),
            selection.reasoning_effort.as_deref(),
            selection.ollama_base_url.as_deref(),
        );
        if !result.success {
            self.ensure_current_generation(generation)?;
            return Err(invocation_operation_error(&result.stderr));
        }
        self.ensure_current_generation(generation)?;
        #[cfg(test)]
        if let Some(hook) = &self.apply_parse_hook {
            hook();
        }
        if peon::parse_inference(&result.stdout).is_none() {
            self.ensure_current_generation(generation)?;
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::ModelFailure,
                message: "provider returned invalid Peon inference JSON".into(),
            });
        }
        self.ensure_current_generation(generation)
    }

    fn applied_route_changed(applied: &PeonAppliedState, selection: &PeonSelection) -> bool {
        let selected_model = (!selection.model.is_empty()).then_some(selection.model.as_str());
        applied.connection_revision != 0
            && (applied.provider.as_deref() != Some(selection.provider.as_str())
                || applied.model.as_deref() != selected_model
                || applied.reasoning_effort != selection.reasoning_effort
                || applied.ollama_base_url != selection.ollama_base_url)
    }

    pub fn test_and_apply(
        &self,
        request: PeonTestAndApplyRequest,
    ) -> Result<PeonAppliedState, ProviderOperationError> {
        self.accept_generation(request.generation)?;
        let _apply_guard = self.apply_lock.lock().unwrap();
        self.ensure_current_generation(request.generation)?;
        let selection = self.staged_selection(request.selection)?;
        let definition = self.definition(&selection.provider)?;
        self.validate_apply_capability(&definition)?;
        self.ensure_provider_enabled_and_uncapped(&selection.provider)?;
        let fingerprint = Self::selection_fingerprint(&selection);
        self.require_matching_verification(request.generation, &fingerprint)?;
        if !request.skip_test {
            self.run_apply_smoke_test(&definition, &selection, request.generation)?;
        }

        let applied_at = chrono_now();
        let mut state = self.operation_state.lock().unwrap();
        if state.latest_generation != request.generation {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::StaleGeneration,
                message: format!(
                    "selection generation {} was superseded by generation {}",
                    request.generation, state.latest_generation
                ),
            });
        }
        match state.verification.as_ref() {
            Some(verification)
                if verification.generation == request.generation
                    && verification.fingerprint == fingerprint => {}
            _ => {
                return Err(ProviderOperationError {
                    code: ProviderOperationErrorCode::VerificationRequired,
                    message: "a matching successful provider verification is required before Apply"
                        .into(),
                });
            }
        }
        // A first application during restoration has no previously applied
        // route. On subsequent route changes, publish denial before replacing
        // it, with the live operation-state owner still held.
        if Self::applied_route_changed(&state.applied, &selection)
            && self.revoke_peon_before_preference_change().is_err()
        {
            return Err(ProviderOperationError {
                code: ProviderOperationErrorCode::PrivacyRevocationRequired,
                message: PEON_PRIVACY_REVOCATION_FAILED.into(),
            });
        }
        state.applied.connection_revision = state.applied.connection_revision.saturating_add(1);
        state.applied.provider = Some(selection.provider);
        state.applied.model = (!selection.model.is_empty()).then_some(selection.model);
        state.applied.reasoning_effort = selection.reasoning_effort;
        state.applied.ollama_base_url = selection.ollama_base_url;
        state.applied.applied_at = Some(applied_at);
        Ok(state.applied.clone())
    }

    pub fn get_applied(&self) -> PeonAppliedState {
        self.operation_state.lock().unwrap().applied.clone()
    }

    pub fn get_providers_response(&self) -> ProvidersResponse {
        let settings = self.settings.read().unwrap().clone();
        let applied_revision = *self.applied_revision.read().unwrap();
        let runtime = self.runtime.read().unwrap().clone();
        let session_capped = self.session_capped.read().unwrap().clone();
        let session_reset_hint = self.session_reset_hint.read().unwrap().clone();
        let session_checking = self.session_checking.read().unwrap().clone();
        let definitions = self.definitions();

        let providers = settings
            .providers
            .iter()
            .map(|entry| {
                let effective = entry.effective_state();
                let session_is_capped = session_capped.get(&entry.id).copied().unwrap_or(false);
                let effective_str = if effective == ProviderEffectiveState::Disabled {
                    "disabled"
                } else if session_checking.contains(&entry.id) {
                    "checking_capacity"
                } else if session_is_capped {
                    "capped"
                } else {
                    match effective {
                        ProviderEffectiveState::Healthy => "healthy",
                        ProviderEffectiveState::Degraded => "degraded",
                        ProviderEffectiveState::Capped => "capped",
                        ProviderEffectiveState::Unknown => "unknown",
                        ProviderEffectiveState::Disabled => unreachable!(),
                    }
                };
                let label = definitions
                    .iter()
                    .find(|d| d.id == entry.id)
                    .map(|d| d.label.clone())
                    .unwrap_or_else(|| entry.id.clone());
                let mut rt = runtime.get(&entry.id).cloned().unwrap_or_default();
                if rt.reset_hint.is_none() {
                    rt.reset_hint = session_reset_hint.get(&entry.id).cloned();
                }

                let (origin, harness_id) = self.provider_metadata(&entry.id);
                ProviderEntry {
                    id: entry.id.clone(),
                    inference_only: self.supports_inference_only(&entry.id),
                    label,
                    origin,
                    harness_id,
                    enabled: entry.enabled,
                    fallback_order: entry.fallback_order,
                    effective_state: effective_str.to_string(),
                    runtime: rt,
                }
            })
            .collect();

        ProvidersResponse {
            providers,
            applied_revision,
        }
    }

    fn discover_models(&self, provider_id: &str) -> Result<Vec<String>, String> {
        let definitions = self.definitions();
        let definition = definitions
            .iter()
            .find(|d| d.id == provider_id)
            .ok_or_else(|| format!("unknown provider: {provider_id}"))?;

        let (command, args) = match &definition.model_discovery {
            Some(ModelCapability::Http) => return self.discover_models_http(provider_id),
            Some(ModelCapability::CodexAppServer) => {
                return self
                    .discover_codex_models(definition)
                    .map(|models| models.into_iter().map(|model| model.id).collect());
            }
            Some(ModelCapability::Static { models }) => return Ok(models.clone()),
            Some(ModelCapability::Command { command, args }) => (command.as_str(), args.as_slice()),
            None => return Ok(Vec::new()),
        };

        let mut child = harness_provider_command(command)
            .args(args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to run {command}: {e}"))?;

        let mut child_stdout = child.stdout.take().unwrap();
        let mut child_stderr = child.stderr.take().unwrap();
        let timeout = std::time::Duration::from_secs(definition.timeout_secs);

        let (tx, rx) = std::sync::mpsc::channel::<std::io::Result<(String, String)>>();
        std::thread::spawn(move || {
            let result = read_limited(&mut child_stdout).and_then(|out| {
                read_limited(&mut child_stderr).map(|err| {
                    (
                        String::from_utf8_lossy(&out).into_owned(),
                        String::from_utf8_lossy(&err).into_owned(),
                    )
                })
            });
            let _ = tx.send(result);
        });

        let receive_result = rx.recv_timeout(timeout);
        let exit_status = match child.try_wait() {
            Ok(Some(status)) => Some(status),
            _ => None,
        };

        if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = receive_result {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{command} timed out after {}s",
                definition.timeout_secs
            ));
        }

        let (stdout, stderr) = match receive_result {
            Ok(Ok((out, err))) => (out, err),
            Ok(Err(e)) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("failed to read {command} output: {e}"));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("failed to read {command} output"));
            }
        };

        let status = match exit_status {
            Some(s) => s,
            None => child
                .wait()
                .map_err(|e| format!("failed to wait on {command}: {e}"))?,
        };

        if !status.success() {
            let stderr = stderr.trim().to_string();
            return Err(if stderr.is_empty() {
                format!("{command} exited with status {}", status)
            } else {
                stderr
            });
        }

        let trimmed = stdout.trim();
        let models: Vec<String> = if trimmed.starts_with('[') {
            serde_json::from_str::<Vec<String>>(trimmed)
                .map_err(|e| format!("failed to parse JSON model list: {e}"))?
        } else {
            trimmed
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        };

        Ok(models)
    }

    fn discover_codex_models(
        &self,
        definition: &ProviderDefinition,
    ) -> Result<Vec<ProviderModelOption>, String> {
        let command = definition
            .codex_app_server_command()
            .ok_or_else(|| "Codex app-server command is not configured".to_string())?;
        let mut child = harness_provider_command(command)
            .args(CODEX_APP_SERVER_ARGS)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("failed to run {command}: {error}"))?;
        let result = Self::read_codex_model_list(&mut child, command, definition.timeout_secs);
        let _ = child.kill();
        let _ = child.wait();
        result
    }

    fn read_codex_model_list(
        child: &mut std::process::Child,
        command: &str,
        timeout_secs: u64,
    ) -> Result<Vec<ProviderModelOption>, String> {
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Codex app-server stdin was unavailable".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Codex app-server stdout was unavailable".to_string())?;
        Self::query_codex_model_list(stdin, stdout, command, timeout_secs)
    }

    fn query_codex_model_list(
        mut stdin: impl std::io::Write,
        stdout: impl std::io::Read + Send + 'static,
        command: &str,
        timeout_secs: u64,
    ) -> Result<Vec<ProviderModelOption>, String> {
        let rx = spawn_bounded_line_reader(stdout, MAX_MODEL_LIST_BYTES);
        let started = Instant::now();
        let timeout = Duration::from_secs(timeout_secs);
        let receive_line = || -> Result<String, String> {
            match rx.recv_timeout(timeout.saturating_sub(started.elapsed())) {
                Ok(Ok(line)) => Ok(line),
                Ok(Err(error)) => Err(format!("failed to read Codex app-server output: {error}")),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    Err(format!("{command} timed out after {}s", timeout_secs))
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    Err("Codex app-server exited before returning the expected response".into())
                }
            }
        };
        let mut write_request = |request: &str| {
            stdin
                .write_all(request.as_bytes())
                .and_then(|_| stdin.write_all(b"\n"))
                .map_err(|error| format!("failed to write Codex app-server request: {error}"))
        };
        let initialize_request = format!(
            r#"{{"method":"initialize","id":1,"params":{{"clientInfo":{{"name":"orkworks","title":"OrkWorks","version":"{}"}},"capabilities":{{}}}}}}"#,
            env!("CARGO_PKG_VERSION")
        );
        write_request(&initialize_request)?;
        read_initialize_response(&receive_line)?;
        write_request(r#"{"method":"initialized"}"#)?;
        write_request(r#"{"method":"model/list","id":2,"params":{}}"#)?;
        // Keep stdin open until the response arrives: EOF shuts down app-server.
        read_model_list_response(&receive_line)
    }

    pub fn verify_ollama(&self, base_url: &str) -> OllamaVerificationResponse {
        let normalized = match normalize_ollama_base_url(base_url) {
            Ok(value) => value,
            Err(error) => {
                return OllamaVerificationResponse {
                    ok: false,
                    normalized_base_url: base_url.trim().trim_end_matches('/').to_string(),
                    status: OllamaVerificationStatus::Failed,
                    reason_code: OllamaVerificationReasonCode::InvalidUrl,
                    http_status: None,
                    models: vec![],
                    excluded_models: vec![],
                    diagnostic: Some(error),
                };
            }
        };
        let client = HttpClient::new();
        let url = format!("{normalized}/api/tags");

        let (status, body) = match block_on_http(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                let response = client
                    .get(&url)
                    .send()
                    .await
                    .map_err(HttpReadError::Request)?;
                let status = response.status();
                let body = read_http_body_limited(response).await?;
                Ok::<_, HttpReadError>((status, body))
            })
            .await
        }) {
            Ok(Ok((status, body))) => (status, body),
            Ok(Err(HttpReadError::OutputExceeded)) => {
                return OllamaVerificationResponse {
                    ok: false,
                    normalized_base_url: normalized,
                    status: OllamaVerificationStatus::Failed,
                    reason_code: OllamaVerificationReasonCode::ParseError,
                    http_status: None,
                    models: vec![],
                    excluded_models: vec![],
                    diagnostic: Some(format!(
                        "Ollama response exceeded {} bytes",
                        MAX_PROVIDER_OUTPUT_BYTES
                    )),
                };
            }
            Ok(Err(HttpReadError::DispatchRejected)) => {
                return OllamaVerificationResponse {
                    ok: false,
                    normalized_base_url: normalized,
                    status: OllamaVerificationStatus::Failed,
                    reason_code: OllamaVerificationReasonCode::HttpError,
                    http_status: None,
                    models: vec![],
                    excluded_models: vec![],
                    diagnostic: Some("Ollama request dispatch was rejected".to_string()),
                };
            }
            Ok(Err(HttpReadError::DispatchFailed(error))) => {
                return OllamaVerificationResponse {
                    ok: false,
                    normalized_base_url: normalized,
                    status: OllamaVerificationStatus::Failed,
                    reason_code: OllamaVerificationReasonCode::HttpError,
                    http_status: None,
                    models: vec![],
                    excluded_models: vec![],
                    diagnostic: Some(error.to_string()),
                };
            }
            Ok(Err(HttpReadError::Request(error))) => {
                if error.is_body() {
                    return OllamaVerificationResponse {
                        ok: false,
                        normalized_base_url: normalized,
                        status: OllamaVerificationStatus::Failed,
                        reason_code: OllamaVerificationReasonCode::ParseError,
                        http_status: None,
                        models: vec![],
                        excluded_models: vec![],
                        diagnostic: Some(format!("failed to read Ollama response: {error}")),
                    };
                }
                return failed_ollama_verification(normalized, error);
            }
            Err(_) => {
                return OllamaVerificationResponse {
                    ok: false,
                    normalized_base_url: normalized,
                    status: OllamaVerificationStatus::Failed,
                    reason_code: OllamaVerificationReasonCode::Timeout,
                    http_status: None,
                    models: vec![],
                    excluded_models: vec![],
                    diagnostic: Some("Ollama request timed out".to_string()),
                };
            }
        };

        if !status.is_success() {
            let reason_code = if status == reqwest::StatusCode::UNAUTHORIZED {
                OllamaVerificationReasonCode::Unauthorized
            } else {
                OllamaVerificationReasonCode::HttpError
            };
            return OllamaVerificationResponse {
                ok: false,
                normalized_base_url: normalized,
                status: OllamaVerificationStatus::Failed,
                reason_code,
                http_status: Some(status.as_u16()),
                models: vec![],
                excluded_models: vec![],
                diagnostic: Some(format!("Ollama returned HTTP {}", status.as_u16())),
            };
        }

        let tags: OllamaTagsResponse = match serde_json::from_slice(&body) {
            Ok(parsed) => parsed,
            Err(error) => {
                return OllamaVerificationResponse {
                    ok: false,
                    normalized_base_url: normalized,
                    status: OllamaVerificationStatus::Failed,
                    reason_code: OllamaVerificationReasonCode::ParseError,
                    http_status: Some(status.as_u16()),
                    models: vec![],
                    excluded_models: vec![],
                    diagnostic: Some(format!(
                        "failed to parse Ollama /api/tags response: {error}"
                    )),
                };
            }
        };

        build_ollama_verification_response(
            normalized,
            tags.models.into_iter().map(|model| model.name).collect(),
        )
    }

    #[cfg(test)]
    pub fn run_inference(&self, output: &[String]) -> ProviderRunResult {
        self.run_inference_with_applied(output, self.get_applied())
    }

    #[cfg(test)]
    pub(crate) fn run_inference_with_applied(
        &self,
        output: &[String],
        applied: PeonAppliedState,
    ) -> ProviderRunResult {
        self.run_inference_with_applied_timeout(output, None, applied)
    }

    pub(crate) fn peon_provider_run_state(&self, provider_id: &str) -> PeonProviderRunState {
        let definitions = self.definitions();
        let Some(definition) = definitions.iter().find(|d| d.id == provider_id) else {
            return PeonProviderRunState::Missing;
        };
        let settings = self.settings.read().unwrap();
        let Some(entry) = settings
            .providers
            .iter()
            .find(|entry| entry.id == provider_id)
        else {
            return PeonProviderRunState::Missing;
        };
        if !entry.enabled {
            return PeonProviderRunState::Disabled;
        }
        let effective = entry.effective_state();
        if effective == ProviderEffectiveState::Capped {
            return PeonProviderRunState::Capped;
        }
        let state_str = match effective {
            ProviderEffectiveState::Healthy => "healthy",
            ProviderEffectiveState::Degraded => "degraded",
            ProviderEffectiveState::Capped => "capped",
            ProviderEffectiveState::Unknown => "unknown",
            ProviderEffectiveState::Disabled => "disabled",
        };
        PeonProviderRunState::Ready {
            label: definition.label.clone(),
            state_str,
            timeout_secs: definition.timeout_secs,
        }
    }

    pub(crate) fn record_runtime_for_privacy_peon(
        &self,
        runtime: HashMap<String, ProviderRuntimeEntry>,
    ) {
        *self.runtime.write().unwrap() = runtime;
    }

    /// Execute a prepared CLI Peon command through the real OS process runner,
    /// holding the synchronous `dispatch_gate` around `command.spawn()`.
    pub(crate) fn run_peon_cli_guarded(
        &self,
        command: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        control: Option<&InferenceControl>,
        gate: &mut ProviderDispatchGate<'_>,
    ) -> InvocationResult {
        ProcessRunner.run_prepared_with_control_and_gate(
            command,
            PreparedProcessOptions {
                prompt,
                timeout_secs,
                strict_stdout: false,
                control,
                verify_child: None,
            },
            gate,
        )
    }

    pub(crate) fn run_inference_with_applied_timeout(
        &self,
        output: &[String],
        timeout_secs_override: Option<u64>,
        applied: PeonAppliedState,
    ) -> ProviderRunResult {
        let prompt = peon::build_prompt(output);
        self.run_prompt_with_applied_timeout(prompt, timeout_secs_override, applied)
    }

    pub(crate) fn run_title_inference_with_applied(
        &self,
        input: &str,
        context: &[String],
        applied: PeonAppliedState,
    ) -> ProviderRunResult {
        self.run_prompt_with_applied_timeout(
            peon::build_title_prompt(input, context),
            None,
            applied,
        )
    }

    #[cfg(test)]
    fn finish_failed_prompt_run(
        &self,
        provider_id: String,
        outcome: AttemptOutcome,
        rt_entry: Option<ProviderRuntimeEntry>,
    ) -> ProviderRunResult {
        let mut runtime: HashMap<String, ProviderRuntimeEntry> = HashMap::new();
        if let Some(entry) = rt_entry {
            runtime.insert(provider_id.clone(), entry);
        }
        *self.runtime.write().unwrap() = runtime.clone();
        ProviderRunResult {
            inference: None,
            observation: None,
            attempts: vec![AttemptRecord {
                provider_id,
                outcome,
            }],
            runtime,
        }
    }

    #[cfg(test)]
    fn run_prompt_with_applied_entry(
        &self,
        entry: &ProviderSettingsEntry,
        applied: &PeonAppliedState,
        prompt: String,
        timeout_secs_override: Option<u64>,
    ) -> ProviderRunResult {
        if !entry.enabled {
            return self.finish_failed_prompt_run(
                entry.id.clone(),
                AttemptOutcome::SkippedDisabled,
                None,
            );
        }
        if entry.effective_state() == ProviderEffectiveState::Capped {
            return self.finish_failed_prompt_run(
                entry.id.clone(),
                AttemptOutcome::SkippedCapped,
                None,
            );
        }

        let definitions = self.definitions();
        let Some(definition) = definitions.iter().find(|d| d.id == entry.id.as_str()) else {
            tracing::warn!("peon: no registry entry for provider");
            return self.finish_failed_prompt_run(entry.id.clone(), AttemptOutcome::Failed, None);
        };

        let resolved_model = (definition.supports_model || entry.id == "ollama")
            .then(|| applied.model.clone())
            .flatten();
        let (args, invocation_prompt) = build_peon_cli_args_and_stdin(
            PeonCliInvocation {
                default_args: &definition.default_args,
                model_arg_template: definition.model_arg_template.as_deref(),
                supports_model: definition.supports_model,
                prompt_transport: &definition.prompt_transport,
                reasoning_effort_args: &definition.reasoning_effort_args,
                explicit_model: resolved_model.as_deref(),
                reasoning_effort: applied.reasoning_effort.as_deref(),
            },
            prompt,
        );
        let timeout_secs = timeout_secs_override.unwrap_or(definition.timeout_secs);
        let result = self.runner.run_with_connection(ProviderRunRequest {
            id: &entry.id,
            command: &definition.command,
            args: &args,
            prompt: &invocation_prompt,
            timeout_secs,
            model: resolved_model.as_deref(),
            connection: (entry.id == "ollama")
                .then_some(applied.ollama_base_url.as_deref())
                .flatten(),
        });

        if result.success {
            if let Some(inference) = peon::parse_inference(&result.stdout) {
                let mut runtime = HashMap::new();
                runtime.insert(
                    entry.id.clone(),
                    ProviderRuntimeEntry {
                        provider_model: resolved_model.clone(),
                        ..Default::default()
                    },
                );
                *self.runtime.write().unwrap() = runtime.clone();
                let observation = ProviderObservation {
                    provider_id: entry.id.clone(),
                    provider_label: definition.label.clone(),
                    provider_model: resolved_model,
                    provider_state: provider_effective_state_str(entry.effective_state())
                        .to_string(),
                };
                return ProviderRunResult {
                    inference: Some(inference),
                    observation: Some(observation),
                    attempts: vec![AttemptRecord {
                        provider_id: entry.id.clone(),
                        outcome: AttemptOutcome::Succeeded,
                    }],
                    runtime,
                };
            }
        }

        let rt_entry = failed_runtime_entry(&entry.id, resolved_model, &result.stderr);
        self.finish_failed_prompt_run(entry.id.clone(), AttemptOutcome::Failed, Some(rt_entry))
    }

    fn run_prompt_with_applied_timeout(
        &self,
        prompt: String,
        timeout_secs_override: Option<u64>,
        applied: PeonAppliedState,
    ) -> ProviderRunResult {
        let settings = self.settings.read().unwrap().clone();
        let Some(applied_provider) = applied.provider.as_deref() else {
            return ProviderRunResult {
                inference: None,
                observation: None,
                attempts: Vec::new(),
                runtime: HashMap::new(),
            };
        };
        #[cfg(not(test))]
        {
            // All production Peon dispatch (Ollama and CLI) must route through
            // privacy_authority::peon_dispatch; never allow an unguarded bypass.
            let _ = (&settings, &prompt, timeout_secs_override);
            ProviderRunResult {
                inference: None,
                observation: None,
                attempts: vec![AttemptRecord {
                    provider_id: applied_provider.into(),
                    outcome: AttemptOutcome::BlockedPrivacy,
                }],
                runtime: HashMap::new(),
            }
        }
        #[cfg(test)]
        {
            let Some(applied_entry) = settings
                .providers
                .iter()
                .find(|entry| entry.id == applied_provider)
            else {
                return ProviderRunResult {
                    inference: None,
                    observation: None,
                    attempts: Vec::new(),
                    runtime: HashMap::new(),
                };
            };
            self.run_prompt_with_applied_entry(
                applied_entry,
                &applied,
                prompt,
                timeout_secs_override,
            )
        }
    }

    fn discover_models_http(&self, provider_id: &str) -> Result<Vec<String>, String> {
        let settings = self.settings.read().unwrap().clone();
        let base_url = match provider_id {
            "ollama" => &settings.ollama_base_url,
            _ => return Err(format!("no HTTP base URL configured for {provider_id}")),
        };

        let url = format!("{base_url}/api/tags");
        let client = HttpClient::new();

        let request_fut = client.get(&url).send();
        let resp = match block_on_http(async {
            tokio::time::timeout(Duration::from_secs(10), request_fut).await
        }) {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                let msg = if e.is_connect() {
                    format!("Ollama endpoint unreachable at {base_url}")
                } else if e.is_timeout() {
                    format!("Ollama request timed out for {url}")
                } else {
                    format!("Ollama request failed: {e}")
                };
                return Err(msg);
            }
            Err(_) => return Err(format!("Ollama request timed out for {url}")),
        };

        if !resp.status().is_success() {
            return Err(format!("Ollama returned HTTP {}", resp.status().as_u16()));
        }

        let body = block_on_http(resp.text())
            .map_err(|e| format!("failed to read Ollama response: {e}"))?;

        let tags: OllamaTagsResponse = serde_json::from_str(&body)
            .map_err(|e| format!("failed to parse Ollama /api/tags response: {e}"))?;

        if tags.models.is_empty() {
            return Err("Ollama returned an empty model list".to_string());
        }

        let models: Vec<String> = tags.models.into_iter().map(|m| m.name).collect();
        Ok(models)
    }
}

#[cfg(test)]
fn provider_effective_state_str(effective: ProviderEffectiveState) -> &'static str {
    match effective {
        ProviderEffectiveState::Healthy => "healthy",
        ProviderEffectiveState::Degraded => "degraded",
        ProviderEffectiveState::Capped => "capped",
        ProviderEffectiveState::Unknown => "unknown",
        ProviderEffectiveState::Disabled => "disabled",
    }
}

#[cfg(test)]
fn failed_runtime_entry(
    provider_id: &str,
    provider_model: Option<String>,
    raw_stderr: &str,
) -> ProviderRuntimeEntry {
    let stderr = raw_stderr.trim();
    if !stderr.is_empty() {
        let (summary, hint) = parse_error_hint(stderr);
        ProviderRuntimeEntry {
            provider_model,
            last_error_summary: Some(summary),
            reset_hint: hint,
        }
    } else {
        ProviderRuntimeEntry {
            provider_model,
            last_error_summary: Some(format!("provider {provider_id} failed")),
            ..Default::default()
        }
    }
}

pub(crate) struct PeonCliInvocation<'a> {
    pub(crate) default_args: &'a [String],
    pub(crate) model_arg_template: Option<&'a str>,
    pub(crate) supports_model: bool,
    pub(crate) prompt_transport: &'a PromptTransport,
    pub(crate) reasoning_effort_args: &'a [String],
    pub(crate) explicit_model: Option<&'a str>,
    pub(crate) reasoning_effort: Option<&'a str>,
}

pub(crate) fn build_peon_cli_args_and_stdin(
    invocation: PeonCliInvocation<'_>,
    prompt: String,
) -> (Vec<String>, String) {
    let PeonCliInvocation {
        default_args,
        model_arg_template,
        supports_model,
        prompt_transport,
        reasoning_effort_args,
        explicit_model,
        reasoning_effort,
    } = invocation;
    let model_arg = if supports_model {
        explicit_model
            .and_then(|model| model_arg_template.map(|template| template.replace("{model}", model)))
    } else {
        None
    };
    let effort_args = reasoning_effort
        .map(|effort| {
            reasoning_effort_args
                .iter()
                .map(|arg| arg.replace("{effort}", effort))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut args: Vec<String> = Vec::with_capacity(
        default_args.len() + effort_args.len() + model_arg.as_ref().map_or(0, |_| 1) + 1,
    );
    // Argument prompt transport ends with a prompt-consuming flag (e.g.
    // Copilot's `-p`), so model and effort arguments must precede default args
    // even when only one of them is present.
    match prompt_transport {
        PromptTransport::Argument => {
            if let Some(rendered) = &model_arg {
                args.push(rendered.clone());
            }
            args.extend(effort_args);
            args.extend(default_args.iter().cloned());
        }
        PromptTransport::Stdin => {
            args.extend(default_args.iter().cloned());
            args.extend(effort_args);
            if let Some(rendered) = &model_arg {
                args.push(rendered.clone());
            }
        }
    }
    let stdin = match prompt_transport {
        PromptTransport::Stdin => prompt,
        PromptTransport::Argument => {
            args.push(prompt);
            String::new()
        }
    };
    (args, stdin)
}

pub(crate) fn parse_error_hint(stderr: &str) -> (String, Option<String>) {
    if let Some(comma_pos) = stderr.find(',') {
        let summary = stderr[..comma_pos].trim().to_string();
        let after = stderr[comma_pos + 1..].trim();
        let hint = if after.is_empty() {
            None
        } else {
            Some(after.to_string())
        };
        (summary, hint)
    } else {
        (stderr.to_string(), None)
    }
}

fn classify_invocation_error(message: &str) -> ProviderOperationErrorCode {
    let lower = message.to_ascii_lowercase();
    if lower.contains("timed out") || lower.contains("timeout") {
        ProviderOperationErrorCode::Timeout
    } else if lower.contains("unauthorized") || lower.contains("http 401") {
        ProviderOperationErrorCode::Unauthorized
    } else if lower.contains("model failure")
        || lower.contains("http 404")
        || lower.contains("no ollama model")
    {
        ProviderOperationErrorCode::ModelFailure
    } else if lower.contains("unsupported") {
        ProviderOperationErrorCode::UnsupportedCapability
    } else {
        ProviderOperationErrorCode::ProviderFailure
    }
}

fn invocation_operation_error(message: &str) -> ProviderOperationError {
    ProviderOperationError {
        code: classify_invocation_error(message),
        message: if message.trim().is_empty() {
            "provider inference failed".into()
        } else {
            message.trim().into()
        },
    }
}

fn ollama_operation_error(response: &OllamaVerificationResponse) -> ProviderOperationError {
    let code = match response.reason_code {
        OllamaVerificationReasonCode::InvalidUrl => ProviderOperationErrorCode::Malformed,
        OllamaVerificationReasonCode::Unauthorized => ProviderOperationErrorCode::Unauthorized,
        OllamaVerificationReasonCode::Timeout => ProviderOperationErrorCode::Timeout,
        OllamaVerificationReasonCode::NoModelsReturned
        | OllamaVerificationReasonCode::AllModelsFiltered => {
            ProviderOperationErrorCode::ModelFailure
        }
        _ => ProviderOperationErrorCode::ProviderFailure,
    };
    ProviderOperationError {
        code,
        message: response
            .diagnostic
            .clone()
            .unwrap_or_else(|| "Ollama provider verification failed".into()),
    }
}

fn chrono_now() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Approximate ISO-8601 format
    let (y, mo, d, h, mi, s) = secs_to_datetime(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

fn secs_to_datetime(secs: u64) -> (u64, u64, u64, u64, u64, u64) {
    let s = secs % 60;
    let total_min = secs / 60;
    let mi = total_min % 60;
    let total_hours = total_min / 60;
    let h = total_hours % 24;
    let total_days = total_hours / 24;

    // Days since Unix epoch (1970-01-01)
    let mut year = 1970u64;
    let mut days = total_days;
    loop {
        let days_in_year = if is_leap(year) { 366 } else { 365 };
        if days < days_in_year {
            break;
        }
        days -= days_in_year;
        year += 1;
    }

    let month_days: &[u64] = if is_leap(year) {
        &[31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    } else {
        &[31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    };

    let mut month = 1u64;
    for &md in month_days {
        if days < md {
            break;
        }
        days -= md;
        month += 1;
    }

    (year, month, days + 1, h, mi, s)
}

fn is_leap(year: u64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

// --- Test helpers ---

#[cfg(test)]
pub struct FakeProvider {
    pub id: &'static str,
    stdout_val: String,
    version_stdout: Option<String>,
    stderr_val: String,
    exit_code: i32,
    sleep_ms: u64,
    call_count: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
    invocations: Option<std::sync::Arc<std::sync::Mutex<Vec<(Vec<String>, String)>>>>,
    models: Option<std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>>>,
    barriers: Option<(
        std::sync::Arc<std::sync::Barrier>,
        std::sync::Arc<std::sync::Barrier>,
    )>,
}

#[cfg(test)]
impl FakeProvider {
    pub fn new(id: &'static str) -> Self {
        Self {
            id,
            stdout_val: String::new(),
            version_stdout: None,
            stderr_val: String::new(),
            exit_code: 0,
            sleep_ms: 0,
            call_count: None,
            invocations: None,
            models: None,
            barriers: None,
        }
    }

    pub fn stdout(mut self, s: &str) -> Self {
        self.stdout_val = s.to_string();
        self
    }

    pub fn version(mut self, version: &str) -> Self {
        self.version_stdout = Some(version.into());
        self
    }

    pub fn stderr(mut self, s: &str) -> Self {
        self.stderr_val = s.to_string();
        self
    }

    pub fn exit_code(mut self, code: i32) -> Self {
        self.exit_code = code;
        self
    }

    pub fn sleep_ms(mut self, ms: u64) -> Self {
        self.sleep_ms = ms;
        self
    }

    pub fn with_counter(mut self, counter: std::sync::Arc<std::sync::atomic::AtomicUsize>) -> Self {
        self.call_count = Some(counter);
        self
    }

    pub fn with_invocations(
        mut self,
        invocations: std::sync::Arc<std::sync::Mutex<Vec<(Vec<String>, String)>>>,
    ) -> Self {
        self.invocations = Some(invocations);
        self
    }

    pub fn with_models(
        mut self,
        models: std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>>,
    ) -> Self {
        self.models = Some(models);
        self
    }

    pub fn with_barriers(
        mut self,
        entry: std::sync::Arc<std::sync::Barrier>,
        release: std::sync::Arc<std::sync::Barrier>,
    ) -> Self {
        self.barriers = Some((entry, release));
        self
    }
}

#[cfg(test)]
struct FakeRunner {
    specs: HashMap<String, FakeProvider>,
}

#[cfg(test)]
impl ProviderRunner for FakeRunner {
    fn uses_fake_provider(&self, id: &str) -> bool {
        self.specs.contains_key(id)
    }

    fn run_prepared(
        &self,
        id: &str,
        command: &mut Command,
        prompt: &str,
        timeout_secs: u64,
        model: Option<&str>,
    ) -> InvocationResult {
        let args = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        let mut result = self.run(id, "", &args, prompt, timeout_secs, model);
        if args == ["--version"] {
            if let Some(version) = self
                .specs
                .get(id)
                .and_then(|spec| spec.version_stdout.as_ref())
            {
                result.stdout = version.clone();
                result.stderr.clear();
                result.success = true;
            }
        }
        result
    }
    fn run(
        &self,
        id: &str,
        _command: &str,
        args: &[String],
        prompt: &str,
        timeout_secs: u64,
        model: Option<&str>,
    ) -> InvocationResult {
        match self.specs.get(id) {
            Some(spec) => {
                if let Some(ref counter) = spec.call_count {
                    counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                if let Some(ref invocations) = spec.invocations {
                    invocations
                        .lock()
                        .unwrap()
                        .push((args.to_vec(), prompt.to_owned()));
                }
                if let Some(ref models) = spec.models {
                    models.lock().unwrap().push(model.map(str::to_owned));
                }
                if let Some((entry, release)) = &spec.barriers {
                    entry.wait();
                    release.wait();
                }
                if spec.sleep_ms > 0 {
                    if spec.sleep_ms > timeout_secs.saturating_mul(1000) {
                        return InvocationResult {
                            launch_failure: false,
                            success: false,
                            exit_code: None,
                            stdout: String::new(),
                            stderr: "timed out".to_string(),
                        };
                    }
                    std::thread::sleep(std::time::Duration::from_millis(spec.sleep_ms));
                }
                InvocationResult {
                    launch_failure: false,
                    success: spec.exit_code == 0,
                    exit_code: Some(spec.exit_code),
                    stdout: spec.stdout_val.clone(),
                    stderr: spec.stderr_val.clone(),
                }
            }
            None => InvocationResult {
                launch_failure: false,
                success: false,
                exit_code: None,
                stdout: String::new(),
                stderr: format!("no fake configured for {id}"),
            },
        }
    }
}

#[cfg(test)]
impl ProviderManager {
    #[cfg(test)]
    pub fn mark_applied_for_tests(&self, provider: &str, model: Option<&str>) {
        let mut state = self.operation_state.lock().unwrap();
        state.applied.provider = Some(provider.to_string());
        state.applied.model = model.map(str::to_string);
        state.applied.connection_revision = 1;
    }

    pub fn for_tests(settings: ProviderSettingsPayload, fakes: Vec<FakeProvider>) -> Self {
        let specs: HashMap<String, FakeProvider> =
            fakes.into_iter().map(|f| (f.id.to_string(), f)).collect();
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let resolved =
            Arc::new(resolve_document(&builtins, &HarnessUserDocument::default()).unwrap());
        let manager = Self {
            registry: builtin_provider_registry(),
            harness_catalog: Some(Arc::new(RwLock::new(resolved))),
            settings: Arc::new(RwLock::new(settings)),
            applied_revision: Arc::new(RwLock::new(None)),
            runtime: Arc::new(RwLock::new(HashMap::new())),
            runner: Arc::new(FakeRunner { specs }),
            session_capped: Arc::new(RwLock::new(HashMap::new())),
            session_reset_hint: Arc::new(RwLock::new(HashMap::new())),
            session_checking: Arc::new(RwLock::new(HashSet::new())),
            operation_state: Arc::new(Mutex::new(ProviderOperationState::default())),
            apply_lock: Arc::new(Mutex::new(())),
            privacy_authority: None,
            #[cfg(test)]
            apply_parse_hook: None,
        };
        if let Some(selection) = manager.settings.read().unwrap().peon_selection.clone() {
            manager.mark_applied_for_tests(&selection.provider, Some(&selection.model));
        }
        manager
    }

    pub fn for_tests_with_registry(
        registry: Vec<ProviderDefinition>,
        settings: ProviderSettingsPayload,
        fakes: Vec<FakeProvider>,
    ) -> Self {
        let specs: HashMap<String, FakeProvider> =
            fakes.into_iter().map(|f| (f.id.to_string(), f)).collect();
        Self {
            registry,
            harness_catalog: None,
            settings: Arc::new(RwLock::new(settings)),
            applied_revision: Arc::new(RwLock::new(None)),
            runtime: Arc::new(RwLock::new(HashMap::new())),
            runner: Arc::new(FakeRunner { specs }),
            session_capped: Arc::new(RwLock::new(HashMap::new())),
            session_reset_hint: Arc::new(RwLock::new(HashMap::new())),
            session_checking: Arc::new(RwLock::new(HashSet::new())),
            operation_state: Arc::new(Mutex::new(ProviderOperationState::default())),
            apply_lock: Arc::new(Mutex::new(())),
            privacy_authority: None,
            #[cfg(test)]
            apply_parse_hook: None,
        }
    }
}

#[cfg(test)]
mod tests {
    const MAX_OLLAMA_TEST_REQUEST_BYTES: usize = 1024 * 1024;
    // Binding port 0 assigns a different ephemeral port, so no service can listen
    // at this destination. Unlike releasing a reserved port, this has no reuse race.
    const UNREACHABLE_OLLAMA_URL: &str = "http://127.0.0.1:0";

    use super::*;

    fn isolated_cli_config(test: &str) -> bool {
        if std::env::var("INFERENCE_TEST_CASE").as_deref() == Ok(test) {
            return false;
        }
        let directory = tempfile::tempdir().unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env("INFERENCE_TEST_CASE", test)
            .env("CODEX_HOME", directory.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        true
    }

    #[test]
    fn taskmaster_checks_shared_capabilities_without_changing_peon() {
        if isolated_cli_config(
            "providers::tests::taskmaster_checks_shared_capabilities_without_changing_peon",
        ) {
            return;
        }
        for id in ["ollama", "codex", "claude-code", "copilot", "opencode"] {
            let invocations = Arc::new(Mutex::new(Vec::new()));
            let manager = ProviderManager::for_tests(
                ProviderSettingsPayload {
                    peon_selection: Some(PeonSelection {
                        provider: "ollama".into(),
                        model: "independent-peon-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: Some("http://127.0.0.1:11435".into()),
                    }),
                    ..ProviderSettingsPayload::default()
                },
                vec![FakeProvider::new(id)
                    .version(if id == "codex" { "codex-cli 0.153.4" } else { "2.1.236 (Claude Code)" })
                    .stdout(match id {
                        "codex" => "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"{\\\"proposals\\\":[]}\"}}\n{\"type\":\"turn.completed\"}",
                        "claude-code" => "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"{\\\"proposals\\\":[]}\"}",
                        _ => "{\"proposals\":[]}",
                    })
                    .with_invocations(invocations.clone())],
            );
            let settings_before = serde_json::to_value(&*manager.settings.read().unwrap()).unwrap();
            let applied_before =
                serde_json::to_value(manager.operation_state.lock().unwrap().applied.clone())
                    .unwrap();
            // Current transport coverage, not the intended final provider matrix.
            assert_eq!(
                manager.supports_inference_only(id),
                matches!(id, "ollama" | "codex" | "claude-code"),
                "{id}"
            );
            let result = manager.invoke_taskmaster_prompt(
                id,
                "chosen-model",
                None,
                None,
                "bounded-context".into(),
            );
            let calls = invocations.lock().unwrap();
            if manager.supports_inference_only(id) {
                assert_eq!(result.unwrap(), "{\"proposals\":[]}", "{id}");
                assert_eq!(calls.len(), if id == "ollama" { 1 } else { 2 }, "{id}");
                if id != "ollama" {
                    assert_eq!(calls[0], (vec!["--version".into()], String::new()));
                }
                assert_eq!(calls.last().unwrap().1, "bounded-context");
            } else {
                assert_eq!(
                    result.unwrap_err().code,
                    ProviderOperationErrorCode::UnsupportedCapability,
                    "{id}"
                );
                assert!(
                    calls.is_empty(),
                    "unsupported transports must not invoke {id}"
                );
            }
            assert_eq!(
                serde_json::to_value(&*manager.settings.read().unwrap()).unwrap(),
                settings_before
            );
            assert_eq!(
                serde_json::to_value(manager.operation_state.lock().unwrap().applied.clone())
                    .unwrap(),
                applied_before
            );
            assert!(manager.runtime.read().unwrap().is_empty());
        }
    }

    #[test]
    fn taskmaster_rejects_incompatible_cli_before_sending_context() {
        if isolated_cli_config(
            "providers::tests::taskmaster_rejects_incompatible_cli_before_sending_context",
        ) {
            return;
        }
        for (id, version) in [
            ("codex", "codex-cli 0.100.0"),
            ("codex", "codex-cli 0.153.4-beta"),
            ("claude-code", "2.1.1 (Claude Code)"),
            ("claude-code", "unknown"),
            ("claude-code", "3.0.0 (Claude Code)"),
        ] {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let manager = ProviderManager::for_tests(
                ProviderSettingsPayload::default(),
                vec![FakeProvider::new(id)
                    .version(version)
                    .stdout("{}")
                    .with_invocations(calls.clone())],
            );
            let error = manager
                .invoke_taskmaster_prompt(id, "chosen", None, None, "private context".into())
                .unwrap_err();
            assert_eq!(
                error.code,
                ProviderOperationErrorCode::UnsupportedCapability,
                "{id}: {version}"
            );
            assert_eq!(
                *calls.lock().unwrap(),
                vec![(vec!["--version".into()], String::new())]
            );
        }
    }

    #[test]
    fn taskmaster_version_probe_failure_reports_exit_code_without_raw_output() {
        if isolated_cli_config(
            "providers::tests::taskmaster_version_probe_failure_reports_exit_code_without_raw_output",
        ) {
            return;
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let manager = ProviderManager::for_tests(
            ProviderSettingsPayload::default(),
            vec![FakeProvider::new("codex")
                .stderr("private version diagnostic")
                .exit_code(17)
                .with_invocations(calls.clone())],
        );

        let error = manager
            .invoke_taskmaster_prompt("codex", "chosen", None, None, "private context".into())
            .unwrap_err();

        assert_eq!(error.code, ProviderOperationErrorCode::ProviderFailure);
        assert!(error.message.contains("CLI compatibility check failed"));
        assert!(error.message.contains("CLI exit 17"));
        assert!(!error.message.contains("private"));
        assert_eq!(
            *calls.lock().unwrap(),
            vec![(vec!["--version".into()], String::new())]
        );
    }

    #[test]
    fn taskmaster_cli_failures_are_redacted_without_fallback_or_peon_mutation() {
        if isolated_cli_config("providers::tests::taskmaster_cli_failures_are_redacted_without_fallback_or_peon_mutation") { return; }
        for id in ["codex", "claude-code"] {
            for (stderr, stdout, exit, expected) in [
                (
                    "unauthorized credential-detail",
                    "",
                    1,
                    ProviderOperationErrorCode::Unauthorized,
                ),
                (
                    "timed out private-detail",
                    "",
                    1,
                    ProviderOperationErrorCode::Timeout,
                ),
                (
                    "failed to spawn private-path",
                    "",
                    1,
                    ProviderOperationErrorCode::ProviderFailure,
                ),
                (
                    "provider output exceeded 65536 bytes",
                    "",
                    1,
                    ProviderOperationErrorCode::ProviderFailure,
                ),
                (
                    "",
                    "not-json-private-detail",
                    0,
                    ProviderOperationErrorCode::Malformed,
                ),
            ] {
                let calls = Arc::new(Mutex::new(Vec::new()));
                let manager = ProviderManager::for_tests(
                    ProviderSettingsPayload::default(),
                    vec![FakeProvider::new(id)
                        .version(if id == "codex" {
                            "codex-cli 0.153.4"
                        } else {
                            "2.1.236 (Claude Code)"
                        })
                        .stderr(stderr)
                        .stdout(stdout)
                        .exit_code(exit)
                        .with_invocations(calls.clone())],
                );
                manager.mark_applied_for_tests("ollama", Some("peon-model"));
                let before =
                    serde_json::to_value(manager.operation_state.lock().unwrap().applied.clone())
                        .unwrap();
                let error = manager
                    .invoke_taskmaster_prompt(id, "selected-model", None, None, "context".into())
                    .unwrap_err();
                assert_eq!(error.code, expected);
                assert!(!error.message.contains("private"));
                assert!(!error.message.contains("credential-detail"));
                assert_eq!(calls.lock().unwrap().len(), 2);
                assert_eq!(
                    serde_json::to_value(manager.operation_state.lock().unwrap().applied.clone())
                        .unwrap(),
                    before
                );
                assert!(manager.runtime.read().unwrap().is_empty());
            }
        }
    }

    struct TestEntryBuilder {
        id: &'static str,
        enabled: bool,
        fallback_order: usize,
        model: Option<&'static str>,
        default_state: ProviderCapacityState,
        override_state: Option<ProviderCapacityState>,
    }

    impl TestEntryBuilder {
        fn new(id: &'static str) -> Self {
            let fallback_order = match id {
                "opencode" => 0,
                "claude-code" => 1,
                _ => 99,
            };
            Self {
                id,
                enabled: true,
                fallback_order,
                model: None,
                default_state: ProviderCapacityState::Healthy,
                override_state: None,
            }
        }

        fn enabled(mut self, v: bool) -> Self {
            self.enabled = v;
            self
        }
        fn default_state(mut self, s: ProviderCapacityState) -> Self {
            self.default_state = s;
            self
        }
        fn model(mut self, value: Option<&'static str>) -> Self {
            self.model = value;
            self
        }
        fn override_state(mut self, s: Option<ProviderCapacityState>) -> Self {
            self.override_state = s;
            self
        }

        fn build(self) -> ProviderSettingsEntry {
            ProviderSettingsEntry {
                id: self.id.to_string(),
                enabled: self.enabled,
                fallback_order: self.fallback_order,
                model: self.model.map(str::to_string),
                default_state: self.default_state,
                override_state: self.override_state,
            }
        }
    }

    fn entry(id: &'static str) -> TestEntryBuilder {
        TestEntryBuilder::new(id)
    }

    fn sample_settings(builders: Vec<TestEntryBuilder>) -> ProviderSettingsPayload {
        ProviderSettingsPayload {
            version: 1,
            revision: 1,
            peon_model: None,
            peon_selection: None,
            ollama_base_url: default_ollama_base_url(),
            providers: builders.into_iter().map(|b| b.build()).collect(),
        }
    }

    #[test]
    fn reconcile_harness_provider_settings_preserves_independent_custom_provider_state() {
        let settings = ProviderSettingsPayload {
            peon_selection: Some(PeonSelection {
                provider: "copilot-local".into(),
                model: "local-model".into(),
                reasoning_effort: None,
                ollama_base_url: None,
            }),
            providers: vec![
                entry("copilot")
                    .default_state(ProviderCapacityState::Degraded)
                    .model(Some("cloud-model"))
                    .override_state(Some(ProviderCapacityState::Degraded))
                    .build(),
                ProviderSettingsEntry {
                    id: "copilot-local".into(),
                    enabled: false,
                    fallback_order: 7,
                    model: Some("local-model".into()),
                    default_state: ProviderCapacityState::Unknown,
                    override_state: Some(ProviderCapacityState::Capped),
                },
                ProviderSettingsEntry {
                    id: "removed-provider".into(),
                    enabled: true,
                    fallback_order: 8,
                    model: Some("obsolete".into()),
                    default_state: ProviderCapacityState::Healthy,
                    override_state: None,
                },
            ],
            ..ProviderSettingsPayload::default()
        };
        let manager = ProviderManager::for_tests_with_registry(
            vec![
                ProviderDefinition {
                    id: "copilot".into(),
                    label: "Copilot".into(),
                    command: "copilot".into(),
                    default_args: vec![],
                    model_arg_template: Some("--model={model}".into()),
                    supports_model: true,
                    timeout_secs: 30,
                    prompt_transport: PromptTransport::Argument,
                    reasoning_effort_args: vec![],
                    model_discovery: None,
                },
                ProviderDefinition {
                    id: "copilot-local".into(),
                    label: "Copilot Local".into(),
                    command: "copilot-local".into(),
                    default_args: vec![],
                    model_arg_template: Some("--model={model}".into()),
                    supports_model: true,
                    timeout_secs: 30,
                    prompt_transport: PromptTransport::Argument,
                    reasoning_effort_args: vec![],
                    model_discovery: None,
                },
                ProviderDefinition {
                    id: "new-provider".into(),
                    label: "New Provider".into(),
                    command: "new-provider".into(),
                    default_args: vec![],
                    model_arg_template: None,
                    supports_model: false,
                    timeout_secs: 30,
                    prompt_transport: PromptTransport::Stdin,
                    reasoning_effort_args: vec![],
                    model_discovery: None,
                },
            ],
            settings,
            vec![],
        );

        manager.reconcile_harness_provider_settings();
        let settings = manager.settings.read().unwrap().clone();

        assert_eq!(
            settings
                .providers
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            ["copilot", "copilot-local", "new-provider"]
        );
        assert_eq!(settings.providers[0].model.as_deref(), Some("cloud-model"));
        assert_eq!(
            settings.providers[0].default_state,
            ProviderCapacityState::Degraded
        );
        assert_eq!(settings.providers[0].fallback_order, 99);
        assert_eq!(settings.providers[1].model.as_deref(), Some("local-model"));
        assert!(!settings.providers[1].enabled);
        assert_eq!(settings.providers[1].fallback_order, 7);
        assert_eq!(
            settings.providers[1].override_state,
            Some(ProviderCapacityState::Capped)
        );
        assert!(settings.providers[2].enabled);
        assert_eq!(settings.providers[2].fallback_order, 100);
        assert_eq!(
            settings.peon_selection.as_ref().unwrap().provider,
            "copilot-local"
        );
    }

    #[test]
    fn reconcile_harness_provider_settings_clears_missing_peon_selection() {
        let settings = ProviderSettingsPayload {
            peon_selection: Some(PeonSelection {
                provider: "copilot-local".into(),
                model: "local-model".into(),
                reasoning_effort: None,
                ollama_base_url: None,
            }),
            providers: vec![ProviderSettingsEntry {
                id: "copilot-local".into(),
                enabled: true,
                fallback_order: 0,
                model: Some("local-model".into()),
                default_state: ProviderCapacityState::Healthy,
                override_state: None,
            }],
            ..ProviderSettingsPayload::default()
        };
        let manager = ProviderManager::for_tests_with_registry(
            vec![ProviderDefinition {
                id: "copilot".into(),
                label: "Copilot".into(),
                command: "copilot".into(),
                default_args: vec![],
                model_arg_template: None,
                supports_model: false,
                timeout_secs: 30,
                prompt_transport: PromptTransport::Stdin,
                reasoning_effort_args: vec![],
                model_discovery: None,
            }],
            settings,
            vec![],
        );

        manager.reconcile_harness_provider_settings();
        let settings = manager.settings.read().unwrap().clone();

        assert_eq!(settings.providers.len(), 1);
        assert_eq!(settings.providers[0].id, "copilot");
        assert!(settings.peon_selection.is_none());
    }

    fn fake_provider(id: &'static str) -> FakeProvider {
        FakeProvider::new(id)
    }

    fn mark_applied(manager: &ProviderManager, provider: &str, model: Option<&str>) {
        let mut state = manager.operation_state.lock().unwrap();
        state.applied.provider = Some(provider.to_string());
        state.applied.model = model.map(str::to_string);
        state.applied.connection_revision = 1;
    }

    #[test]
    fn process_runner_returns_spawn_errors_without_panicking() {
        let runner = ProcessRunner;

        #[cfg(unix)]
        let (command, args) = ("true", Vec::new());
        #[cfg(windows)]
        let (command, args) = ("cmd", vec!["/C".to_string(), "exit 0".to_string()]);

        let success = runner.run("test", command, &args, "", 10, None);
        assert!(success.success);
        assert!(!success.launch_failure);

        let missing = runner.run(
            "test",
            "__orkworks_missing_provider_command__",
            &[],
            "",
            1,
            None,
        );
        assert!(!missing.success);
        assert!(missing.launch_failure);
        assert!(!missing.stderr.is_empty());

        let mut dispatch_gate = |spawn: &mut dyn FnMut() -> std::io::Result<()>| Some(spawn());
        let mut command = Command::new("__orkworks_missing_gated_provider_command__");
        let gated_missing = ProcessRunner.run_prepared_with_dispatch_gate(
            &mut command,
            "",
            1,
            false,
            &mut dispatch_gate,
        );
        assert!(!gated_missing.success);
        assert!(gated_missing.launch_failure);

        #[cfg(unix)]
        {
            use crate::test_support::make_test_executable;

            let dir = tempfile::tempdir().unwrap();
            let script = dir.path().join("provider-reports-missing-config");
            std::fs::write(
                &script,
                "#!/bin/sh\necho 'No such file or directory (os error 2): /private/config.toml' >&2\nexit 1\n",
            )
            .unwrap();
            make_test_executable(&script);

            let child_stderr = runner.run("codex", script.to_str().unwrap(), &[], "", 10, None);
            assert!(!child_stderr.launch_failure);
            let (_, summary) = inference::native_cli_failure_summary(
                "codex",
                &child_stderr.stderr,
                &child_stderr.stdout,
                child_stderr.launch_failure,
            );
            assert_eq!(summary, "provider failure");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_provider_launch_resolves_bare_shim_and_preserves_explicit_path() {
        use crate::test_support::FakePath;

        if isolated_cli_config(
            "providers::tests::windows_provider_launch_resolves_bare_shim_and_preserves_explicit_path",
        ) {
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let command = "orkworks-peon-provider-fixture";
        let shim = dir.path().join(format!("{command}.cmd"));
        std::fs::write(
            &shim,
            "@echo off\r\nif not \"%~1\"==\"exec\" exit /b 9\r\necho provider-ready\r\n",
        )
        .unwrap();
        let _path = FakePath::prepend(dir.path());

        let result = ProcessRunner.run("codex", command, &["exec".into()], "", 10, None);
        assert!(result.success, "{}", result.stderr);
        assert_eq!(result.stdout.trim(), "provider-ready");

        let explicit = format!(r".\{command}.cmd");
        assert_eq!(
            harness_provider_command(&explicit).get_program(),
            std::ffi::OsStr::new(&explicit),
        );
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_cleans_up_provider_that_closes_stdin_during_prompt_write() {
        use crate::test_support::make_test_executable;

        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("provider.pid");
        let script = dir.path().join("provider-closes-stdin");
        std::fs::write(
            &script,
            "#!/bin/sh\necho \"$$\" > \"$1\"\nexec 0<&-\nsleep 30\n",
        )
        .unwrap();
        make_test_executable(&script);

        let args = vec![pidfile.to_string_lossy().into_owned()];
        let prompt = "x".repeat(1024 * 1024);
        // The 10s budget is a test-chosen margin, not a production timeout:
        // the runner's single budget covers prompt write plus output, so it
        // starts counting from spawn submission and the child's fork/exec +
        // `exec 0<&-` latency counts against it. Under full-suite parallel
        // load that startup occasionally misses 1s, and the runner then
        // legitimately reports the separate "timed out" outcome instead of
        // the broken pipe this test pins (observed flake, issue #623). The
        // broken pipe normally lands within ~10ms of spawn, so the larger
        // margin costs nothing on a healthy host and stays bounded (the
        // child is SIGKILLed at the deadline); the cleanup and error-shape
        // assertions are unchanged.
        let result = ProcessRunner.run("test", script.to_str().unwrap(), &args, &prompt, 10, None);

        assert!(!result.success);
        assert!(
            result.stderr.contains("Broken pipe"),
            "expected broken-pipe prompt-write error, got {:?}",
            result.stderr
        );

        let child_pid: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        for _ in 0..40 {
            if unsafe { libc::kill(child_pid, 0) } != 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = unsafe { libc::kill(-child_pid, libc::SIGKILL) };
        panic!("provider {child_pid} survived failed prompt-write cleanup");
    }

    #[test]
    fn spawn_diagnostic_omits_private_prompt_and_error() {
        let log = tempfile::NamedTempFile::new().unwrap();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(std::sync::Arc::new(log.reopen().unwrap()))
            .finish();
        let outcome = tracing::subscriber::with_default(subscriber, || {
            ProcessRunner
                .run_prepared_with_spawn::<()>(
                    &mut Command::new("private-executable"),
                    PreparedProcessOptions {
                        prompt: "private-prompt",
                        timeout_secs: 10,
                        strict_stdout: false,
                        control: None,
                        verify_child: None,
                    },
                    |_, _| {
                        Ok(Err(std::io::Error::new(
                            std::io::ErrorKind::PermissionDenied,
                            "private-response token=private-secret",
                        )))
                    },
                )
                .unwrap()
        });
        let ProcessOutcome::Finished(result) = outcome else {
            panic!("spawn failure should return immediately");
        };
        assert!(!result.success);
        assert!(result.stderr.contains("private-response"));
        let text = std::fs::read_to_string(log.path()).unwrap();
        assert!(text.contains("failed to spawn"));
        assert!(!text.contains("private-"));
        assert!(text.contains("PermissionDenied"));
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_preserves_exit_code_when_prompt_write_fails_after_child_exit() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 0.1; exit 17"]);
        let prompt = "x".repeat(1024 * 1024);

        let result = ProcessRunner.run_prepared("codex", &mut command, &prompt, 10, None);

        assert!(!result.success);
        assert!(result.stderr.contains("Broken pipe"), "{}", result.stderr);
        assert_eq!(result.exit_code, Some(17));
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_waits_briefly_for_exit_after_prompt_write_fails() {
        use crate::test_support::make_test_executable;

        let dir = tempfile::tempdir().unwrap();
        let closed_stdin = dir.path().join("stdin-closed");
        let release_child = dir.path().join("release-child");
        let script = dir.path().join("provider-closes-stdin-then-exits");
        // The wait loop uses only shell builtins. An external `sleep` per pass costs a
        // process spawn, which a loaded hosted runner can stretch past the 250 ms grace.
        std::fs::write(
            &script,
            r#"#!/bin/sh
exec 0<&-
printf ready > "$1/stdin-closed"
while [ ! -e "$1/release-child" ]; do :; done
exit 17
"#,
        )
        .unwrap();
        make_test_executable(&script);

        let closed_stdin_for_monitor = closed_stdin.clone();
        let release_child_for_monitor = release_child.clone();
        let release_thread = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !closed_stdin_for_monitor.exists() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if !closed_stdin_for_monitor.exists() {
                return false;
            }
            // Well inside PROMPT_WRITE_EXIT_GRACE, also on a slow computer.
            std::thread::sleep(Duration::from_millis(20));
            std::fs::write(release_child_for_monitor, b"release").is_ok()
        });

        let args = vec![dir.path().to_string_lossy().into_owned()];
        let prompt = "x".repeat(1024 * 1024);
        let result = ProcessRunner.run("test", script.to_str().unwrap(), &args, &prompt, 10, None);

        assert!(release_thread.join().unwrap(), "child did not close stdin");
        assert!(!result.success);
        assert!(result.stderr.contains("Broken pipe"), "{}", result.stderr);
        assert_eq!(result.exit_code, Some(17));
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_uses_one_timeout_budget_for_prompt_and_output() {
        use crate::test_support::make_test_executable;

        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("provider-slowly-reads-prompt");
        std::fs::write(&script, "#!/bin/sh\nsleep 0.7\ncat >/dev/null\nsleep 30\n").unwrap();
        make_test_executable(&script);

        let started = std::time::Instant::now();
        let result = ProcessRunner.run(
            "test",
            script.to_str().unwrap(),
            &[],
            &"x".repeat(4 * 1024 * 1024),
            1,
            None,
        );

        assert!(!result.success);
        assert_eq!(result.stderr, "timed out");
        assert!(
            started.elapsed() < Duration::from_millis(1_500),
            "prompt and output used separate timeout budgets: {:?}",
            started.elapsed()
        );
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_times_out_with_zero_budget() {
        let result = ProcessRunner.run("test", "sleep", &["30".to_string()], "", 0, None);

        assert!(!result.success);
        assert_eq!(result.stderr, "timed out");
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_collects_stdout_and_stderr_after_child_exit() {
        let result = ProcessRunner.run(
            "test",
            "sh",
            &[
                "-c".to_string(),
                "printf 'provider stdout'; printf 'provider stderr' >&2".to_string(),
            ],
            "",
            1,
            None,
        );

        assert!(result.success);
        assert_eq!(result.stdout, "provider stdout");
        assert!(result.stderr.contains("provider stderr"));
    }

    #[cfg(windows)]
    #[test]
    fn process_runner_timeout_kills_and_waits_for_the_child() {
        let result = ProcessRunner.run(
            "test",
            "cmd",
            &["/C".to_string(), "ping -n 30 127.0.0.1 > NUL".to_string()],
            "",
            1,
            None,
        );

        assert!(!result.success);
        assert_eq!(result.stderr, "timed out");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "spawned by the native provider timeout test"]
    fn windows_provider_timeout_wrapper_fixture_child() {
        assert!(std::env::var_os("ORKWORKS_PROVIDER_TIMEOUT_FIXTURE_PID").is_some());
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "providers::tests::windows_provider_timeout_descendant_fixture_child",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        assert!(child.wait().unwrap().success());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "spawned by the native provider timeout wrapper"]
    fn windows_provider_timeout_descendant_fixture_child() {
        let receipt = std::env::var_os("ORKWORKS_PROVIDER_TIMEOUT_FIXTURE_PID").unwrap();
        std::fs::write(receipt, std::process::id().to_string()).unwrap();
        // Hold the inherited capture writers open, but exit naturally if the
        // runner's cleanup regresses. Never kill an unrelated PID on failure.
        std::thread::sleep(Duration::from_secs(30));
    }

    #[cfg(windows)]
    #[test]
    fn process_runner_timeout_kills_descendants_holding_pipes() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("descendant.pid");
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--ignored",
                "--exact",
                "providers::tests::windows_provider_timeout_wrapper_fixture_child",
            ])
            .env("ORKWORKS_PROVIDER_TIMEOUT_FIXTURE_PID", &pid_file)
            .current_dir(dir.path());
        let started = std::time::Instant::now();
        let result = ProcessRunner.run_prepared("test", &mut command, "", 1, None);

        assert!(!result.success);
        assert_eq!(result.stderr, "timed out");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timeout must terminate the descendant rather than wait for its natural exit"
        );

        let descendant_pid: u32 = std::fs::read_to_string(&pid_file)
            .expect("native descendant must publish its own PID before timeout")
            .trim()
            .parse()
            .unwrap();
        let task_list = Command::new("tasklist")
            .args([
                "/FI",
                &format!("PID eq {descendant_pid}"),
                "/NH",
                "/FO",
                "CSV",
            ])
            .output()
            .unwrap();
        assert!(
            task_list.status.success(),
            "query fixture process after timeout"
        );
        let task_list = String::from_utf8_lossy(&task_list.stdout);
        assert!(
            !task_list.contains(&format!(",\"{descendant_pid}\",")),
            "provider descendant {descendant_pid} survived timeout cleanup"
        );
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_timeout_terminates_descendants_holding_pipes() {
        use crate::test_support::make_test_executable;

        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("descendant.pid");
        let script = dir.path().join("provider-with-descendant");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nsleep 30 &\necho $! > {}\nwait\n",
                pidfile.display()
            ),
        )
        .unwrap();
        make_test_executable(&script);

        // Allow the helper shell to start and create its PID file even when
        // the full test suite is exercising the runner concurrently.
        let result = ProcessRunner.run("test", script.to_str().unwrap(), &[], "", 5, None);
        assert!(!result.success);

        let descendant_pid: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        for _ in 0..20 {
            if unsafe { libc::kill(descendant_pid, 0) } != 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = unsafe { libc::kill(descendant_pid, libc::SIGKILL) };
        panic!("provider descendant {descendant_pid} survived timeout cleanup");
    }

    // True while the kernel still reserves this child's PID, and so its process
    // group number, for the runner.
    #[cfg(unix)]
    fn child_identity_is_reserved(child: &std::process::Child) -> bool {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        unsafe { libc::waitid(libc::P_PID, child.id() as libc::id_t, &mut info, flags) == 0 }
    }

    #[cfg(unix)]
    fn spawn_piped_group_leader(script: &str) -> std::process::Child {
        Command::new("sh")
            .args(["-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap()
    }

    #[cfg(unix)]
    fn wait_until_gone(pid: i32) -> bool {
        // An orphan stays signalable until init reaps it, which can take seconds
        // in a container.
        for _ in 0..200 {
            if unsafe { libc::kill(pid, 0) } != 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[cfg(unix)]
    #[test]
    fn uncontrolled_prompt_write_failure_reserves_exited_leader_until_cleanup() {
        let mut child = spawn_piped_group_leader("exit 17");
        let reserved = std::cell::Cell::new(None);
        let terminate = |child: &mut std::process::Child| {
            reserved.set(Some(child_identity_is_reserved(child)));
            let _ = child.wait();
        };

        let outcome = write_prompt(
            &mut child,
            &"x".repeat(1024 * 1024),
            Instant::now() + Duration::from_secs(10),
            None,
            &terminate,
        );

        let Some(ProcessOutcome::Finished(result)) = outcome else {
            panic!("expected a failed prompt write");
        };
        assert_eq!(result.exit_code, Some(17));
        assert_eq!(reserved.get(), Some(true));
    }

    #[cfg(unix)]
    #[test]
    fn uncontrolled_output_deadline_reserves_exited_leader_until_cleanup() {
        // The test keeps its own copy of the output pipe open, standing in for
        // a descendant that left the provider's process group.
        let (reader, writer) = std::io::pipe().unwrap();
        let mut child = Command::new("true")
            .stdout(writer.try_clone().unwrap())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        child.stdout = Some(std::os::fd::OwnedFd::from(reader).into());
        let reserved = std::cell::Cell::new(None);
        let terminate = |child: &mut std::process::Child| {
            reserved.set(Some(child_identity_is_reserved(child)));
            let _ = child.wait();
        };

        let mut threads = spawn_capture_threads(&mut child);
        let exit_deadline = Instant::now() + Duration::from_secs(10);
        let exited = wait_for_exit(&mut child, exit_deadline, None, &terminate, &mut threads);
        assert!(exited.is_ok());
        assert_eq!(reserved.get(), None);
        let output = collect_output(
            &mut child,
            Instant::now() + Duration::from_millis(50),
            None,
            &terminate,
            &mut threads,
            None,
        );
        drop(writer);

        assert!(matches!(output, Err(ProcessOutcome::TimedOut)));
        assert_eq!(reserved.get(), Some(true));
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_does_not_signal_a_group_after_losing_the_leader() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("descendant-survived");
        let child = spawn_piped_group_leader(&format!(
            "(sleep 1; : > '{}') >/dev/null 2>&1 &",
            marker.display()
        ));
        // Reap behind the runner's back. The descendant still in the group
        // writes its marker only if the group was not signalled.
        let leader = child.id() as libc::pid_t;
        assert_eq!(
            unsafe { libc::waitpid(leader, std::ptr::null_mut(), 0) },
            leader
        );

        let outcome = ProcessRunner.finish_child(child, "", 5, false, None);

        assert!(matches!(
            outcome,
            ProcessOutcome::Finished(InvocationResult { success: false, .. })
        ));
        let limit = Instant::now() + Duration::from_secs(5);
        while !marker.exists() && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            marker.exists(),
            "signalled a group whose leader was already reaped"
        );
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_timeout_terminates_group_after_leader_exits() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("descendant.pid");
        let script = format!("sleep 30 & echo $! > '{}'", pidfile.display());

        let result = ProcessRunner.run("test", "sh", &["-c".into(), script], "", 2, None);

        assert_eq!(result.stderr, "timed out");
        let descendant: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        if !wait_until_gone(descendant) {
            let _ = unsafe { libc::kill(descendant, libc::SIGKILL) };
            panic!("provider descendant {descendant} survived timeout cleanup");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn process_runner_survives_provider_spawn_from_a_multithreaded_parent() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let worker_active = Arc::new(AtomicBool::new(true));
        let worker_flag = Arc::clone(&worker_active);
        let worker = std::thread::spawn(move || {
            while worker_flag.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
        });
        let invocations = (0..4)
            .map(|_| std::thread::spawn(|| ProcessRunner.run("test", "true", &[], "", 1, None)))
            .collect::<Vec<_>>();

        worker_active.store(false, Ordering::Relaxed);
        worker.join().expect("worker thread should stop cleanly");
        for invocation in invocations {
            assert!(
                invocation
                    .join()
                    .expect("provider thread should stop cleanly")
                    .success
            );
        }
    }

    fn registry_with(fakes: Vec<FakeProvider>) -> Vec<FakeProvider> {
        fakes
    }

    #[test]
    fn provider_settings_entry_deserializes_missing_model_as_none() {
        let payload = serde_json::json!({
            "id": "copilot",
            "enabled": true,
            "fallbackOrder": 0,
            "defaultState": "healthy",
            "overrideState": null
        });

        let entry: ProviderSettingsEntry = serde_json::from_value(payload).unwrap();

        assert_eq!(entry.model, None);
    }

    #[test]
    fn provider_settings_entry_deserializes_explicit_model_string() {
        let payload = serde_json::json!({
            "id": "copilot",
            "enabled": true,
            "fallbackOrder": 0,
            "model": "  llama3  ",
            "defaultState": "healthy",
            "overrideState": null
        });

        let entry: ProviderSettingsEntry = serde_json::from_value(payload).unwrap();

        assert_eq!(entry.model.as_deref(), Some("  llama3  "));
    }

    #[test]
    fn inference_uses_entry_model_for_invocation_and_observation() {
        let invocations = Arc::new(std::sync::Mutex::new(Vec::new()));
        let manager = ProviderManager::for_tests_with_registry(
            vec![ProviderDefinition {
                id: "custom-ai".into(),
                label: "Custom AI".into(),
                command: "custom-ai".into(),
                default_args: vec![],
                model_arg_template: Some("--model={model}".into()),
                supports_model: true,
                timeout_secs: 30,
                prompt_transport: PromptTransport::Stdin,
                reasoning_effort_args: vec![],
                model_discovery: None,
            }],
            ProviderSettingsPayload {
                peon_model: Some("global-model".into()),
                ..sample_settings(vec![entry("custom-ai").model(Some(" entry-model "))])
            },
            vec![fake_provider("custom-ai")
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)
                .with_invocations(invocations.clone())],
        );
        mark_applied(&manager, "custom-ai", Some("entry-model"));

        let result = manager.run_inference(&["terminal line".to_owned()]);

        assert_eq!(
            result
                .inference
                .as_ref()
                .unwrap()
                .observed_status
                .as_deref(),
            Some("working")
        );
        assert_eq!(
            result
                .observation
                .as_ref()
                .unwrap()
                .provider_model
                .as_deref(),
            Some("entry-model")
        );
        assert_eq!(
            invocations.lock().unwrap()[0].0,
            vec!["--model=entry-model"]
        );
    }

    #[test]
    fn failed_provider_runtime_retains_resolved_model_for_diagnostics() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![custom_provider_definition()],
            sample_settings(vec![entry("custom-ai").model(Some("timeout-model"))]),
            vec![fake_provider("custom-ai")
                .stderr("request timed out")
                .exit_code(1)],
        );
        mark_applied(&manager, "custom-ai", Some("timeout-model"));

        let result = manager.run_inference(&["terminal line".to_string()]);

        assert!(result.inference.is_none());
        assert_eq!(
            result.runtime["custom-ai"].provider_model.as_deref(),
            Some("timeout-model")
        );
    }

    #[test]
    fn inference_uses_global_model_when_entry_model_is_whitespace() {
        let invocations = Arc::new(std::sync::Mutex::new(Vec::new()));
        let manager = ProviderManager::for_tests_with_registry(
            vec![ProviderDefinition {
                id: "custom-ai".into(),
                label: "Custom AI".into(),
                command: "custom-ai".into(),
                default_args: vec![],
                model_arg_template: Some("--model={model}".into()),
                supports_model: true,
                timeout_secs: 30,
                prompt_transport: PromptTransport::Stdin,
                reasoning_effort_args: vec![],
                model_discovery: None,
            }],
            ProviderSettingsPayload {
                peon_model: Some(" global-model ".into()),
                ..sample_settings(vec![entry("custom-ai").model(Some("   "))])
            },
            vec![fake_provider("custom-ai")
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)
                .with_invocations(invocations.clone())],
        );
        mark_applied(&manager, "custom-ai", Some("global-model"));

        let result = manager.run_inference(&["terminal line".to_owned()]);

        assert_eq!(
            result
                .observation
                .as_ref()
                .unwrap()
                .provider_model
                .as_deref(),
            Some("global-model")
        );
        assert_eq!(
            invocations.lock().unwrap()[0].0,
            vec!["--model=global-model"]
        );
    }

    #[test]
    fn inference_omits_model_argument_for_provider_without_model_support() {
        let invocations = Arc::new(std::sync::Mutex::new(Vec::new()));
        let models = Arc::new(std::sync::Mutex::new(Vec::new()));
        let manager = ProviderManager::for_tests_with_registry(
            vec![ProviderDefinition {
                id: "fixture-cli".into(),
                label: "Fixture CLI".into(),
                command: "fixture-cli".into(),
                default_args: vec!["--stdin".into()],
                model_arg_template: Some("--model={model}".into()),
                supports_model: false,
                timeout_secs: 30,
                prompt_transport: PromptTransport::Stdin,
                reasoning_effort_args: vec![],
                model_discovery: None,
            }],
            ProviderSettingsPayload {
                peon_model: Some("global-model".into()),
                ..sample_settings(vec![entry("fixture-cli").model(Some("provider-model"))])
            },
            vec![fake_provider("fixture-cli")
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)
                .with_invocations(invocations.clone())
                .with_models(models.clone())],
        );
        mark_applied(&manager, "fixture-cli", None);

        let result = manager.run_inference(&["terminal line".to_owned()]);

        assert!(result.inference.is_some());
        assert_eq!(result.observation.unwrap().provider_model.as_deref(), None);
        assert_eq!(invocations.lock().unwrap()[0].0, vec!["--stdin"]);
        assert_eq!(models.lock().unwrap().as_slice(), &[None]);
    }

    #[derive(Debug)]
    enum OllamaTestServerError {
        LoopbackUnavailable(String),
        Failure(String),
    }

    fn accept_ollama_test_connection(
        listener: &std::net::TcpListener,
    ) -> Result<std::net::TcpStream, OllamaTestServerError> {
        let accept_deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            match listener.accept() {
                Ok((stream, _)) => return Ok(stream),
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < accept_deadline =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    return Err(OllamaTestServerError::LoopbackUnavailable(format!(
                        "Ollama test server accept timed out after 2s: {error}"
                    )));
                }
                Err(error) => {
                    return Err(OllamaTestServerError::Failure(format!(
                        "Ollama test server did not accept a connection: {error}"
                    )));
                }
            }
        }
    }

    fn parse_ollama_test_content_length(headers: &str) -> Result<usize, OllamaTestServerError> {
        let content_length_value = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("Content-Length")
                    .then_some(value.trim())
            })
            .ok_or_else(|| {
                OllamaTestServerError::Failure(
                    "Ollama test server request is missing Content-Length header".into(),
                )
            })?;
        content_length_value.parse::<usize>().map_err(|error| {
            OllamaTestServerError::Failure(format!(
                "Ollama test server received invalid Content-Length '{content_length_value}': {error}"
            ))
        })
    }

    fn read_ollama_test_request_headers(
        stream: &mut std::net::TcpStream,
    ) -> Result<(Vec<u8>, usize), OllamaTestServerError> {
        let mut request = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => {
                    return Err(OllamaTestServerError::Failure(
                        "Ollama test server received EOF before request headers".into(),
                    ))
                }
                Err(error) => {
                    return Err(OllamaTestServerError::Failure(format!(
                        "Ollama test server header read failed: {error}"
                    )))
                }
                Ok(n) => {
                    request.extend_from_slice(&chunk[..n]);
                    if request.len() > MAX_OLLAMA_TEST_REQUEST_BYTES {
                        return Err(OllamaTestServerError::Failure(
                            "Ollama test server request exceeded size cap".into(),
                        ));
                    }
                    if let Some(pos) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                        let headers_end = pos.checked_add(4).ok_or_else(|| {
                            OllamaTestServerError::Failure(
                                "Ollama test server header length overflowed".into(),
                            )
                        })?;
                        return Ok((request, headers_end));
                    }
                }
            }
        }
    }

    fn read_ollama_test_request_body(
        stream: &mut std::net::TcpStream,
    ) -> Result<String, OllamaTestServerError> {
        let (mut request, headers_end) = read_ollama_test_request_headers(stream)?;
        let headers = String::from_utf8_lossy(&request[..headers_end]);
        let content_length = parse_ollama_test_content_length(&headers)?;
        let body_end = headers_end
            .checked_add(content_length)
            .filter(|&end| end <= MAX_OLLAMA_TEST_REQUEST_BYTES)
            .ok_or_else(|| {
                OllamaTestServerError::Failure(
                    "Ollama test server request body exceeded size cap".into(),
                )
            })?;
        let mut chunk = [0_u8; 4096];
        while request.len() < body_end {
            match stream.read(&mut chunk) {
                Ok(0) => {
                    return Err(OllamaTestServerError::Failure(
                        "Ollama test server received a truncated request".into(),
                    ))
                }
                Ok(n) => {
                    request.extend_from_slice(&chunk[..n]);
                    if request.len() > MAX_OLLAMA_TEST_REQUEST_BYTES {
                        return Err(OllamaTestServerError::Failure(
                            "Ollama test server request exceeded size cap".into(),
                        ));
                    }
                }
                Err(error) => {
                    return Err(OllamaTestServerError::Failure(format!(
                        "Ollama test server read failed: {error}"
                    )))
                }
            }
        }
        String::from_utf8(request[headers_end..body_end].to_vec()).map_err(|error| {
            OllamaTestServerError::Failure(format!(
                "Ollama test server received invalid UTF-8 body: {error}"
            ))
        })
    }

    fn serve_single_ollama_test_request(
        listener: std::net::TcpListener,
        captured_body: std::sync::Arc<std::sync::Mutex<String>>,
    ) -> Result<(), OllamaTestServerError> {
        let mut stream = accept_ollama_test_connection(&listener)?;
        // Accepted sockets inherit nonblocking mode on macOS; the reads below
        // need blocking I/O so their explicit timeouts can wait for headers.
        stream.set_nonblocking(false).map_err(|error| {
            OllamaTestServerError::Failure(format!(
                "Ollama test server failed to set blocking mode: {error}"
            ))
        })?;
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .map_err(|error| {
                OllamaTestServerError::Failure(format!(
                    "Ollama test server failed to set read timeout: {error}"
                ))
            })?;
        *captured_body.lock().unwrap() = read_ollama_test_request_body(&mut stream)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .map_err(|error| {
                OllamaTestServerError::Failure(format!(
                    "Ollama test server failed to set write timeout: {error}"
                ))
            })?;
        let body =
            r#"{"response":"{\"observedStatus\":\"working\",\"confidence\":0.9}","done":true}"#;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .map_err(|error| {
            OllamaTestServerError::Failure(format!(
                "Ollama test server failed to write response: {error}"
            ))
        })
    }

    #[test]
    fn ollama_request_uses_resolved_entry_model() {
        let listener = match std::net::TcpListener::bind(("127.0.0.1", 0)) {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("skipping Ollama request test: loopback bind failed: {error}");
                return;
            }
        };
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let request_body = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let captured_body = request_body.clone();
        let server =
            std::thread::spawn(move || serve_single_ollama_test_request(listener, captured_body));

        let manager = ProviderManager::new();
        manager.apply_settings(ProviderSettingsPayload {
            peon_model: Some("global-model".into()),
            peon_selection: None,
            ollama_base_url: format!("http://{address}"),
            providers: vec![entry("ollama").model(Some("ollama-entry-model")).build()],
            ..sample_settings(vec![])
        });
        mark_applied(&manager, "ollama", Some("ollama-entry-model"));

        let result = manager.run_inference(&["terminal line".to_owned()]);
        match server.join().expect("Ollama test server thread panicked") {
            Ok(()) => {}
            Err(OllamaTestServerError::LoopbackUnavailable(diagnostic)) => {
                eprintln!("skipping Ollama request test: loopback unavailable: {diagnostic}");
                return;
            }
            Err(OllamaTestServerError::Failure(error)) => {
                panic!("Ollama test server failed: {error}");
            }
        }

        assert!(result.inference.is_some());
        assert_eq!(
            result.observation.unwrap().provider_model.as_deref(),
            Some("ollama-entry-model")
        );
        let body: serde_json::Value = serde_json::from_str(&request_body.lock().unwrap()).unwrap();
        assert_eq!(body["model"], "ollama-entry-model");
    }

    #[test]
    fn http_runner_rejects_unsupported_provider() {
        let runner = HttpRunner {
            settings: Arc::new(RwLock::new(ProviderSettingsPayload::default())),
        };

        let result = runner.run("unsupported", "", &[], "prompt", 1, Some("model"));

        assert!(!result.success);
        assert_eq!(
            result.stderr,
            "HttpRunner does not support provider unsupported"
        );
    }

    #[test]
    fn ollama_send_rechecks_dispatch_gate_after_a_pending_poll() {
        struct NoopWake;
        impl std::task::Wake for NoopWake {
            fn wake(self: Arc<Self>) {}
        }

        let mut polls = 0;
        let mut send = Box::pin(std::future::poll_fn(|_| {
            polls += 1;
            std::task::Poll::<Result<reqwest::Response, reqwest::Error>>::Pending
        }));
        let waker = std::task::Waker::from(Arc::new(NoopWake));
        let mut context = std::task::Context::from_waker(&waker);
        let allowed = std::cell::Cell::new(true);
        let mut gate_calls = 0;
        let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| {
            gate_calls += 1;
            allowed.get().then(|| start())
        };

        assert!(matches!(
            poll_http_send_with_dispatch_gate(send.as_mut(), &mut context, &mut gate, None),
            std::task::Poll::Pending
        ));
        allowed.set(false);
        assert!(matches!(
            poll_http_send_with_dispatch_gate(send.as_mut(), &mut context, &mut gate, None),
            std::task::Poll::Ready(Err(HttpReadError::DispatchRejected))
        ));
        assert_eq!(gate_calls, 2);
        assert_eq!(polls, 1, "stale send future must not be polled again");
    }

    #[test]
    fn http_runner_preserves_ollama_no_model_error() {
        let runner = HttpRunner {
            settings: Arc::new(RwLock::new(ProviderSettingsPayload::default())),
        };

        let result = runner.run("ollama", "", &[], "prompt", 1, None);

        assert!(!result.success);
        assert_eq!(result.stderr, "no Ollama model selected in Peon settings");
    }

    #[test]
    fn skips_disabled_and_capped_providers_before_spawn() {
        let manager = ProviderManager::for_tests(
            sample_settings(vec![
                entry("opencode")
                    .enabled(false)
                    .default_state(ProviderCapacityState::Healthy),
                entry("claude-code").override_state(Some(ProviderCapacityState::Capped)),
            ]),
            registry_with(vec![
                fake_provider("opencode"),
                fake_provider("claude-code"),
            ]),
        );
        mark_applied(&manager, "claude-code", None);

        let result = manager.run_inference(&["terminal line".to_string()]);

        assert!(result.inference.is_none());
        assert_eq!(result.attempts.len(), 1);
        assert_eq!(result.attempts[0].outcome, AttemptOutcome::SkippedCapped);
    }

    #[test]
    fn apply_settings_canonicalizes_legacy_copilot_and_discards_non_peon_provider_ids() {
        let payload = sample_settings(vec![
            entry("copilot").enabled(false),
            entry("gh-copilot"),
            entry("gemini"),
            entry("antigravity"),
        ]);
        let manager = ProviderManager::for_tests(payload.clone(), vec![fake_provider("copilot")]);

        manager.apply_settings(payload);
        mark_applied(&manager, "copilot", None);

        let response = manager.get_providers_response();
        let provider_ids = response
            .providers
            .iter()
            .map(|provider| provider.id.as_str())
            .collect::<Vec<_>>();
        assert!(provider_ids.contains(&"copilot"));
        assert!(!provider_ids.contains(&"gemini"));
        assert!(!provider_ids.contains(&"antigravity"));

        let result = manager.run_inference(&["terminal line".to_owned()]);
        assert_eq!(result.attempts.len(), 1);
        assert_eq!(result.attempts[0].provider_id, "copilot");
        assert_eq!(result.attempts[0].outcome, AttemptOutcome::SkippedDisabled);
    }

    #[test]
    fn apply_settings_runs_legacy_copilot_as_canonical_provider() {
        let payload = sample_settings(vec![entry("gh-copilot")]);
        let manager = ProviderManager::for_tests(
            payload.clone(),
            vec![
                fake_provider("copilot").stdout(r#"{"observedStatus":"working","confidence":0.9}"#)
            ],
        );

        manager.apply_settings(payload);
        mark_applied(&manager, "copilot", None);

        let result = manager.run_inference(&["terminal line".to_owned()]);
        assert_eq!(result.attempts.len(), 1);
        assert_eq!(result.attempts[0].provider_id, "copilot");
        assert_eq!(result.attempts[0].outcome, AttemptOutcome::Succeeded);
    }

    #[test]
    fn apply_settings_trims_provider_and_global_models_and_clears_whitespace() {
        let payload = ProviderSettingsPayload {
            peon_model: Some("  global-model  ".into()),
            peon_selection: None,
            providers: vec![
                entry("copilot").model(Some("  llama3  ")).build(),
                entry("claude-code").model(Some("   ")).build(),
            ],
            ..sample_settings(vec![])
        };
        let manager = ProviderManager::for_tests(
            ProviderSettingsPayload::default(),
            vec![fake_provider("copilot"), fake_provider("claude-code")],
        );

        manager.apply_settings(payload);

        let settings = manager.settings.read().unwrap().clone();
        assert_eq!(settings.peon_model.as_deref(), Some("global-model"));
        assert_eq!(settings.providers[0].model.as_deref(), Some("llama3"));
        assert_eq!(settings.providers[1].model, None);
    }

    #[test]
    fn argument_prompt_transport_appends_the_prompt_without_writing_stdin() {
        let invocations = Arc::new(std::sync::Mutex::new(Vec::new()));
        let manager = ProviderManager::for_tests_with_registry(
            vec![ProviderDefinition {
                id: "copilot".into(),
                label: "Copilot".into(),
                command: "copilot".into(),
                default_args: vec!["-p".into()],
                model_arg_template: None,
                supports_model: false,
                timeout_secs: 30,
                prompt_transport: PromptTransport::Argument,
                reasoning_effort_args: vec![],
                model_discovery: None,
            }],
            sample_settings(vec![entry("copilot")]),
            vec![fake_provider("copilot")
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)
                .with_invocations(invocations.clone())],
        );
        mark_applied(&manager, "copilot", None);

        manager.run_inference(&["terminal line".to_owned()]);

        let captured = invocations.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].0[0], "-p");
        assert!(captured[0].0[1].contains("terminal line"));
        assert_eq!(captured[0].1, "");
    }

    #[test]
    fn argument_prompt_transport_places_the_model_flag_before_the_prompt_tail() {
        // Copilot's Peon invocation ends with `-s -p "<prompt>"`; `-p` consumes
        // the next argument, so a `--model=…` appended between `-p` and the
        // prompt would be swallowed as the prompt text. The rendered model
        // argument must precede the `default_args` tail, with the prompt last.
        let invocations = Arc::new(std::sync::Mutex::new(Vec::new()));
        let manager = ProviderManager::for_tests_with_registry(
            vec![ProviderDefinition {
                id: "copilot".into(),
                label: "Copilot".into(),
                command: "copilot".into(),
                default_args: vec![
                    "--available-tools=".into(),
                    "--allow-all-tools".into(),
                    "--no-custom-instructions".into(),
                    "-s".into(),
                    "-p".into(),
                ],
                model_arg_template: Some("--model={model}".into()),
                supports_model: true,
                timeout_secs: 30,
                prompt_transport: PromptTransport::Argument,
                reasoning_effort_args: vec!["--config".into(), "reasoning={effort}".into()],
                model_discovery: None,
            }],
            ProviderSettingsPayload {
                peon_model: Some("claude-sonnet-4.6".into()),
                ..sample_settings(vec![entry("copilot")])
            },
            vec![fake_provider("copilot")
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)
                .with_invocations(invocations.clone())],
        );
        mark_applied(&manager, "copilot", Some("claude-sonnet-4.6"));
        manager
            .operation_state
            .lock()
            .unwrap()
            .applied
            .reasoning_effort = Some("high".into());

        manager.run_inference(&["terminal line".to_owned()]);

        let captured = invocations.lock().unwrap();
        assert_eq!(captured.len(), 1);
        let args = &captured[0].0;
        // Model and effort flags first, before the harness's own tail flags…
        assert_eq!(args[0], "--model=claude-sonnet-4.6");
        assert_eq!(args[1], "--config");
        assert_eq!(args[2], "reasoning=high");
        assert_eq!(args[3], "--available-tools=");
        // …and the prompt stays last, directly after `-p`.
        assert_eq!(args[7], "-p");
        assert_eq!(args.len(), 9);
        assert!(args[8].contains("terminal line"));
        assert_eq!(captured[0].1, "");
    }

    #[test]
    fn applied_provider_failure_does_not_fall_back_to_second_provider() {
        let manager = ProviderManager::for_tests(
            sample_settings(vec![entry("opencode"), entry("claude-code")]),
            registry_with(vec![
                fake_provider("opencode")
                    .stderr("usage limit reached, resets in 2h")
                    .exit_code(1),
                fake_provider("claude-code")
                    .stdout(r#"{"observedStatus":"working","confidence":0.9}"#),
            ]),
        );
        mark_applied(&manager, "opencode", None);

        let result = manager.run_inference(&["terminal line".to_string()]);

        assert!(result.inference.is_none());
        assert_eq!(
            result.runtime["opencode"].last_error_summary.as_deref(),
            Some("usage limit reached")
        );
        assert_eq!(
            result.runtime["opencode"].reset_hint.as_deref(),
            Some("resets in 2h")
        );
        assert!(!result.runtime.contains_key("claude-code"));
    }

    #[test]
    fn disabling_the_applied_provider_clears_its_stale_runtime_state() {
        let manager = ProviderManager::for_tests(
            sample_settings(vec![entry("opencode")]),
            registry_with(vec![fake_provider("opencode")
                .stderr("usage limit reached, resets in 2h")
                .exit_code(1)]),
        );
        mark_applied(&manager, "opencode", None);

        let failed = manager.run_inference(&["terminal line".to_string()]);
        assert_eq!(
            failed.runtime["opencode"].last_error_summary.as_deref(),
            Some("usage limit reached")
        );

        manager.apply_settings(sample_settings(vec![entry("opencode").enabled(false)]));

        let after_disable = manager.run_inference(&["terminal line".to_string()]);
        assert!(
            after_disable.runtime.is_empty(),
            "disabling the applied provider must clear its stale runtime entry, not leave it \
             stuck for get_providers_response()"
        );
    }

    #[test]
    fn get_providers_response_exposes_last_runtime_state() {
        let manager = ProviderManager::for_tests(
            sample_settings(vec![entry("opencode"), entry("claude-code")]),
            registry_with(vec![
                fake_provider("opencode")
                    .stderr("usage limit reached, resets in 2h")
                    .exit_code(1),
                fake_provider("claude-code")
                    .stdout(r#"{"observedStatus":"working","confidence":0.9}"#),
            ]),
        );
        mark_applied(&manager, "opencode", None);

        let _ = manager.run_inference(&["terminal line".to_string()]);
        let response = manager.get_providers_response();

        let opencode = response
            .providers
            .iter()
            .find(|provider| provider.id == "opencode")
            .unwrap();
        assert_eq!(
            opencode.runtime.last_error_summary.as_deref(),
            Some("usage limit reached")
        );
        assert_eq!(opencode.runtime.reset_hint.as_deref(), Some("resets in 2h"));

        let claude = response
            .providers
            .iter()
            .find(|provider| provider.id == "claude-code")
            .unwrap();
        assert_eq!(claude.runtime.provider_model, None);
    }

    #[test]
    fn get_providers_response_includes_projected_provider_metadata() {
        let manager = ProviderManager::new();
        manager.reconcile_harness_provider_settings();

        let response = manager.get_providers_response();
        let copilot = response
            .providers
            .iter()
            .find(|provider| provider.id == "copilot")
            .expect("embedded Copilot should project as a provider");
        assert_eq!(copilot.origin, "builtin");
        assert_eq!(copilot.harness_id.as_deref(), Some("copilot"));

        let ollama = response
            .providers
            .iter()
            .find(|provider| provider.id == "ollama")
            .expect("Ollama should remain available");
        assert_eq!(ollama.origin, "standalone");
        assert_eq!(ollama.harness_id, None);
        let json = serde_json::to_value(response).unwrap();
        for (id, supported) in [
            ("ollama", true),
            ("codex", true),
            ("claude-code", true),
            ("copilot", false),
            ("opencode", false),
        ] {
            let provider = json["providers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["id"] == id)
                .unwrap();
            assert_eq!(
                provider["inferenceOnly"], supported,
                "wire capability for {id}"
            );
        }
    }

    #[test]
    fn pending_capacity_overrides_runtime_state_for_enabled_provider() {
        let manager = ProviderManager::for_tests(
            sample_settings(vec![entry("opencode")]),
            registry_with(vec![fake_provider("opencode")]),
        );

        manager.update_session_capping(
            HashMap::from([("opencode".into(), false)]),
            HashMap::new(),
            HashSet::from(["opencode".into()]),
        );

        let response = manager.get_providers_response();
        let opencode = response
            .providers
            .iter()
            .find(|provider| provider.id == "opencode")
            .unwrap();
        assert_eq!(opencode.effective_state, "checking_capacity");
    }

    #[test]
    fn disabled_provider_stays_disabled_when_pending() {
        let manager = ProviderManager::for_tests(
            sample_settings(vec![entry("opencode").enabled(false)]),
            registry_with(vec![fake_provider("opencode")]),
        );

        manager.update_session_capping(
            HashMap::from([("opencode".into(), false)]),
            HashMap::new(),
            HashSet::from(["opencode".into()]),
        );

        let response = manager.get_providers_response();
        let opencode = response
            .providers
            .iter()
            .find(|provider| provider.id == "opencode")
            .unwrap();
        assert_eq!(opencode.effective_state, "disabled");
    }

    #[test]
    fn list_models_returns_empty_when_no_list_command_configured() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![ProviderDefinition {
                id: "test-provider".into(),
                label: "Test".into(),
                command: "test".into(),
                default_args: vec![],
                model_arg_template: None,
                supports_model: false,
                timeout_secs: 30,
                prompt_transport: PromptTransport::Stdin,
                reasoning_effort_args: vec![],
                model_discovery: None,
            }],
            sample_settings(vec![]),
            vec![],
        );

        let result = manager.discover_models("test-provider").unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn list_models_returns_static_models_when_no_command() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![ProviderDefinition {
                id: "claude-code".into(),
                label: "Claude Code".into(),
                command: "claude".into(),
                default_args: vec![],
                model_arg_template: None,
                supports_model: false,
                timeout_secs: 30,
                prompt_transport: PromptTransport::Stdin,
                reasoning_effort_args: vec![],
                model_discovery: Some(ModelCapability::Static {
                    models: vec!["sonnet".into(), "opus".into(), "haiku".into()],
                }),
            }],
            sample_settings(vec![]),
            vec![],
        );

        let result = manager.discover_models("claude-code").unwrap();
        assert_eq!(result, vec!["sonnet", "opus", "haiku"]);
    }

    #[test]
    fn provider_manager_uses_supplied_harness_peon_configs() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![ProviderDefinition {
                id: "custom-ai".into(),
                label: "Custom AI".into(),
                command: "custom-ai-peon".into(),
                default_args: vec!["infer".into()],
                model_arg_template: Some("--model={model}".into()),
                supports_model: true,
                timeout_secs: 7,
                prompt_transport: PromptTransport::Stdin,
                reasoning_effort_args: vec![],
                model_discovery: Some(ModelCapability::Static {
                    models: vec!["custom-small".into(), "custom-large".into()],
                }),
            }],
            sample_settings(vec![]),
            vec![],
        );

        let result = manager.discover_models("custom-ai").unwrap();
        assert_eq!(result, vec!["custom-small", "custom-large"]);
    }

    #[cfg(unix)]
    #[test]
    fn model_discovery_runs_a_declared_command_without_arguments() {
        use crate::test_support::make_test_executable;

        let dir = tempfile::tempdir().unwrap();
        let command = dir.path().join("list-models");
        std::fs::write(&command, "#!/bin/sh\nprintf 'command-model\\n'").unwrap();
        make_test_executable(&command);

        let manager = ProviderManager::for_tests_with_registry(
            vec![ProviderDefinition {
                id: "command-provider".into(),
                label: "Command provider".into(),
                command: "provider".into(),
                default_args: vec![],
                model_arg_template: Some("--model={model}".into()),
                supports_model: true,
                // Generous: under full-suite parallel load even a `printf`
                // fixture can take more than a second to spawn and run; the
                // timeout is fixture plumbing, not the behavior under test.
                timeout_secs: 30,
                prompt_transport: PromptTransport::Stdin,
                reasoning_effort_args: vec![],
                model_discovery: Some(ModelCapability::Command {
                    command: command.to_string_lossy().into_owned(),
                    args: vec![],
                }),
            }],
            ProviderSettingsPayload::default(),
            vec![],
        );

        assert!(
            manager
                .capabilities("command-provider")
                .unwrap()
                .model_discovery
        );
        assert_eq!(
            manager.discover_models("command-provider").unwrap(),
            vec!["command-model"]
        );
    }

    #[cfg(windows)]
    #[test]
    fn codex_app_server_discovery_resolves_npm_command_shim() {
        use crate::test_support::FakePath;

        let dir = tempfile::tempdir().unwrap();
        let name = "orkworks-codex-model-fixture";
        std::fs::write(dir.path().join(name), "#!/bin/sh\nexit 99\n").unwrap();
        std::fs::write(
            dir.path().join(format!("{name}.cmd")),
            // Read complete lines even when consecutive requests arrive together.
            concat!(
                "@echo off\r\n",
                "powershell.exe -NoProfile -NonInteractive -Command \"",
                "$ErrorActionPreference = 'Stop'; ",
                "$request = [Console]::ReadLine() | ConvertFrom-Json; ",
                "if ($request.method -ne 'initialize' -or $request.id -ne 1) { exit 1 }; ",
                "@{id = 1; result = @{}} | ConvertTo-Json -Compress; ",
                "$request = [Console]::ReadLine() | ConvertFrom-Json; ",
                "if ($request.method -ne 'initialized') { exit 2 }; ",
                "$request = [Console]::ReadLine() | ConvertFrom-Json; ",
                "if ($request.method -ne 'model/list' -or $request.id -ne 2) { exit 3 }; ",
                "@{id = 2; result = @{data = @(@{id = 'windows-shim-model'})}} ",
                "| ConvertTo-Json -Compress -Depth 4\"\r\n",
            ),
        )
        .unwrap();
        let _path = FakePath::prepend(dir.path());
        let manager = ProviderManager::for_tests(sample_settings(vec![]), vec![]);

        let models = manager.discover_codex_session_models(name).unwrap();
        assert_eq!(models[0].id, "windows-shim-model");
    }

    #[cfg(unix)]
    #[test]
    fn codex_app_server_discovery_performs_handshake_and_returns_capabilities() {
        let dir = tempfile::tempdir().unwrap();
        let command = dir.path().join("codex");
        let script = r#"#!/usr/bin/env python3
import json
import select
import sys

for line in sys.stdin:
    request = json.loads(line)
    if request["method"] == "initialize":
        assert request["params"]["clientInfo"]["version"] == "__ORKWORKS_VERSION__"
        print('{"id":1,"result":{}}', flush=True)
    elif request["method"] == "model/list":
        # Like the real server, stop on input EOF before returning pending work.
        if select.select([sys.stdin], [], [], 0.1)[0]:
            sys.exit(24)
        print('{"id":2,"result":{"data":[{"id":"gpt-live","displayName":"GPT Live","supportedReasoningEfforts":[{"reasoningEffort":"high","description":"Deep"}],"defaultReasoningEffort":"high"}]}}', flush=True)
        break
"#
        .replace("__ORKWORKS_VERSION__", env!("CARGO_PKG_VERSION"));
        crate::test_support::write_test_executable(&command, &script);

        let manager = ProviderManager::for_tests_with_registry(
            vec![ProviderDefinition {
                id: "codex".into(),
                label: "Codex".into(),
                command: command.display().to_string(),
                default_args: vec!["exec".into()],
                model_arg_template: Some("--model={model}".into()),
                supports_model: true,
                timeout_secs: 2,
                prompt_transport: PromptTransport::Stdin,
                reasoning_effort_args: vec![
                    "--config".into(),
                    "model_reasoning_effort={effort}".into(),
                ],
                model_discovery: Some(ModelCapability::CodexAppServer),
            }],
            sample_settings(vec![]),
            vec![],
        );

        let options = manager
            .discover_codex_session_models(command.to_str().unwrap())
            .unwrap();
        assert_eq!(options[0].display_name, "GPT Live");
        assert_eq!(options[0].reasoning_efforts[0].id, "high");
    }

    #[cfg(unix)]
    #[test]
    fn taskmaster_discovery_ignores_models_override() {
        use crate::test_support::make_test_executable;

        let dir = tempfile::tempdir().unwrap();
        let codex = dir.path().join("fixed-codex");
        std::fs::write(
            &codex,
            r#"#!/bin/sh
[ "$1" = "app-server" ] && [ "$2" = "--stdio" ] || exit 22
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*) printf '%s\n' '{"id":1,"result":{}}' ;;
    *'"method":"model/list"'*) printf '%s\n' '{"id":2,"result":{"data":[{"id":"fixed-codex-model","displayName":"Fixed Codex"}]}}'; break ;;
  esac
done
"#,
        )
        .unwrap();
        make_test_executable(&codex);
        let override_marker = dir.path().join("override-was-run");
        let override_command = dir.path().join("mutable-model-command");
        std::fs::write(
            &override_command,
            format!("#!/bin/sh\ntouch '{}'\n", override_marker.display()),
        )
        .unwrap();
        make_test_executable(&override_command);
        let manager = ProviderManager::for_tests_with_registry(
            vec![ProviderDefinition {
                id: "codex".into(),
                label: "Codex".into(),
                command: "codex".into(),
                default_args: vec![],
                model_arg_template: None,
                supports_model: true,
                timeout_secs: 2,
                prompt_transport: PromptTransport::Stdin,
                reasoning_effort_args: vec![],
                model_discovery: Some(ModelCapability::Command {
                    command: override_command.display().to_string(),
                    args: vec![],
                }),
            }],
            sample_settings(vec![]),
            vec![],
        );

        let models = manager
            .discover_taskmaster_models_with_codex_command(
                native_inference::NativeProfile::Codex,
                None,
                codex.to_str().unwrap(),
            )
            .unwrap();
        assert_eq!(models[0].id, "fixed-codex-model");
        assert_eq!(models[0].display_name, "Fixed Codex");
        assert!(!override_marker.exists());
    }

    #[test]
    fn list_models_returns_error_for_unknown_provider() {
        let manager = ProviderManager::for_tests(sample_settings(vec![]), vec![]);

        let err = manager.discover_models("nonexistent").unwrap_err();
        assert!(err.contains("unknown provider"));
    }

    #[test]
    fn ollama_provider_definition_in_registry() {
        let registry = builtin_provider_registry();
        let ollama = registry.iter().find(|d| d.id == "ollama");
        assert!(ollama.is_some());
        let ollama = ollama.unwrap();
        assert_eq!(ollama.label, "Ollama");
        assert!(ollama.is_http_model_discovery());
        assert!(ollama.supports_model_discovery());
        assert_eq!(
            native_inference::NativeProfile::from_provider_definition(ollama),
            Some(native_inference::NativeProfile::Ollama)
        );
    }

    #[test]
    fn ollama_run_inference_fails_when_no_runner_configured() {
        let manager = ProviderManager::for_tests(
            ProviderSettingsPayload {
                version: 1,
                revision: 1,
                peon_model: None,
                peon_selection: None,
                ollama_base_url: "http://127.0.0.1:11434".to_string(),
                providers: vec![ProviderSettingsEntry {
                    id: "ollama".to_string(),
                    enabled: true,
                    fallback_order: 0,
                    model: None,
                    default_state: ProviderCapacityState::Healthy,
                    override_state: None,
                }],
            },
            vec![],
        );
        mark_applied(&manager, "ollama", Some("llama3"));
        let result = manager.run_inference(&["test".to_string()]);
        assert!(result.inference.is_none());
        assert_eq!(result.attempts.len(), 1);
        assert_eq!(result.attempts[0].outcome, AttemptOutcome::Failed);
    }

    #[test]
    fn ollama_disabled_is_skipped() {
        let manager = ProviderManager::for_tests(
            ProviderSettingsPayload {
                version: 1,
                revision: 1,
                peon_model: None,
                peon_selection: None,
                ollama_base_url: "http://127.0.0.1:11434".to_string(),
                providers: vec![ProviderSettingsEntry {
                    id: "ollama".to_string(),
                    enabled: false,
                    fallback_order: 0,
                    model: None,
                    default_state: ProviderCapacityState::Healthy,
                    override_state: None,
                }],
            },
            vec![],
        );
        mark_applied(&manager, "ollama", Some("llama3"));
        let result = manager.run_inference(&["test".to_string()]);
        assert!(result.inference.is_none());
        assert_eq!(result.attempts[0].outcome, AttemptOutcome::SkippedDisabled);
    }

    #[test]
    fn ollama_list_models_http_reaches_endpoint_or_fails_gracefully() {
        let manager = ProviderManager::for_tests(
            ProviderSettingsPayload {
                version: 1,
                revision: 1,
                peon_model: None,
                peon_selection: None,
                ollama_base_url: UNREACHABLE_OLLAMA_URL.to_string(),
                providers: vec![],
            },
            vec![],
        );
        // This bypasses FakeRunner — discover_models() dispatches on ModelCapability::Http
        let result = manager.discover_models("ollama");
        assert!(
            result.is_err(),
            "expected connection failure at {UNREACHABLE_OLLAMA_URL}"
        );
        let e = result.unwrap_err();
        assert!(
            e.contains("unreachable") || e.contains("connection refused"),
            "expected connection failure, got: {e}"
        );
    }

    #[test]
    fn normalize_ollama_base_url_trims_and_strips_trailing_slash() {
        let normalized = normalize_ollama_base_url(" http://127.0.0.1:11434/ ").unwrap();
        assert_eq!(normalized, "http://127.0.0.1:11434");

        let normalized = normalize_ollama_base_url("http://localhost:11434//").unwrap();
        assert_eq!(normalized, "http://localhost:11434");
    }

    #[test]
    fn normalize_ollama_base_url_rejects_non_origin_urls() {
        let err = normalize_ollama_base_url("http://127.0.0.1:11434/api/tags").unwrap_err();
        assert!(err.contains("origin-only"));
    }

    #[test]
    fn provider_settings_payload_round_trips_and_applies_normalized_selection() {
        let payload = serde_json::json!({
            "version": 2,
            "revision": 4,
            "peonSelection": {
                "provider": " ollama ",
                "model": " llama3.2:3b ",
                "ollamaBaseUrl": " http://127.0.0.1:11434/ "
            },
            "ollamaBaseUrl": "http://127.0.0.1:11434",
            "providers": []
        });
        let decoded: ProviderSettingsPayload = serde_json::from_value(payload).unwrap();
        assert_eq!(
            decoded.peon_selection.as_ref().unwrap().model,
            " llama3.2:3b "
        );
        let encoded = serde_json::to_value(&decoded).unwrap();
        assert_eq!(encoded["peonSelection"]["provider"], " ollama ");

        let normalized = normalize_peon_selection(
            decoded.peon_selection,
            &["ollama".to_string()].into_iter().collect(),
        );
        assert_eq!(
            normalized.unwrap().ollama_base_url.as_deref(),
            Some("http://127.0.0.1:11434")
        );
    }

    #[test]
    fn applying_provider_settings_normalizes_selection() {
        let manager = ProviderManager::for_tests(
            ProviderSettingsPayload {
                peon_selection: Some(PeonSelection {
                    provider: " ollama ".into(),
                    model: " llama3.2:3b ".into(),
                    reasoning_effort: None,
                    ollama_base_url: Some(" http://127.0.0.1:11434/ ".into()),
                }),
                ..ProviderSettingsPayload::default()
            },
            vec![],
        );
        let status = manager.apply_settings(ProviderSettingsPayload {
            peon_selection: Some(PeonSelection {
                provider: "ollama".into(),
                model: " llama3.2:3b ".into(),
                reasoning_effort: None,
                ollama_base_url: Some(" http://127.0.0.1:11434/ ".into()),
            }),
            ..ProviderSettingsPayload::default()
        });
        assert_eq!(status.applied_revision, Some(0));
        assert_eq!(
            manager
                .settings
                .read()
                .unwrap()
                .peon_selection
                .as_ref()
                .unwrap()
                .model,
            "llama3.2:3b"
        );
        assert_eq!(
            manager
                .settings
                .read()
                .unwrap()
                .peon_selection
                .as_ref()
                .unwrap()
                .ollama_base_url
                .as_deref(),
            Some("http://127.0.0.1:11434")
        );
    }

    #[test]
    fn peon_selection_normalizes_provider_model_and_ollama_url() {
        let valid = ["ollama".to_string()].into_iter().collect();
        let selection = PeonSelection {
            provider: " ollama ".into(),
            model: " llama3.2:3b ".into(),
            reasoning_effort: None,
            ollama_base_url: Some(" http://127.0.0.1:11434/ ".into()),
        };

        assert_eq!(
            normalize_peon_selection(Some(selection), &valid),
            Some(PeonSelection {
                provider: "ollama".into(),
                model: "llama3.2:3b".into(),
                reasoning_effort: None,
                ollama_base_url: Some("http://127.0.0.1:11434".into()),
            })
        );
    }

    #[test]
    fn peon_selection_rejects_invalid_or_empty_provider_and_model() {
        let valid = ["copilot".to_string()].into_iter().collect();
        assert_eq!(
            normalize_peon_selection(
                Some(PeonSelection {
                    provider: "gemini".into(),
                    model: "model".into(),
                    reasoning_effort: None,
                    ollama_base_url: None
                }),
                &valid,
            ),
            None
        );
        assert_eq!(
            normalize_peon_selection(
                Some(PeonSelection {
                    provider: "copilot".into(),
                    model: "  ".into(),
                    reasoning_effort: None,
                    ollama_base_url: None
                }),
                &valid,
            ),
            None
        );
    }

    #[test]
    fn filter_peon_candidate_models_excludes_embedding_names_case_insensitively() {
        let (models, excluded) = filter_peon_candidate_models(vec![
            "llama3.1:latest".into(),
            "nomic-embed-text".into(),
            "BGE-EMBED-M3:latest".into(),
        ]);

        assert_eq!(models, vec!["llama3.1:latest"]);
        assert_eq!(excluded, vec!["BGE-EMBED-M3:latest", "nomic-embed-text"]);
    }

    #[test]
    fn verify_ollama_all_models_filtered_is_connected_empty() {
        let response = build_ollama_verification_response(
            "http://127.0.0.1:11434".into(),
            vec!["nomic-embed-text".into()],
        );

        assert!(response.ok);
        assert_eq!(response.status, OllamaVerificationStatus::ConnectedEmpty);
        assert!(response.models.is_empty());
        assert_eq!(
            response.reason_code,
            OllamaVerificationReasonCode::AllModelsFiltered
        );
    }

    #[test]
    fn verify_ollama_unreachable_maps_to_failed_response() {
        let manager = ProviderManager::for_tests(ProviderSettingsPayload::default(), vec![]);

        let response = manager.verify_ollama(UNREACHABLE_OLLAMA_URL);
        assert!(!response.ok);
        assert_eq!(response.status, OllamaVerificationStatus::Failed);
        assert_eq!(
            response.reason_code,
            OllamaVerificationReasonCode::Unreachable
        );
    }

    #[test]
    fn verify_ollama_invalid_url_maps_to_failed_response() {
        let manager = ProviderManager::for_tests(ProviderSettingsPayload::default(), vec![]);

        let response = manager.verify_ollama("http://127.0.0.1:11434/api");
        assert!(!response.ok);
        assert_eq!(response.status, OllamaVerificationStatus::Failed);
        assert_eq!(
            response.reason_code,
            OllamaVerificationReasonCode::InvalidUrl
        );
    }

    fn custom_provider_definition() -> ProviderDefinition {
        ProviderDefinition {
            id: "custom-ai".into(),
            label: "Custom AI".into(),
            command: "custom-ai".into(),
            default_args: vec![],
            model_arg_template: Some("--model={model}".into()),
            supports_model: true,
            timeout_secs: 1,
            prompt_transport: PromptTransport::Stdin,
            reasoning_effort_args: vec![],
            model_discovery: Some(ModelCapability::Static {
                models: vec!["discovered-model".into()],
            }),
        }
    }

    fn second_custom_provider_definition() -> ProviderDefinition {
        ProviderDefinition {
            id: "other-ai".into(),
            label: "Other AI".into(),
            command: "other-ai".into(),
            default_args: vec![],
            model_arg_template: Some("--model={model}".into()),
            supports_model: true,
            timeout_secs: 1,
            prompt_transport: PromptTransport::Stdin,
            reasoning_effort_args: vec![],
            model_discovery: Some(ModelCapability::Static {
                models: vec!["other-model".into()],
            }),
        }
    }

    fn staged_selection(provider: &str, model: &str) -> PeonSelection {
        PeonSelection {
            provider: provider.into(),
            model: model.into(),
            reasoning_effort: None,
            ollama_base_url: None,
        }
    }

    #[test]
    fn codex_model_list_parser_preserves_display_names_and_reasoning_efforts() {
        let options = parse_codex_model_list(
            r#"{"id":1,"result":{"data":[{"id":"gpt-5.3-codex","model":"gpt-5.3-codex","displayName":"GPT-5.3-Codex","supportedReasoningEfforts":[{"reasoningEffort":"low","description":"Fast"},{"reasoningEffort":"high","description":"Deep"}],"defaultReasoningEffort":"low"}]}}"#,
        )
        .expect("valid app-server model/list response");
        assert_eq!(options[0].id, "gpt-5.3-codex");
        assert_eq!(options[0].display_name, "GPT-5.3-Codex");
        assert_eq!(options[0].reasoning_efforts[1].id, "high");
        assert_eq!(options[0].default_reasoning_effort.as_deref(), Some("low"));
    }

    #[test]
    fn codex_model_list_parser_rejects_error_responses() {
        let error = parse_codex_model_list(
            r#"{"id":1,"error":{"code":-32601,"message":"method not found"}}"#,
        )
        .expect_err("app-server errors must not become an empty catalog");
        assert!(error.contains("method not found"));
    }

    #[test]
    fn generic_provider_verification_returns_capabilities_and_models() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![custom_provider_definition()],
            ProviderSettingsPayload::default(),
            vec![fake_provider("custom-ai")
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)],
        );

        let response = manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 1,
            })
            .expect("provider verification should succeed");

        assert!(response.ok);
        assert!(response.capabilities.connectivity);
        assert!(response.capabilities.model_discovery);
        assert!(response.capabilities.provider_default);
        assert!(response.capabilities.test_inference);
        assert_eq!(response.models, vec!["discovered-model"]);
    }

    #[test]
    fn default_only_provider_verification_returns_capabilities_without_apply_support() {
        let mut definition = custom_provider_definition();
        definition.model_arg_template = None;
        definition.supports_model = false;
        definition.model_discovery = None;
        let manager = ProviderManager::for_tests_with_registry(
            vec![definition],
            ProviderSettingsPayload::default(),
            vec![fake_provider("custom-ai")
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)],
        );

        let response = manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 1,
            })
            .expect("default-only providers should still verify connectivity");

        assert!(response.capabilities.connectivity);
        assert!(!response.capabilities.model_discovery);
        assert!(response.capabilities.provider_default);
        assert!(!response.capabilities.test_inference);
        assert!(response.models.is_empty());
    }

    #[test]
    fn verification_rejects_unknown_provider_as_structured_error() {
        let manager = ProviderManager::for_tests(ProviderSettingsPayload::default(), vec![]);
        let error = manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "missing".into(),
                ollama_base_url: None,
                generation: 1,
            })
            .expect_err("unknown providers must not verify");

        assert_eq!(error.code, ProviderOperationErrorCode::UnknownProvider);
    }

    #[test]
    fn verification_rejects_missing_provider_as_malformed_error() {
        let manager = ProviderManager::for_tests(ProviderSettingsPayload::default(), vec![]);
        let error = manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "  ".into(),
                ollama_base_url: None,
                generation: 1,
            })
            .expect_err("a missing provider must be rejected");

        assert_eq!(error.code, ProviderOperationErrorCode::Malformed);
    }

    #[test]
    fn provider_verification_timeout_is_structured() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![custom_provider_definition()],
            ProviderSettingsPayload::default(),
            vec![fake_provider("custom-ai")
                .sleep_ms(1_100)
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)],
        );

        let error = manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 1,
            })
            .expect_err("a timed-out provider must not verify");

        assert_eq!(error.code, ProviderOperationErrorCode::Timeout);
    }

    #[test]
    fn test_and_apply_uses_manual_model_and_updates_active_state_after_valid_inference() {
        let models = Arc::new(std::sync::Mutex::new(Vec::new()));
        let manager = ProviderManager::for_tests_with_registry(
            vec![custom_provider_definition()],
            ProviderSettingsPayload::default(),
            vec![fake_provider("custom-ai")
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)
                .with_models(models.clone())],
        );

        manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 2,
            })
            .expect("provider verification should succeed before Apply");

        let applied = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("custom-ai", "manual-model"),
                generation: 2,
                skip_test: false,
            })
            .expect("manual model should be applyable");

        assert_eq!(applied.provider.as_deref(), Some("custom-ai"));
        assert_eq!(applied.model.as_deref(), Some("manual-model"));
        assert!(applied.applied_at.is_some());
        assert_eq!(manager.get_applied().provider.as_deref(), Some("custom-ai"));
        assert_eq!(
            models.lock().unwrap().as_slice(),
            &[None, Some("manual-model".into())]
        );
    }

    #[test]
    fn changed_applied_peon_selection_requires_durable_revocation() {
        use crate::privacy_authority::Store;
        let temp = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::new(temp.path().to_path_buf()));
        let mut manager = ProviderManager::for_tests_with_registry(
            vec![custom_provider_definition()],
            ProviderSettingsPayload::default(),
            vec![fake_provider("custom-ai")
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)],
        );
        manager.set_privacy_authority_for_tests(store.clone());
        let apply = |generation, model| {
            manager
                .verify_provider(PeonProviderVerifyRequest {
                    provider: "custom-ai".into(),
                    ollama_base_url: None,
                    generation,
                })
                .unwrap();
            manager.test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("custom-ai", model),
                generation,
                skip_test: true,
            })
        };
        apply(1, "first").unwrap();
        apply(2, "first").unwrap();
        assert_eq!(store.inspect().unwrap().revision, None);

        let changed = apply(3, "second").unwrap();
        assert_eq!(changed.model.as_deref(), Some("second"));
        assert!(store.inspect().unwrap().revision.is_some());

        std::fs::write(temp.path().join("privacy/authority.json"), b"malformed").unwrap();
        let error = apply(4, "third").unwrap_err();
        assert_eq!(
            error.code,
            ProviderOperationErrorCode::PrivacyRevocationRequired
        );
        assert_eq!(manager.get_applied(), changed);
        assert!(store.locally_denied());
        let corrupt = store.inspect_corruption().unwrap();
        store.recover_corrupt(corrupt).unwrap();
        let retried = apply(5, "third").unwrap();
        assert_eq!(retried.model.as_deref(), Some("third"));
        assert!(!store.locally_denied());
    }

    #[test]
    fn test_and_apply_with_skip_test_applies_without_invoking_provider() {
        let models = Arc::new(std::sync::Mutex::new(Vec::new()));
        let manager = ProviderManager::for_tests_with_registry(
            vec![custom_provider_definition()],
            ProviderSettingsPayload::default(),
            vec![fake_provider("custom-ai")
                .stdout("this output is not json")
                .with_models(models.clone())],
        );

        manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 1,
            })
            .expect("verification only requires a successful invocation");

        let applied = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("custom-ai", "manual-model"),
                generation: 1,
                skip_test: true,
            })
            .expect("restore apply must not depend on the model's inference output");

        assert_eq!(applied.provider.as_deref(), Some("custom-ai"));
        assert_eq!(applied.model.as_deref(), Some("manual-model"));
        assert_eq!(
            models.lock().unwrap().as_slice(),
            &[None],
            "skip_test must not run a provider inference for Apply"
        );
    }

    #[test]
    fn test_and_apply_with_skip_test_still_requires_matching_verification() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![custom_provider_definition()],
            ProviderSettingsPayload::default(),
            vec![fake_provider("custom-ai").stdout("this output is not json")],
        );

        let error = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("custom-ai", "manual-model"),
                generation: 1,
                skip_test: true,
            })
            .expect_err("skip_test must not bypass the verification requirement");

        assert_eq!(error.code, ProviderOperationErrorCode::VerificationRequired);
    }

    #[cfg(unix)]
    #[test]
    fn test_and_apply_passes_manual_model_in_real_process_argv() {
        let tempdir = tempfile::tempdir().unwrap();
        let capture_path = tempdir.path().join("argv-model");
        let mut definition = custom_provider_definition();
        definition.reasoning_effort_args =
            vec!["--config".into(), "model_reasoning_effort={effort}".into()];
        definition.command = "sh".into();
        definition.default_args = vec![
            "-c".into(),
            format!(
                "cat > '{0}.prompt' && printf '%s|%s|%s' \"$1\" \"$2\" \"$3\" > '{0}' && printf '%s' '{{\"confidence\":0.0}}'",
                capture_path.display()
            ),
            "provider".into(),
        ];
        // Exceed the pipe buffer so this fixture must read its prompt instead of
        // succeeding only when the writer happens to beat an early child exit.
        let input_probe = ProcessRunner.run(
            "fixture",
            &definition.command,
            &definition.default_args,
            &"x".repeat(2 * 1024 * 1024),
            5,
            None,
        );
        assert!(
            input_probe.success,
            "provider fixture must drain stdin before exit: {}",
            input_probe.stderr
        );

        let mut manager = ProviderManager::for_tests_with_registry(
            vec![definition],
            ProviderSettingsPayload::default(),
            vec![],
        );
        manager.runner = Arc::new(ProcessRunner);

        manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 1,
            })
            .expect("the real provider process should verify");
        let mut selection = staged_selection("custom-ai", "manual-model");
        selection.reasoning_effort = Some("high".into());
        manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection,
                generation: 1,
                skip_test: false,
            })
            .expect("the real provider process should apply");

        assert_eq!(
            std::fs::read_to_string(capture_path.with_extension("prompt")).unwrap(),
            peon::build_prompt(&[])
        );
        assert_eq!(
            std::fs::read_to_string(capture_path).unwrap(),
            "--config|model_reasoning_effort=high|--model=manual-model"
        );
    }

    #[test]
    fn apply_requires_matching_successful_verification() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![custom_provider_definition()],
            ProviderSettingsPayload::default(),
            vec![fake_provider("custom-ai")
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)],
        );

        let error = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("custom-ai", "manual-model"),
                generation: 1,
                skip_test: false,
            })
            .expect_err("Apply without successful verification must be rejected");

        assert_eq!(error.code, ProviderOperationErrorCode::VerificationRequired);
        assert_eq!(manager.get_applied().connection_revision, 0);
    }

    #[test]
    fn apply_rejects_a_different_provider_with_the_same_generation() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![
                custom_provider_definition(),
                second_custom_provider_definition(),
            ],
            ProviderSettingsPayload::default(),
            vec![
                fake_provider("custom-ai")
                    .stdout(r#"{"observedStatus":"working","confidence":0.9}"#),
                fake_provider("other-ai")
                    .stdout(r#"{"observedStatus":"working","confidence":0.9}"#),
            ],
        );

        manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 1,
            })
            .unwrap();

        let error = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("other-ai", "other-model"),
                generation: 1,
                skip_test: false,
            })
            .expect_err("verification for another provider must not authorize Apply");

        assert_eq!(error.code, ProviderOperationErrorCode::VerificationRequired);
        assert_eq!(manager.get_applied().connection_revision, 0);
    }

    #[test]
    fn incomplete_model_capability_is_rejected_only_for_explicit_apply() {
        let mut definition = custom_provider_definition();
        definition.model_arg_template = None;
        let manager = ProviderManager::for_tests_with_registry(
            vec![definition],
            ProviderSettingsPayload::default(),
            vec![fake_provider("custom-ai")
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)],
        );

        let response = manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 1,
            })
            .expect("default-model verification should not require explicit model delivery");

        assert!(response.ok);
        assert!(response.capabilities.provider_default);
        assert!(!response.capabilities.test_inference);

        let error = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("custom-ai", "manual-model"),
                generation: 1,
                skip_test: false,
            })
            .expect_err("explicit Apply must reject missing model delivery");

        assert_eq!(
            error.code,
            ProviderOperationErrorCode::UnsupportedCapability
        );
    }

    #[test]
    fn capabilities_report_apply_support_only_when_model_delivery_is_executable() {
        let mut definition = custom_provider_definition();
        definition.supports_model = false;
        let manager = ProviderManager::for_tests_with_registry(
            vec![definition],
            ProviderSettingsPayload::default(),
            vec![],
        );

        let capabilities = manager.capabilities("custom-ai").unwrap();

        assert!(!capabilities.test_inference);
    }

    #[test]
    fn stale_verification_success_cannot_authorize_a_newer_generation() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![
                custom_provider_definition(),
                second_custom_provider_definition(),
            ],
            ProviderSettingsPayload::default(),
            vec![
                fake_provider("custom-ai")
                    .sleep_ms(100)
                    .stdout(r#"{"observedStatus":"working","confidence":0.9}"#),
                fake_provider("other-ai")
                    .stdout(r#"{"observedStatus":"working","confidence":0.9}"#),
            ],
        );
        let older = manager.clone();
        let first = std::thread::spawn(move || {
            older.verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 1,
            })
        });
        std::thread::sleep(Duration::from_millis(10));
        manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "other-ai".into(),
                ollama_base_url: None,
                generation: 2,
            })
            .unwrap();

        let error = first
            .join()
            .unwrap()
            .expect_err("the older verification success must be stale");
        assert_eq!(error.code, ProviderOperationErrorCode::StaleGeneration);

        let applied = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("other-ai", "other-model"),
                generation: 2,
                skip_test: false,
            })
            .unwrap();
        assert_eq!(applied.provider.as_deref(), Some("other-ai"));
    }

    #[test]
    fn stale_verification_failure_cannot_clear_a_newer_success() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![
                custom_provider_definition(),
                second_custom_provider_definition(),
            ],
            ProviderSettingsPayload::default(),
            vec![
                fake_provider("custom-ai").sleep_ms(100).exit_code(1),
                fake_provider("other-ai")
                    .stdout(r#"{"observedStatus":"working","confidence":0.9}"#),
            ],
        );
        let older = manager.clone();
        let first = std::thread::spawn(move || {
            older.verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 1,
            })
        });
        std::thread::sleep(Duration::from_millis(10));
        manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "other-ai".into(),
                ollama_base_url: None,
                generation: 2,
            })
            .unwrap();

        let error = first
            .join()
            .unwrap()
            .expect_err("the older verification must fail");
        assert_eq!(error.code, ProviderOperationErrorCode::StaleGeneration);
        let applied = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("other-ai", "other-model"),
                generation: 2,
                skip_test: false,
            })
            .unwrap();
        assert_eq!(applied.provider.as_deref(), Some("other-ai"));
    }

    #[test]
    fn invalid_peon_inference_does_not_replace_active_selection() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![custom_provider_definition()],
            ProviderSettingsPayload::default(),
            vec![fake_provider("custom-ai").stdout("not JSON")],
        );

        manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 1,
            })
            .unwrap();

        let error = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("custom-ai", "bad-model"),
                generation: 1,
                skip_test: false,
            })
            .expect_err("invalid Peon output must fail Apply");

        assert_eq!(error.code, ProviderOperationErrorCode::ModelFailure);
        assert!(manager.get_applied().provider.is_none());
    }

    #[test]
    fn stale_generation_wins_over_invalid_inference_failure() {
        let mut manager = ProviderManager::for_tests_with_registry(
            vec![custom_provider_definition()],
            ProviderSettingsPayload::default(),
            vec![fake_provider("custom-ai").stdout("not JSON")],
        );

        manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 1,
            })
            .unwrap();
        let newer = manager.clone();
        manager.apply_parse_hook = Some(Arc::new(move || {
            newer.accept_generation(2).unwrap();
        }));

        let error = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("custom-ai", "manual-model"),
                generation: 1,
                skip_test: false,
            })
            .expect_err("a superseded invalid response must be reported as stale");

        assert_eq!(error.code, ProviderOperationErrorCode::StaleGeneration);
        assert_eq!(manager.get_applied().connection_revision, 0);
    }

    #[test]
    fn stale_apply_is_invalidated_while_an_older_apply_is_running() {
        let manager = ProviderManager::for_tests_with_registry(
            vec![custom_provider_definition()],
            ProviderSettingsPayload::default(),
            vec![fake_provider("custom-ai")
                .sleep_ms(100)
                .stdout(r#"{"observedStatus":"working","confidence":0.9}"#)],
        );
        manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 1,
            })
            .unwrap();
        let older = manager.clone();
        let first = std::thread::spawn(move || {
            older.test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("custom-ai", "old-model"),
                generation: 1,
                skip_test: false,
            })
        });
        std::thread::sleep(Duration::from_millis(10));
        manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "custom-ai".into(),
                ollama_base_url: None,
                generation: 2,
            })
            .unwrap();
        let newer = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: staged_selection("custom-ai", "new-model"),
                generation: 2,
                skip_test: false,
            })
            .expect("newer Apply should supersede the older one");

        let older_error = first
            .join()
            .unwrap()
            .expect_err("older Apply must be stale");
        assert_eq!(
            older_error.code,
            ProviderOperationErrorCode::StaleGeneration
        );
        assert_eq!(newer.model.as_deref(), Some("new-model"));
        assert_eq!(manager.get_applied().model.as_deref(), Some("new-model"));
    }

    #[test]
    fn ollama_apply_uses_the_staged_draft_url() {
        use std::io::Write as _;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for verify in [true, false] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let body = if verify {
                    let (headers, _) = read_ollama_test_request_headers(&mut stream).unwrap();
                    assert!(headers.starts_with(b"GET /api/tags "));
                    r#"{"models":[{"name":"draft-model"}]}"#
                } else {
                    // Consume the full generate request before closing the socket.
                    let request = read_ollama_test_request_body(&mut stream).unwrap();
                    let payload: serde_json::Value = serde_json::from_str(&request).unwrap();
                    assert_eq!(payload["model"], "draft-model");
                    r#"{"response":"{\"observedStatus\":\"working\",\"confidence\":0.9}","done":true}"#
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
            }
        });

        let manager = ProviderManager::new();
        manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "ollama".into(),
                ollama_base_url: Some(format!("http://{address}/")),
                generation: 1,
            })
            .expect("staged Ollama URL should verify before Apply");
        let applied = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: PeonSelection {
                    provider: "ollama".into(),
                    model: "draft-model".into(),
                    reasoning_effort: None,
                    ollama_base_url: Some(format!("http://{address}/")),
                },
                generation: 1,
                skip_test: false,
            })
            .expect("draft Ollama URL should be used for Apply");
        server.join().unwrap();

        assert_eq!(
            applied.ollama_base_url.as_deref(),
            Some(format!("http://{address}").as_str())
        );
    }

    #[test]
    fn ollama_apply_rejects_a_connection_that_was_not_verified() {
        use std::io::{Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let verified_address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let body = r#"{"models":[{"name":"verified-model"}]}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });

        let manager = ProviderManager::new();
        manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "ollama".into(),
                ollama_base_url: Some(format!("http://{verified_address}")),
                generation: 1,
            })
            .unwrap();
        server.join().unwrap();

        let error = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: PeonSelection {
                    provider: "ollama".into(),
                    model: "manual-model".into(),
                    reasoning_effort: None,
                    ollama_base_url: Some("http://127.0.0.1:49999".into()),
                },
                generation: 1,
                skip_test: false,
            })
            .expect_err("an unverified Ollama connection must not be applyable");

        assert_eq!(error.code, ProviderOperationErrorCode::VerificationRequired);
        assert_eq!(manager.get_applied().connection_revision, 0);
    }

    #[test]
    fn ollama_verification_discovers_models_from_the_staged_url() {
        use std::io::{Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let body = r#"{"models":[{"name":"llama3.2:3b"},{"name":"nomic-embed-text"}]}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });

        let manager = ProviderManager::new();
        let response = manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "ollama".into(),
                ollama_base_url: Some(format!("http://{address}/")),
                generation: 1,
            })
            .expect("Ollama verification should discover models");
        server.join().unwrap();

        assert_eq!(response.models, vec!["llama3.2:3b"]);
        assert_eq!(
            response.ollama_base_url.as_deref(),
            Some(format!("http://{address}").as_str())
        );
    }

    #[test]
    fn ollama_verification_maps_unauthorized_response_to_structured_error() {
        use std::io::{Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let body = "unauthorized";
            write!(
                stream,
                "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });

        let manager = ProviderManager::new();
        let error = manager
            .verify_provider(PeonProviderVerifyRequest {
                provider: "ollama".into(),
                ollama_base_url: Some(format!("http://{address}")),
                generation: 1,
            })
            .expect_err("an unauthorized Ollama endpoint must not verify");
        server.join().unwrap();

        assert_eq!(error.code, ProviderOperationErrorCode::Unauthorized);
    }

    #[test]
    fn provider_operation_errors_are_structured_for_unauthorized_and_timeout() {
        assert_eq!(
            classify_invocation_error("provider returned HTTP 401 Unauthorized"),
            ProviderOperationErrorCode::Unauthorized
        );
        assert_eq!(
            classify_invocation_error("provider timed out after 1s"),
            ProviderOperationErrorCode::Timeout
        );
    }

    #[test]
    fn apply_rejects_malformed_selection_without_changing_active_state() {
        let manager = ProviderManager::new();
        let error = manager
            .test_and_apply(PeonTestAndApplyRequest {
                selection: PeonSelection {
                    provider: "ollama".into(),
                    model: "".into(),
                    reasoning_effort: None,
                    ollama_base_url: None,
                },
                generation: 1,
                skip_test: false,
            })
            .expect_err("an empty model must be rejected");

        assert_eq!(error.code, ProviderOperationErrorCode::Malformed);
        assert_eq!(manager.get_applied().connection_revision, 0);
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_bounds_provider_output() {
        let result = ProcessRunner.run(
            "test",
            "sh",
            &["-c".into(), "printf '%*s' 70000 x".into()],
            "",
            1,
            None,
        );

        assert!(!result.success);
        assert!(result.stderr.contains("output exceeded"));
    }

    #[cfg(unix)]
    #[test]
    fn codex_app_server_capability_does_not_depend_on_codex_binary_name() {
        use crate::test_support::make_test_executable;

        let dir = tempfile::tempdir().unwrap();
        let nightly = dir.path().join("codex-nightly");
        std::fs::write(
            &nightly,
            r#"#!/bin/sh
[ "$1" = "app-server" ] && [ "$2" = "--stdio" ] || exit 22
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*) printf '%s\n' '{"id":1,"result":{}}' ;;
    *'"method":"model/list"'*) printf '%s\n' '{"id":2,"result":{"data":[{"id":"gpt-nightly","displayName":"GPT Nightly"}]}}'; break ;;
  esac
done
"#,
        )
        .unwrap();
        make_test_executable(&nightly);

        let plain_codex = dir.path().join("codex");
        std::fs::write(&plain_codex, "#!/bin/sh\nprintf 'plain-line-model\\n'\n").unwrap();
        make_test_executable(&plain_codex);

        let manager = ProviderManager::for_tests_with_registry(
            vec![
                ProviderDefinition {
                    id: "codex-custom".into(),
                    label: "Codex Nightly".into(),
                    command: nightly.display().to_string(),
                    default_args: vec!["exec".into()],
                    model_arg_template: Some("--model={model}".into()),
                    supports_model: true,
                    timeout_secs: 10,
                    prompt_transport: PromptTransport::Stdin,
                    reasoning_effort_args: vec![],
                    model_discovery: Some(ModelCapability::CodexAppServer),
                },
                ProviderDefinition {
                    id: "command-named-codex".into(),
                    label: "Command Named Codex".into(),
                    command: "other".into(),
                    default_args: vec![],
                    model_arg_template: Some("--model={model}".into()),
                    supports_model: true,
                    timeout_secs: 10,
                    prompt_transport: PromptTransport::Stdin,
                    reasoning_effort_args: vec![],
                    model_discovery: Some(ModelCapability::Command {
                        command: plain_codex.display().to_string(),
                        args: vec!["app-server".into(), "--stdio".into()],
                    }),
                },
            ],
            ProviderSettingsPayload::default(),
            vec![],
        );

        let nightly_options = manager
            .discover_provider_model_options("codex-custom", None)
            .unwrap();
        assert_eq!(nightly_options.len(), 1);
        assert_eq!(nightly_options[0].id, "gpt-nightly");
        assert_eq!(nightly_options[0].display_name, "GPT Nightly");

        let plain_def = manager.definition("command-named-codex").unwrap();
        assert!(!plain_def.is_codex_app_server());
        assert_eq!(
            manager.discover_models("command-named-codex").unwrap(),
            vec!["plain-line-model"]
        );

        let mut empty_codex = manager.definition("codex-custom").unwrap();
        empty_codex.command = "   ".into();
        assert!(empty_codex.is_codex_app_server());
        assert_eq!(empty_codex.codex_app_server_command(), None);
        assert!(!empty_codex.supports_model_discovery());
    }

    #[test]
    fn native_profile_and_inference_support_agree_across_registry() {
        let manager = ProviderManager::new();
        for definition in manager.definitions() {
            let profile = native_inference::NativeProfile::from_provider_definition(&definition);
            assert_eq!(
                supports_inference_definition(&definition),
                profile.is_some(),
                "provider {}",
                definition.id
            );
            assert_eq!(
                inference::supports(&definition),
                matches!(
                    profile,
                    Some(
                        native_inference::NativeProfile::Codex
                            | native_inference::NativeProfile::Claude
                    )
                ),
                "provider {}",
                definition.id
            );
        }
    }
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[test]
fn verified_runner_marker_child() {
    if let Some(path) = std::env::var_os("ORKWORKS_VERIFIED_RUNNER_MARKER") {
        std::fs::write(path, b"fixture ran").unwrap();
    }
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[test]
fn verified_runner_rejects_suspended_child_before_execution() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", "providers::verified_runner_marker_child"]);
    command.env("ORKWORKS_VERIFIED_RUNNER_MARKER", &marker);
    let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());
    let verified = std::cell::Cell::new(false);
    let reject = |_: &std::process::Child| {
        verified.set(true);
        Err(std::io::Error::other("synthetic child identity mismatch"))
    };
    let result = ProcessRunner.run_verified_prepared(&mut command, "", 5, &mut gate, None, &reject);
    assert!(verified.get());
    assert!(!result.success);
    assert!(!marker.exists());
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[test]
fn registered_runner_rechecks_selection_after_exact_child_spawn() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let current = Arc::new(AtomicBool::new(true));
    let binding = native_inference::RegisteredCodexBinding::fixture(
        &std::env::current_exe().unwrap(),
        current.clone(),
    )
    .unwrap();
    let run = |marker: &std::path::Path, change_after_spawn: bool| {
        let mut command = Command::new(binding.program());
        command.args(["--exact", "providers::verified_runner_marker_child"]);
        command.env("ORKWORKS_VERIFIED_RUNNER_MARKER", marker);
        let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| {
            assert!(binding.is_current());
            Some(start())
        };
        let entered = std::cell::Cell::new(false);
        let verify = |child: &std::process::Child| {
            entered.set(true);
            if change_after_spawn {
                current.store(false, Ordering::SeqCst);
            }
            binding.verify_child(child)
        };
        let result =
            ProcessRunner.run_verified_prepared(&mut command, "", 5, &mut gate, None, &verify);
        assert!(entered.get());
        result.success
    };
    let positive = dir.path().join("positive");
    assert!(run(&positive, false), "exact current child must resume");
    assert!(positive.exists());
    let rejected = dir.path().join("rejected");
    assert!(!run(&rejected, true), "stale selection must prevent resume");
    assert!(!rejected.exists(), "stale child ran configured code");
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[test]
#[ignore = "actual installed Codex version-only qualification; no inference request"]
fn registered_codex_bound_version_only() {
    let binding = native_inference::RegisteredCodexBinding::capture_current()
        .unwrap()
        .expect("expected eligible registered stable candidate");
    let definition = native_inference::NativeProfile::Codex.definition();
    let mut invocation = inference::prepare_with_response_shape(
        &definition,
        "gpt-6.2-sol",
        None,
        String::new(),
        Some(native_inference::NativeResponseShape::DiscoveryV1),
        true,
    )
    .unwrap();
    invocation.bind_registered_program(binding.program());
    let mut probe = invocation.version_command();
    assert_eq!(probe.get_program(), binding.program().as_os_str());
    assert_eq!(
        probe.get_args().collect::<Vec<_>>(),
        vec![std::ffi::OsStr::new("--version")]
    );
    let mut gate =
        |start: &mut dyn FnMut() -> std::io::Result<()>| binding.is_current().then(|| start());
    let result =
        ProcessRunner.run_verified_prepared(&mut probe, "", 5, &mut gate, None, &|child| {
            binding.verify_child(child)
        });
    invocation.validate_version_result(result).unwrap();
    assert!(binding.is_current());
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[test]
fn registered_codex_model_discovery_rejects_changed_selection_before_launch() {
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("codex.exe");
    std::fs::write(&executable, b"inert fixture").unwrap();
    let binding =
        native_inference::RegisteredCodexBinding::fixture_with_selection(&executable, || false)
            .unwrap();
    let manager = ProviderManager::for_tests(ProviderSettingsPayload::default(), vec![]);
    let error = manager
        .discover_registered_codex_models(&binding)
        .unwrap_err();
    assert_eq!(error.code, ProviderOperationErrorCode::StaleGeneration);
}

#[cfg(test)]
#[test]
fn model_list_uses_bounded_synthetic_handshake() {
    // More notifications than the queue can hold must not prevent either
    // waiting consumer from reaching its response.
    let notification = b"{\"method\":\"fixture/notification\"}\n";
    let mut response = notification.repeat(16);
    response.extend_from_slice(b"{\"id\":1,\"result\":{}}\n");
    response.extend_from_slice(&notification.repeat(16));
    response.extend_from_slice(b"{\"id\":2,\"result\":{\"data\":[{\"id\":\"fixture-model\",\"displayName\":\"Fixture\"}]}}\n");
    let mut sent = Vec::new();
    let models = ProviderManager::query_codex_model_list(
        &mut sent,
        std::io::Cursor::new(response),
        "codex",
        1,
    )
    .unwrap();
    assert_eq!(models[0].id, "fixture-model");
    let methods: Vec<String> = String::from_utf8(sent)
        .unwrap()
        .lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).unwrap()["method"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(methods, ["initialize", "initialized", "model/list"]);
    let mut sent = Vec::new();
    let oversized = vec![b'x'; 1024 * 1024 + 1];
    let error = ProviderManager::query_codex_model_list(
        &mut sent,
        std::io::Cursor::new(oversized),
        "codex",
        1,
    )
    .unwrap_err();
    assert!(error.contains("output exceeded"), "{error}");
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[test]
fn registered_version_probe_selection_change_is_stale_for_both_consumers() {
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("codex.exe");
    std::fs::write(&executable, b"inert fixture").unwrap();
    let make_binding = || {
        let calls = std::sync::atomic::AtomicUsize::new(0);
        native_inference::RegisteredCodexBinding::fixture_with_selection(&executable, move || {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0
        })
        .unwrap()
    };
    let manager = ProviderManager::for_tests(
        ProviderSettingsPayload::default(),
        vec![FakeProvider::new("codex").version("codex-cli 0.172.0")],
    );
    let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());
    let error = manager
        .invoke_registered_codex_taskmaster_prompt(
            &make_binding(),
            "fixture",
            None,
            "synthetic never sent".into(),
            None,
            &mut gate,
            None,
        )
        .unwrap_err();
    assert_eq!(error.code, ProviderOperationErrorCode::StaleGeneration);
    let error = manager
        .discover_registered_codex_models(&make_binding())
        .unwrap_err();
    assert_eq!(error.code, ProviderOperationErrorCode::StaleGeneration);
}

#[cfg(test)]
#[test]
fn parse_antigravity_models_output_extracts_ids_and_display_names() {
    let stdout = "\
MODEL                         DISPLAY NAME\n\
\r\x1b[2K⠋ Fetching available models...\r\x1b[0mgemini-4-neon-high            Gemini Neon (High)\r\n\
gemini-helium-high            Gemini Helium\t(High)\n\
\n\
Please run agy login\n\
gemini-pro-orchestrator-neon  Orchestrator (Neon)\n\
gemini-pro-orchestrator       Orchestrator (Carbon)\n\
gemini-pro-orchestrator-neon  Duplicate Ignored\n\
gemini-4-hydrogen-medium\r";

    let parsed = parse_antigravity_models_output(stdout).unwrap();
    let pairs: Vec<(&str, &str)> = parsed
        .iter()
        .map(|option| (option.id.as_str(), option.display_name.as_str()))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("gemini-4-neon-high", "Gemini Neon (High)"),
            ("gemini-helium-high", "Gemini Helium\t(High)"),
            ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
            ("gemini-pro-orchestrator", "Orchestrator (Carbon)"),
            ("gemini-4-hydrogen-medium", "gemini-4-hydrogen-medium"),
        ]
    );
}

#[cfg(test)]
#[test]
fn parse_antigravity_models_output_errors_on_empty_or_unparseable_output() {
    assert!(parse_antigravity_models_output("").is_err());
    assert!(parse_antigravity_models_output("   \n\t\n").is_err());
    assert!(
        parse_antigravity_models_output("Please run agy login\nError: unauthorized\n").is_err()
    );
}

#[cfg(test)]
#[test]
fn antigravity_fallback_model_options_labels_orchestrator_variants() {
    let options = antigravity_fallback_model_options(vec![
        "gemini-4-neon-high".into(),
        "gemini-pro-orchestrator-neon".into(),
        "gemini-pro-orchestrator".into(),
        "gemini-pro-orchestrator-argon".into(),
    ]);
    let pairs: Vec<(&str, &str)> = options
        .iter()
        .map(|option| (option.id.as_str(), option.display_name.as_str()))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("gemini-4-neon-high", "gemini-4-neon-high"),
            ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
            ("gemini-pro-orchestrator", "Orchestrator (Carbon)"),
            ("gemini-pro-orchestrator-argon", "Orchestrator (Argon)"),
        ]
    );
}

#[cfg(all(test, unix))]
#[test]
fn discover_antigravity_session_models_runs_models_subcommand_and_ignores_stderr() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("fake-agy");
    std::fs::write(
        &script,
        "#!/bin/sh\n\
if [ \"$1\" != \"models\" ]; then\n\
  echo \"unexpected arg: $1\" >&2\n\
  exit 2\n\
fi\n\
printf '\\rFetching available models...\\n' >&2\n\
printf 'gemini-helium-high            Gemini Helium (High)\\n'\n\
printf 'gemini-pro-orchestrator-neon  Orchestrator (Neon)\\n'\n\
printf 'gemini-pro-orchestrator       Orchestrator (Carbon)\\n'\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();

    let options = discover_antigravity_session_models(script.to_str().unwrap()).unwrap();
    let pairs: Vec<(&str, &str)> = options
        .iter()
        .map(|option| (option.id.as_str(), option.display_name.as_str()))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("gemini-helium-high", "Gemini Helium (High)"),
            ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
            ("gemini-pro-orchestrator", "Orchestrator (Carbon)"),
        ]
    );
}

#[cfg(all(test, unix))]
#[test]
fn discover_antigravity_session_models_fails_on_timeout_and_nonzero_exit() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let failing = dir.path().join("fail-agy");
    std::fs::write(&failing, "#!/bin/sh\necho 'not logged in' >&2\nexit 1\n").unwrap();
    let mut perms = std::fs::metadata(&failing).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&failing, perms).unwrap();
    assert!(discover_antigravity_session_models(failing.to_str().unwrap()).is_err());

    let slow = dir.path().join("slow-agy");
    let pid_file = dir.path().join("grandchild.pid");
    std::fs::write(
        &slow,
        format!(
            "#!/bin/sh\nsleep 30 &\necho $! > '{}'\nwait\n",
            pid_file.display()
        ),
    )
    .unwrap();
    let mut slow_perms = std::fs::metadata(&slow).unwrap().permissions();
    slow_perms.set_mode(0o755);
    std::fs::set_permissions(&slow, slow_perms).unwrap();
    let err = discover_antigravity_session_models_with_timeout(
        slow.to_str().unwrap(),
        std::time::Duration::from_millis(500),
    )
    .unwrap_err();
    assert!(err.contains("timed out"), "{err}");
    let pid: i32 = std::fs::read_to_string(&pid_file)
        .expect("timed-out wrapper should write grandchild pid")
        .trim()
        .parse()
        .unwrap();
    let mut gone = false;
    for _ in 0..200 {
        if unsafe { libc::kill(pid, 0) } != 0 {
            gone = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        gone,
        "timed-out discovery should terminate wrapper grandchild pid {pid}"
    );
}

#[cfg(all(test, unix))]
#[test]
fn discover_antigravity_session_models_terminates_background_helper_on_success_and_error() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();

    // Case 1: wrapper prints models, leaves a background helper holding stderr open, and exits 0.
    let ok_script = dir.path().join("ok-with-helper-agy");
    let ok_pid_file = dir.path().join("ok-helper.pid");
    std::fs::write(
        &ok_script,
        format!(
            "#!/bin/sh\n\
sleep 30 >/dev/null &\n\
echo $! > '{}'\n\
printf 'gemini-pro-orchestrator-neon  Orchestrator (Neon)\\n'\n\
exit 0\n",
            ok_pid_file.display()
        ),
    )
    .unwrap();
    let mut perms = std::fs::metadata(&ok_script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&ok_script, perms).unwrap();

    let options = discover_antigravity_session_models(ok_script.to_str().unwrap()).unwrap();
    assert_eq!(options.len(), 1);
    assert_eq!(options[0].id, "gemini-pro-orchestrator-neon");
    assert_eq!(options[0].display_name, "Orchestrator (Neon)");
    let ok_pid: i32 = std::fs::read_to_string(&ok_pid_file)
        .expect("ok helper pid written")
        .trim()
        .parse()
        .unwrap();
    let mut ok_gone = false;
    for _ in 0..100 {
        if unsafe { libc::kill(ok_pid, 0) } != 0 {
            ok_gone = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        ok_gone,
        "successful discovery should terminate background helper pid {ok_pid}"
    );

    // Case 2: wrapper writes stderr, leaves a background helper holding stderr open, and exits 1.
    let err_script = dir.path().join("err-with-helper-agy");
    let err_pid_file = dir.path().join("err-helper.pid");
    std::fs::write(
        &err_script,
        format!(
            "#!/bin/sh\n\
sleep 30 >/dev/null &\n\
echo $! > '{}'\n\
echo 'not logged in' >&2\n\
exit 1\n",
            err_pid_file.display()
        ),
    )
    .unwrap();
    let mut err_perms = std::fs::metadata(&err_script).unwrap().permissions();
    err_perms.set_mode(0o755);
    std::fs::set_permissions(&err_script, err_perms).unwrap();

    let err = discover_antigravity_session_models(err_script.to_str().unwrap()).unwrap_err();
    assert!(err.contains("not logged in"), "{err}");
    let err_pid: i32 = std::fs::read_to_string(&err_pid_file)
        .expect("err helper pid written")
        .trim()
        .parse()
        .unwrap();
    let mut err_gone = false;
    for _ in 0..100 {
        if unsafe { libc::kill(err_pid, 0) } != 0 {
            err_gone = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        err_gone,
        "nonzero discovery exit should terminate background helper pid {err_pid}"
    );
}

#[cfg(all(test, unix))]
#[test]
fn discover_antigravity_session_models_succeeds_when_background_helper_inherits_stdout() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("stdout-helper-agy");
    let pid_file = dir.path().join("stdout-helper.pid");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
sleep 30 &\n\
echo $! > '{}'\n\
printf 'gemini-pro-orchestrator-neon  Orchestrator (Neon)\\n'\n\
printf 'gemini-helium-high            Gemini Helium (High)\\n'\n\
exit 0\n",
            pid_file.display()
        ),
    )
    .unwrap();
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();

    let options = discover_antigravity_session_models_with_timeout(
        script.to_str().unwrap(),
        Duration::from_millis(500),
    )
    .unwrap();
    let pairs: Vec<(&str, &str)> = options
        .iter()
        .map(|option| (option.id.as_str(), option.display_name.as_str()))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
            ("gemini-helium-high", "Gemini Helium (High)"),
        ]
    );
    let pid: i32 = std::fs::read_to_string(&pid_file)
        .expect("stdout helper pid written")
        .trim()
        .parse()
        .unwrap();
    let mut gone = false;
    for _ in 0..100 {
        if unsafe { libc::kill(pid, 0) } != 0 {
            gone = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        gone,
        "discovery should terminate background helper inheriting stdout pid {pid}"
    );
}
