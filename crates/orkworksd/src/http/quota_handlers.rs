use crate::harness::definition::{DefinitionOrigin, LaunchCapability};
use crate::harness::store::{HarnessDocumentRevision, HarnessSnapshot};
use crate::held_dir::{self, HeldDir};
use crate::metadata::WorkspaceMemory;
use crate::runtime::quota::{parse_claude_rate_limits, AccountKey, QuotaObservation, QuotaWindow};
use crate::session_application::saved_record::{record_in, ReadFailure, SavedRecord};
use crate::workspace_runtime::{WorkspaceIdentity, WorkspaceLease};
use crate::AppState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

pub(crate) const MAX_RATE_LIMITS_BODY_BYTES: usize = 4 * 1024;
pub(crate) const CLAUDE_QUOTA_FILENAME: &str = "claude-quota.json";
const CLAUDE_QUOTA_TMP_PREFIX: &str = ".claude-quota-";
const CLAUDE_QUOTA_SCHEMA_VERSION: u32 = 1;
const CLAUDE_FIVE_HOUR_MINUTES: u64 = 5 * 60;
const CLAUDE_SEVEN_DAY_MINUTES: u64 = 7 * 24 * 60;
const MAX_CLOCK_SKEW_SECS: i64 = 5 * 60;
const MAX_ORPHAN_SCAN_ENTRIES: usize = 256;

#[derive(Clone)]
struct ClaudeQuotaSnapshot {
    workspace: Arc<WorkspaceIdentity>,
    command_digest: String,
    observed_at: String,
    windows: Vec<QuotaWindow>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PersistedClaudeQuota {
    schema_version: u32,
    command_digest: String,
    observed_at: String,
    windows: Vec<PersistedClaudeQuotaWindow>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PersistedClaudeQuotaWindow {
    bucket: String,
    remaining_percent: f64,
    minutes: u64,
    resets_at: Option<i64>,
}

enum PersistedRead {
    Live {
        observed_at: String,
        windows: Vec<QuotaWindow>,
    },
    Expired,
    MissingOrInvalid,
}

static REFRESH: tokio::sync::Mutex<Option<UsageCache>> = tokio::sync::Mutex::const_new(None);
static CLAUDE_QUOTA: LazyLock<Arc<Mutex<Option<ClaudeQuotaSnapshot>>>> =
    LazyLock::new(|| Arc::new(Mutex::new(None)));

fn tool_enabled_with_command(
    store: &HarnessSnapshot,
    memory: &WorkspaceMemory,
    id: &str,
    expected_command: &str,
) -> bool {
    if !memory.active_harness_ids.iter().any(|active| active == id) {
        return false;
    }
    let Some(tool) = store.registry.get(id) else {
        return false;
    };
    matches!(
        &tool.definition.launch,
        LaunchCapability::CommandTemplate { command, .. } if command == expected_command
    )
}

fn is_supported_claude_command(command: &str) -> bool {
    if command == "claude" {
        return true;
    }
    let path = FsPath::new(command);
    path.is_absolute() && path.file_name().is_some()
}

fn claude_configured_command(store: &HarnessSnapshot) -> Option<&str> {
    let tool = store.registry.get("claude-code")?;
    if !matches!(
        tool.origin,
        DefinitionOrigin::Builtin | DefinitionOrigin::Override
    ) {
        return None;
    }
    match &tool.definition.launch {
        LaunchCapability::CommandTemplate { command, .. }
            if is_supported_claude_command(command) =>
        {
            Some(command.as_str())
        }
        _ => None,
    }
}

fn claude_enabled_command<'a>(
    store: &'a HarnessSnapshot,
    memory: &WorkspaceMemory,
) -> Option<&'a str> {
    if !memory
        .active_harness_ids
        .iter()
        .any(|active| active == "claude-code")
    {
        return None;
    }
    claude_configured_command(store)
}

fn command_digest(command: &str) -> String {
    hex::encode(Sha256::digest(command.as_bytes()))
}

pub(crate) fn claude_launch_command_digest(
    harness: &crate::harness::registry::ResolvedHarness,
    program: &str,
) -> Option<String> {
    if harness.definition.id != "claude-code"
        || !matches!(
            harness.origin,
            DefinitionOrigin::Builtin | DefinitionOrigin::Override
        )
        || !is_supported_claude_command(program)
    {
        return None;
    }
    Some(command_digest(program))
}

fn parse_observed_timestamp(observed_at: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(observed_at)
        .ok()
        .map(|dt| dt.timestamp())
}

fn filter_live_claude_windows(
    windows: &[QuotaWindow],
    observed_at_secs: i64,
    now_secs: i64,
) -> Vec<QuotaWindow> {
    windows
        .iter()
        .filter(|window| {
            if let Some(resets_at) = window.resets_at {
                return resets_at > now_secs;
            }
            let Some(minutes) = window.minutes else {
                return false;
            };
            if observed_at_secs > now_secs.saturating_add(MAX_CLOCK_SKEW_SECS) {
                return false;
            }
            let max_age_secs = i64::try_from(minutes.saturating_mul(60)).unwrap_or(i64::MAX);
            now_secs.saturating_sub(observed_at_secs) < max_age_secs
        })
        .cloned()
        .collect()
}

struct StagedQuotaFile<'a> {
    dir: &'a HeldDir,
    name: String,
    file: std::fs::File,
    renamed: bool,
}

impl<'a> StagedQuotaFile<'a> {
    fn create(dir: &'a HeldDir) -> io::Result<Self> {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random)
            .map_err(|_| io::Error::other("quota temporary name unavailable"))?;
        let name = format!("{CLAUDE_QUOTA_TMP_PREFIX}{}.tmp", hex::encode(random));
        let file = dir.create(&name)?;
        Ok(Self {
            dir,
            name,
            file,
            renamed: false,
        })
    }
}

impl Drop for StagedQuotaFile<'_> {
    fn drop(&mut self) {
        if !self.renamed {
            let _ = self.dir.discard(&self.file, &self.name);
        }
    }
}

pub(crate) fn is_claude_quota_staging_filename(name: &str) -> bool {
    name.strip_prefix(CLAUDE_QUOTA_TMP_PREFIX)
        .and_then(|rest| rest.strip_suffix(".tmp"))
        .is_some_and(|mid| !mid.is_empty())
}

/// Remove any orphaned `.claude-quota-*.tmp` files left behind by a prior abrupt
/// sidecar exit. Callers must hold the `CLAUDE_QUOTA` mutex (and any active
/// workspace lease) so no other in-flight report is staging concurrently.
fn cleanup_orphaned_staging_files(dir: &HeldDir) {
    let Ok(names) = dir.names(MAX_ORPHAN_SCAN_ENTRIES, || Ok(())) else {
        return;
    };
    for name in names {
        if is_claude_quota_staging_filename(&name) {
            let _ = dir.remove(&name);
        }
    }
}

fn persist_claude_quota(
    metadata_root: &FsPath,
    lease: Option<&WorkspaceLease>,
    command_digest: &str,
    observed_at: &str,
    windows: &[QuotaWindow],
) -> io::Result<()> {
    let persisted_windows: Vec<PersistedClaudeQuotaWindow> = windows
        .iter()
        .filter_map(|window| {
            Some(PersistedClaudeQuotaWindow {
                bucket: window.bucket.clone(),
                remaining_percent: window.remaining_percent,
                minutes: window.minutes?,
                resets_at: window.resets_at,
            })
        })
        .collect();
    if persisted_windows.is_empty() {
        return Ok(());
    }
    let payload = PersistedClaudeQuota {
        schema_version: CLAUDE_QUOTA_SCHEMA_VERSION,
        command_digest: command_digest.to_string(),
        observed_at: observed_at.to_string(),
        windows: persisted_windows,
    };
    let bytes = serde_json::to_vec(&payload).map_err(io::Error::other)?;
    if bytes.len() > MAX_RATE_LIMITS_BODY_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "persisted Claude quota exceeds byte limit",
        ));
    }
    let dir = match HeldDir::open(metadata_root) {
        Ok(dir) => dir,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir_all(metadata_root)?;
            HeldDir::open(metadata_root)?
        }
        Err(error) => return Err(error),
    };
    if let Some(lease) = lease {
        lease.validate_directory(dir.file())?;
    }
    cleanup_orphaned_staging_files(&dir);
    let mut staged = StagedQuotaFile::create(&dir)?;
    staged.file.write_all(&bytes)?;
    staged.file.sync_all()?;
    if dir.entry(&staged.name)? != Some(held_dir::identity(&staged.file)?) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "staged Claude quota entry was replaced before publish",
        ));
    }
    dir.replace(&staged.file, &staged.name, CLAUDE_QUOTA_FILENAME)?;
    staged.renamed = true;
    dir.file().sync_all()
}

fn read_persisted_claude_quota(
    metadata_root: &FsPath,
    lease: Option<&WorkspaceLease>,
    expected_command_digest: &str,
    now_secs: i64,
) -> PersistedRead {
    let Ok(dir) = HeldDir::open(metadata_root) else {
        return PersistedRead::MissingOrInvalid;
    };
    if let Some(lease) = lease {
        if lease.validate_directory(dir.file()).is_err() {
            return PersistedRead::MissingOrInvalid;
        }
    }
    cleanup_orphaned_staging_files(&dir);
    let Ok(Some(file)) = dir.open_file(CLAUDE_QUOTA_FILENAME) else {
        return PersistedRead::MissingOrInvalid;
    };
    let Ok(meta) = file.metadata() else {
        return PersistedRead::MissingOrInvalid;
    };
    if meta.len() > MAX_RATE_LIMITS_BODY_BYTES as u64 {
        return PersistedRead::MissingOrInvalid;
    }
    let mut bytes = Vec::new();
    if (&file)
        .take((MAX_RATE_LIMITS_BODY_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return PersistedRead::MissingOrInvalid;
    }
    let Ok(parsed) =
        super::parse_bounded_json::<PersistedClaudeQuota>(&bytes, MAX_RATE_LIMITS_BODY_BYTES)
    else {
        return PersistedRead::MissingOrInvalid;
    };
    if parsed.schema_version != CLAUDE_QUOTA_SCHEMA_VERSION
        || parsed.command_digest != expected_command_digest
        || parsed.windows.is_empty()
        || parsed.windows.len() > 2
    {
        return PersistedRead::MissingOrInvalid;
    }
    let Some(observed_secs) = parse_observed_timestamp(&parsed.observed_at) else {
        return PersistedRead::MissingOrInvalid;
    };
    let mut seen_five_hour = false;
    let mut seen_seven_day = false;
    let mut validated = Vec::with_capacity(parsed.windows.len());
    for window in parsed.windows {
        if window.bucket != "claude-code"
            || !window.remaining_percent.is_finite()
            || !(0.0..=100.0).contains(&window.remaining_percent)
        {
            return PersistedRead::MissingOrInvalid;
        }
        match window.minutes {
            CLAUDE_FIVE_HOUR_MINUTES if !seen_five_hour => seen_five_hour = true,
            CLAUDE_SEVEN_DAY_MINUTES if !seen_seven_day => seen_seven_day = true,
            _ => return PersistedRead::MissingOrInvalid,
        }
        if let Some(ts) = window.resets_at {
            if ts <= 0 || chrono::DateTime::from_timestamp(ts, 0).is_none() {
                return PersistedRead::MissingOrInvalid;
            }
        }
        validated.push(QuotaWindow {
            bucket: window.bucket,
            remaining_percent: window.remaining_percent,
            minutes: Some(window.minutes),
            resets_at: window.resets_at,
            unlimited: None,
        });
    }
    let live = filter_live_claude_windows(&validated, observed_secs, now_secs);
    if live.is_empty() {
        return PersistedRead::Expired;
    }
    PersistedRead::Live {
        observed_at: parsed.observed_at,
        windows: live,
    }
}

fn remove_persisted_claude_quota(metadata_root: &FsPath, lease: Option<&WorkspaceLease>) {
    if let Ok(dir) = HeldDir::open(metadata_root) {
        if let Some(lease) = lease {
            if lease.validate_directory(dir.file()).is_err() {
                return;
            }
        }
        cleanup_orphaned_staging_files(&dir);
        let _ = dir.remove(CLAUDE_QUOTA_FILENAME);
    }
}

fn resolve_claude_reading(
    slot: &Mutex<Option<ClaudeQuotaSnapshot>>,
    workspace: &Arc<WorkspaceIdentity>,
    metadata_root: &FsPath,
    lease: Option<&WorkspaceLease>,
    expected_command_digest: &str,
    now_secs: i64,
) -> Option<Value> {
    // Hold `slot` across disk reads and expiry cleanup so an overlapping
    // rate-limits report cannot publish a fresh file right before expiry
    // cleanup unlinks `claude-quota.json`.
    let Ok(mut guard) = slot.lock() else {
        return None;
    };
    if let Some(snapshot) = guard.as_ref() {
        if Arc::ptr_eq(&snapshot.workspace, workspace)
            && snapshot.command_digest == expected_command_digest
        {
            if let Some(observed_secs) = parse_observed_timestamp(&snapshot.observed_at) {
                let live = filter_live_claude_windows(&snapshot.windows, observed_secs, now_secs);
                if live.is_empty() {
                    *guard = None;
                    remove_persisted_claude_quota(metadata_root, lease);
                    return None;
                }
                return Some(json!({
                    "observedAt": snapshot.observed_at,
                    "windows": live,
                }));
            }
            *guard = None;
        }
    }
    match read_persisted_claude_quota(metadata_root, lease, expected_command_digest, now_secs) {
        PersistedRead::Live {
            observed_at,
            windows,
        } => {
            *guard = Some(ClaudeQuotaSnapshot {
                workspace: workspace.clone(),
                command_digest: expected_command_digest.to_string(),
                observed_at: observed_at.clone(),
                windows: windows.clone(),
            });
            Some(json!({
                "observedAt": observed_at,
                "windows": windows,
            }))
        }
        PersistedRead::Expired => {
            remove_persisted_claude_quota(metadata_root, lease);
            None
        }
        PersistedRead::MissingOrInvalid => None,
    }
}

struct Scope {
    workspace: Arc<WorkspaceIdentity>,
    metadata_root: PathBuf,
    lease: Option<Arc<WorkspaceLease>>,
    active_revision: u64,
    config_revision: Option<HarnessDocumentRevision>,
    codex_enabled: bool,
    antigravity_enabled: bool,
    copilot_enabled: bool,
    claude_command_digest: Option<String>,
}

impl Scope {
    fn current(state: &AppState) -> Option<Self> {
        let store = state.harness_store.snapshot().ok()?;
        let guard = state.workspace.lock().ok()?;
        let workspace = guard.as_ref()?;
        let memory = workspace.metadata.read_workspace_memory()?;
        let codex_enabled = tool_enabled_with_command(&store, &memory, "codex", "codex");
        let antigravity_enabled = tool_enabled_with_command(&store, &memory, "antigravity", "agy");
        let copilot_enabled = tool_enabled_with_command(&store, &memory, "copilot", "copilot");
        let claude_command_digest = claude_enabled_command(&store, &memory).map(command_digest);
        if !codex_enabled
            && !antigravity_enabled
            && !copilot_enabled
            && claude_command_digest.is_none()
        {
            return None;
        }
        Some(Self {
            workspace: workspace.adopted_identity.clone()?,
            metadata_root: workspace.metadata.root_path(),
            lease: workspace.lease.clone(),
            active_revision: memory.active_harness_revision,
            config_revision: store.document_revision,
            codex_enabled,
            antigravity_enabled,
            copilot_enabled,
            claude_command_digest,
        })
    }

    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.workspace, &other.workspace)
            && self.metadata_root == other.metadata_root
            && self.lease.as_ref().map(Arc::as_ptr) == other.lease.as_ref().map(Arc::as_ptr)
            && self.active_revision == other.active_revision
            && self.config_revision == other.config_revision
            && self.codex_enabled == other.codex_enabled
            && self.antigravity_enabled == other.antigravity_enabled
            && self.copilot_enabled == other.copilot_enabled
            && self.claude_command_digest == other.claude_command_digest
    }
}

// One cache for the currently checked workspace/configuration, not a map of
// accounts. Taking it before a probe means cancellation and scope conflicts
// drop the old readings even when the request never returns a response.
struct UsageCache {
    scope: Scope,
    codex: Option<CachedReading>,
    copilot: Option<CachedReading>,
}

struct CachedReading {
    account: AccountKey,
    observed_at: String,
    windows: Vec<QuotaWindow>,
}

impl CachedReading {
    fn response(&self, stale: bool) -> Value {
        json!({"observedAt": self.observed_at, "windows": self.windows, "stale": stale})
    }
}

fn resolve_reading(
    previous: Option<CachedReading>,
    observation: Option<QuotaObservation>,
    observed_at: &str,
) -> (Option<CachedReading>, Value) {
    let Some(observation) = observation else {
        return (None, Value::Null);
    };
    if let Some(windows) = observation.windows {
        let response = json!({"observedAt": observed_at, "windows": windows, "stale": false});
        let cached = observation.account.map(|account| CachedReading {
            account,
            observed_at: observed_at.into(),
            windows,
        });
        return (cached, response);
    }
    match previous.filter(|reading| Some(&reading.account) == observation.account.as_ref()) {
        Some(reading) => {
            let response = reading.response(true);
            (Some(reading), response)
        }
        None => (None, Value::Null),
    }
}

pub(crate) async fn report_claude_rate_limits(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
    Json(payload): Json<Value>,
) -> StatusCode {
    let report_token = super::api_auth::bearer_token(&headers).map(str::to_owned);
    let saved = match SavedRecord::find(&state, &id).await {
        Ok(saved) => saved,
        Err(ReadFailure::Missing) => return StatusCode::NOT_FOUND,
        Err(ReadFailure::Unavailable) => return StatusCode::SERVICE_UNAVAILABLE,
    };
    report_claude_rate_limits_with(
        &state,
        CLAUDE_QUOTA.clone(),
        &id,
        report_token.as_deref(),
        &payload,
        saved.as_ref(),
    )
    .await
}

async fn report_claude_rate_limits_with(
    state: &AppState,
    slot: Arc<Mutex<Option<ClaudeQuotaSnapshot>>>,
    session_id: &str,
    report_token: Option<&str>,
    payload: &Value,
    saved: Option<&SavedRecord>,
) -> StatusCode {
    let (adopted_identity, metadata_root, lease, launched_digest) = {
        let Ok(guard) = state.workspace.lock() else {
            return StatusCode::INTERNAL_SERVER_ERROR;
        };
        let Some(workspace) = guard.as_ref() else {
            return StatusCode::CONFLICT;
        };
        let Some(identity) = workspace.adopted_identity.clone() else {
            return StatusCode::CONFLICT;
        };
        let Some(session) = record_in(workspace, saved, session_id) else {
            return StatusCode::NOT_FOUND;
        };
        if session.harness != "claude-code" {
            return StatusCode::BAD_REQUEST;
        }
        let Ok(sessions) = state.sessions.lock() else {
            return StatusCode::INTERNAL_SERVER_ERROR;
        };
        let token_matches = report_token.is_none_or(|token| {
            crate::runtime::terminal_runtime::verify_workflow_report_token(session_id, token)
        });
        let launched_digest = if token_matches {
            sessions
                .get(session_id)
                .filter(|handle| handle.info.has_live_runtime())
                .and_then(|handle| handle.runtime.claude_command_digest.clone())
        } else {
            None
        };
        (
            identity,
            workspace.metadata.root_path(),
            workspace.lease.clone(),
            launched_digest,
        )
    };
    let Some(windows) = parse_claude_rate_limits(payload) else {
        return StatusCode::BAD_REQUEST;
    };
    let Some(launched_digest) = launched_digest else {
        return StatusCode::CONFLICT;
    };
    let Ok(store) = state.harness_store.snapshot() else {
        return StatusCode::INTERNAL_SERVER_ERROR;
    };
    let Some(current_digest) = claude_configured_command(&store).map(command_digest) else {
        return StatusCode::CONFLICT;
    };
    if current_digest != launched_digest {
        return StatusCode::CONFLICT;
    }
    let observed_at = chrono::Utc::now().to_rfc3339();
    let harness_store = state.harness_store.clone();
    let session_id_owned = session_id.to_string();
    let report_token_owned = report_token.map(str::to_owned);
    match tokio::task::spawn_blocking(move || {
        let Ok(mut guard) = slot.lock() else {
            return StatusCode::INTERNAL_SERVER_ERROR;
        };
        if report_token_owned.as_deref().is_some_and(|token| {
            !crate::runtime::terminal_runtime::verify_workflow_report_token(
                &session_id_owned,
                token,
            )
        }) {
            return StatusCode::CONFLICT;
        }
        let Ok(store) = harness_store.snapshot() else {
            return StatusCode::INTERNAL_SERVER_ERROR;
        };
        if claude_configured_command(&store)
            .map(command_digest)
            .as_deref()
            != Some(launched_digest.as_str())
        {
            return StatusCode::CONFLICT;
        }
        if let Err(error) = persist_claude_quota(
            &metadata_root,
            lease.as_deref(),
            &launched_digest,
            &observed_at,
            &windows,
        ) {
            tracing::warn!("Failed to persist Claude quota snapshot: {error}");
        }
        *guard = Some(ClaudeQuotaSnapshot {
            workspace: adopted_identity,
            command_digest: launched_digest,
            observed_at,
            windows,
        });
        StatusCode::NO_CONTENT
    })
    .await
    {
        Ok(status) => status,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub(crate) async fn refresh(State(state): State<Arc<AppState>>) -> Result<Json<Value>, StatusCode> {
    refresh_with(
        &state,
        &REFRESH,
        CLAUDE_QUOTA.clone(),
        crate::runtime::codex_native::read_installed_allowance,
        crate::runtime::quota::read_antigravity_allowance,
        crate::runtime::copilot_quota::read_copilot_allowance,
    )
    .await
}

async fn refresh_with<FCodex, FAntigravity, FCopilot, FutCodex, FutAntigravity, FutCopilot>(
    state: &AppState,
    refresh_lock: &tokio::sync::Mutex<Option<UsageCache>>,
    claude_slot: Arc<Mutex<Option<ClaudeQuotaSnapshot>>>,
    read_codex: FCodex,
    read_antigravity: FAntigravity,
    read_copilot: FCopilot,
) -> Result<Json<Value>, StatusCode>
where
    FCodex: FnOnce() -> FutCodex,
    FAntigravity: FnOnce() -> FutAntigravity,
    FCopilot: FnOnce() -> FutCopilot,
    FutCodex: std::future::Future<Output = Option<QuotaObservation>>,
    FutAntigravity: std::future::Future<Output = Option<Vec<QuotaWindow>>>,
    FutCopilot: std::future::Future<Output = Option<QuotaObservation>>,
{
    let mut cache = refresh_lock
        .try_lock()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let previous = cache.take();
    let Some(scope) = Scope::current(state) else {
        return Ok(Json(
            json!({"codex": null, "antigravity": null, "copilot": null, "claude-code": null}),
        ));
    };
    let (old_codex, old_copilot) = previous
        .filter(|previous| previous.scope.matches(&scope))
        .map(|previous| (previous.codex, previous.copilot))
        .unwrap_or_default();
    let (codex_observation, antigravity_windows, copilot_observation) = tokio::join!(
        async {
            if scope.codex_enabled {
                read_codex().await
            } else {
                None
            }
        },
        async {
            if scope.antigravity_enabled {
                read_antigravity().await
            } else {
                None
            }
        },
        async {
            if scope.copilot_enabled {
                read_copilot().await
            } else {
                None
            }
        },
    );
    if !Scope::current(state).is_some_and(|current| scope.matches(&current)) {
        return Err(StatusCode::CONFLICT);
    }
    let now = chrono::Utc::now();
    let claude_reading = if let Some(digest) = scope.claude_command_digest.clone() {
        let workspace = scope.workspace.clone();
        let metadata_root = scope.metadata_root.clone();
        let lease = scope.lease.clone();
        let now_secs = now.timestamp();
        let reading = match tokio::task::spawn_blocking(move || {
            resolve_claude_reading(
                &claude_slot,
                &workspace,
                &metadata_root,
                lease.as_deref(),
                &digest,
                now_secs,
            )
        })
        .await
        {
            Ok(reading) => reading,
            Err(error) => {
                tracing::warn!("Claude quota refresh task failed: {error}");
                None
            }
        };
        if !Scope::current(state).is_some_and(|current| scope.matches(&current)) {
            return Err(StatusCode::CONFLICT);
        }
        reading
    } else {
        None
    };
    let observed_at = now.to_rfc3339();
    let (codex, codex_reading) = resolve_reading(old_codex, codex_observation, &observed_at);
    let (copilot, copilot_reading) =
        resolve_reading(old_copilot, copilot_observation, &observed_at);
    *cache = Some(UsageCache {
        scope,
        codex,
        copilot,
    });
    Ok(Json(json!({
        "codex": codex_reading,
        "antigravity": antigravity_windows.map(|windows| json!({"observedAt": observed_at, "windows": windows})),
        "copilot": copilot_reading,
        "claude-code": claude_reading,
    })))
}

#[cfg(test)]
#[test]
fn allowance_scope_rejects_replacement_workspace_and_changed_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap());
    let digest = Some(command_digest("claude"));
    let initial = Scope {
        workspace: workspace.clone(),
        metadata_root: dir.path().to_path_buf(),
        lease: None,
        active_revision: 1,
        config_revision: None,
        codex_enabled: true,
        antigravity_enabled: true,
        copilot_enabled: true,
        claude_command_digest: digest.clone(),
    };
    let mut current = Scope {
        workspace,
        metadata_root: dir.path().to_path_buf(),
        lease: None,
        active_revision: 1,
        config_revision: None,
        codex_enabled: true,
        antigravity_enabled: true,
        copilot_enabled: true,
        claude_command_digest: digest.clone(),
    };
    assert!(initial.matches(&current));
    current.active_revision += 1;
    assert!(!initial.matches(&current));
    current.active_revision = 1;
    current.config_revision = Some(
        serde_json::from_value(json!(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        ))
        .unwrap(),
    );
    assert!(!initial.matches(&current));
    current.config_revision = None;
    current.antigravity_enabled = false;
    assert!(!initial.matches(&current));
    current.antigravity_enabled = true;
    current.codex_enabled = false;
    assert!(!initial.matches(&current));
    current.codex_enabled = true;
    current.copilot_enabled = false;
    assert!(!initial.matches(&current));
    current.copilot_enabled = true;
    current.claude_command_digest = None;
    assert!(!initial.matches(&current));
    current.claude_command_digest = Some(command_digest("/opt/homebrew/bin/claude"));
    assert!(!initial.matches(&current));
    current.claude_command_digest = digest;
    current.workspace = Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap());
    assert!(!initial.matches(&current));
}

#[cfg(test)]
#[test]
fn filter_live_claude_windows_handles_reset_boundaries_and_missing_resets() {
    let observed = 1_700_000_000;
    let windows = vec![
        QuotaWindow {
            bucket: "claude-code".into(),
            remaining_percent: 60.0,
            minutes: Some(CLAUDE_FIVE_HOUR_MINUTES),
            resets_at: Some(observed + 3_600),
            unlimited: None,
        },
        QuotaWindow {
            bucket: "claude-code".into(),
            remaining_percent: 80.0,
            minutes: Some(CLAUDE_SEVEN_DAY_MINUTES),
            resets_at: None,
            unlimited: None,
        },
    ];
    // Before 5h reset, both windows stay live.
    assert_eq!(
        filter_live_claude_windows(&windows, observed, observed + 3_599).len(),
        2
    );
    // At exact 5h reset boundary, 5h drops while 7d without resets_at stays live.
    let at_reset = filter_live_claude_windows(&windows, observed, observed + 3_600);
    assert_eq!(at_reset.len(), 1);
    assert_eq!(at_reset[0].minutes, Some(CLAUDE_SEVEN_DAY_MINUTES));
    // Once 7 days elapse from observed_at, 7d without resets_at also expires.
    assert!(filter_live_claude_windows(&windows, observed, observed + 7 * 24 * 3_600).is_empty());
    // A far-future observed_at (> 5 min clock skew) without resets_at is rejected.
    assert!(filter_live_claude_windows(
        &windows[1..],
        observed + MAX_CLOCK_SKEW_SECS + 1,
        observed
    )
    .is_empty());
}

#[cfg(test)]
mod route_tests {
    use super::*;
    use crate::runtime::quota::QuotaWindow;
    use axum::{body::Body, http::Request, routing::post, Router};
    use http_body_util::BodyExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tower::ServiceExt;

    fn adopted_state(active_harness_ids: &[&str]) -> (tempfile::TempDir, Arc<AppState>) {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let mut guard = state.workspace.lock().unwrap();
        let workspace = guard.as_mut().unwrap();
        workspace.adopted_identity =
            Some(Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap()));
        let mut memory = workspace
            .metadata
            .read_workspace_memory()
            .unwrap_or_default();
        memory.active_harness_ids = active_harness_ids
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        memory.active_harness_revision = 1;
        workspace.metadata.write_workspace_memory(&memory);
        workspace.lease = Some(Arc::new(
            WorkspaceLease::acquire(&workspace.metadata.root_path()).unwrap(),
        ));
        drop(guard);
        (dir, state)
    }

    async fn post_refresh(router: Router) -> (StatusCode, Value) {
        let response = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/harnesses/usage/refresh")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }

    #[tokio::test]
    async fn refresh_route_returns_null_readings_without_probing_when_no_supported_tools_enabled() {
        let (_dir, state) = adopted_state(&["opencode"]);
        let probes_called = Arc::new(AtomicUsize::new(0));
        let counter = probes_called.clone();
        let lock = Arc::new(tokio::sync::Mutex::new(None));
        let claude_slot = Arc::new(Mutex::new(None));
        let router = Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let counter = counter.clone();
                    let lock = lock.clone();
                    let claude_slot = claude_slot.clone();
                    async move {
                        refresh_with(
                            &st,
                            &lock,
                            claude_slot,
                            || {
                                counter.fetch_add(1, Ordering::SeqCst);
                                async { None }
                            },
                            || {
                                counter.fetch_add(1, Ordering::SeqCst);
                                async { None }
                            },
                            || {
                                counter.fetch_add(1, Ordering::SeqCst);
                                async { None }
                            },
                        )
                        .await
                    }
                }),
            )
            .with_state(state);

        let (status, body) = post_refresh(router).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body,
            json!({"codex": null, "antigravity": null, "copilot": null, "claude-code": null})
        );
        assert_eq!(probes_called.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn refresh_route_combines_codex_antigravity_and_copilot_readings() {
        let (_dir, state) = adopted_state(&["codex", "antigravity", "copilot"]);
        let lock = Arc::new(tokio::sync::Mutex::new(None));
        let claude_slot = Arc::new(Mutex::new(None));
        let router = Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let lock = lock.clone();
                    let claude_slot = claude_slot.clone();
                    async move {
                        refresh_with(
                            &st,
                            &lock,
                            claude_slot,
                            || async {
                                Some(QuotaObservation::fresh(
                                    None,
                                    vec![QuotaWindow {
                                        bucket: "codex".into(),
                                        remaining_percent: 75.0,
                                        minutes: Some(300),
                                        resets_at: Some(1_800_000_000),
                                        unlimited: None,
                                    }],
                                ))
                            },
                            || async {
                                Some(vec![QuotaWindow {
                                    bucket: "Gemini Models".into(),
                                    remaining_percent: 99.0,
                                    minutes: Some(10080),
                                    resets_at: None,
                                    unlimited: None,
                                }])
                            },
                            || async {
                                Some(QuotaObservation::fresh(
                                    None,
                                    vec![
                                        QuotaWindow {
                                            bucket: "Premium interactions".into(),
                                            remaining_percent: 39.7,
                                            minutes: None,
                                            resets_at: Some(1_800_000_000),
                                            unlimited: None,
                                        },
                                        QuotaWindow {
                                            bucket: "Chat".into(),
                                            remaining_percent: 100.0,
                                            minutes: None,
                                            resets_at: None,
                                            unlimited: Some(true),
                                        },
                                    ],
                                ))
                            },
                        )
                        .await
                    }
                }),
            )
            .with_state(state);

        let (status, body) = post_refresh(router).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["codex"]["observedAt"].as_str().is_some());
        assert_eq!(body["codex"]["windows"][0]["bucket"], "codex");
        assert_eq!(body["codex"]["windows"][0]["remainingPercent"], 75.0);
        assert!(body["codex"]["windows"][0].get("unlimited").is_none());
        assert_eq!(body["antigravity"]["windows"][0]["bucket"], "Gemini Models");
        assert_eq!(body["antigravity"]["windows"][0]["resetsAt"], Value::Null);
        assert_eq!(
            body["copilot"]["windows"][0]["bucket"],
            "Premium interactions"
        );
        assert_eq!(body["copilot"]["windows"][0]["minutes"], Value::Null);
        assert_eq!(body["copilot"]["windows"][1]["bucket"], "Chat");
        assert_eq!(body["copilot"]["windows"][1]["unlimited"], true);
    }

    fn fresh(provider: &str, account: &str, percent: f64) -> Option<QuotaObservation> {
        Some(QuotaObservation::fresh(
            AccountKey::derive(provider, &[account]),
            vec![QuotaWindow {
                bucket: provider.into(),
                remaining_percent: percent,
                minutes: Some(300),
                resets_at: None,
                unlimited: None,
            }],
        ))
    }

    fn failed(provider: &str, account: &str) -> Option<QuotaObservation> {
        QuotaObservation::verified_failure(AccountKey::derive(provider, &[account]))
    }

    async fn refresh_observations(
        state: &AppState,
        cache: &tokio::sync::Mutex<Option<UsageCache>>,
        codex: Option<QuotaObservation>,
        copilot: Option<QuotaObservation>,
    ) -> Value {
        refresh_with(
            state,
            cache,
            Arc::new(Mutex::new(None)),
            || async { codex },
            || async { None },
            || async { copilot },
        )
        .await
        .unwrap()
        .0
    }

    #[tokio::test]
    async fn gherkin_verified_failures_preserve_independent_readings_and_recover() {
        let (_dir, state) = adopted_state(&["codex", "copilot"]);
        let cache = tokio::sync::Mutex::new(None);
        // No reading has succeeded: a verified failure cannot invent one.
        let empty = refresh_observations(&state, &cache, failed("codex", "a"), None).await;
        assert_eq!(empty["codex"], Value::Null);
        let first = refresh_observations(
            &state,
            &cache,
            fresh("codex", "a", 75.0),
            fresh("copilot", "b", 60.0),
        )
        .await;
        let partial = refresh_observations(
            &state,
            &cache,
            failed("codex", "a"),
            fresh("copilot", "b", 50.0),
        )
        .await;
        assert_eq!(partial["codex"]["windows"][0]["remainingPercent"], 75.0);
        assert_eq!(partial["codex"]["observedAt"], first["codex"]["observedAt"]);
        assert_eq!(partial["codex"]["stale"], true);
        assert_eq!(partial["copilot"]["windows"][0]["remainingPercent"], 50.0);
        assert_eq!(partial["copilot"]["stale"], false);
        assert!(partial["copilot"]["observedAt"].is_string());

        let both_failed =
            refresh_observations(&state, &cache, failed("codex", "a"), failed("copilot", "b"))
                .await;
        assert_eq!(both_failed["codex"], partial["codex"]);
        assert_eq!(
            both_failed["copilot"]["observedAt"],
            partial["copilot"]["observedAt"]
        );
        assert_eq!(both_failed["copilot"]["stale"], true);

        let recovered = refresh_observations(&state, &cache, fresh("codex", "a", 40.0), None).await;
        assert_eq!(recovered["codex"]["windows"][0]["remainingPercent"], 40.0);
        assert_eq!(recovered["codex"]["stale"], false);
        assert_eq!(recovered["copilot"], Value::Null);
        assert!(recovered["codex"].get("account").is_none());
    }

    #[tokio::test]
    async fn gherkin_unknown_or_changed_account_drops_previous_reading() {
        let (_dir, state) = adopted_state(&["codex", "copilot"]);
        let cache = tokio::sync::Mutex::new(None);
        for bad in [None, failed("codex", "different")] {
            refresh_observations(&state, &cache, fresh("codex", "a", 75.0), None).await;
            assert_eq!(
                refresh_observations(&state, &cache, bad, None).await["codex"],
                Value::Null
            );
            // Old account cannot resurrect a reading discarded on uncertainty.
            assert_eq!(
                refresh_observations(&state, &cache, failed("codex", "a"), None).await["codex"],
                Value::Null
            );
        }
        // Unscoped legacy Copilot success is displayed fresh, never cached.
        let unscoped = fresh("copilot", "b", 60.0)
            .map(|reading| QuotaObservation::fresh(None, reading.windows.unwrap()));
        let fresh_legacy = refresh_observations(&state, &cache, None, unscoped).await;
        assert_eq!(fresh_legacy["copilot"]["stale"], false);
        assert_eq!(
            refresh_observations(&state, &cache, None, failed("copilot", "b")).await["copilot"],
            Value::Null
        );
    }

    #[tokio::test]
    async fn gherkin_changed_workspace_or_tool_revision_invalidates_cached_readings() {
        let (dir, state) = adopted_state(&["codex"]);
        let cache = tokio::sync::Mutex::new(None);
        for workspace_changed in [true, false] {
            refresh_observations(&state, &cache, fresh("codex", "a", 75.0), None).await;
            {
                let mut guard = state.workspace.lock().unwrap();
                let workspace = guard.as_mut().unwrap();
                if workspace_changed {
                    workspace.adopted_identity =
                        Some(Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap()));
                } else {
                    let mut memory = workspace.metadata.read_workspace_memory().unwrap();
                    memory.active_harness_revision += 1;
                    workspace.metadata.write_workspace_memory(&memory);
                }
            }
            assert_eq!(
                refresh_observations(&state, &cache, failed("codex", "a"), None).await["codex"],
                Value::Null
            );
        }
    }

    #[tokio::test]
    async fn gherkin_mid_refresh_scope_change_cannot_restore_cached_reading() {
        let (_dir, state) = adopted_state(&["codex"]);
        let cache = tokio::sync::Mutex::new(None);
        refresh_observations(&state, &cache, fresh("codex", "a", 75.0), None).await;
        let result = refresh_with(
            &state,
            &cache,
            Arc::new(Mutex::new(None)),
            || async {
                let guard = state.workspace.lock().unwrap();
                let workspace = guard.as_ref().unwrap();
                let mut memory = workspace.metadata.read_workspace_memory().unwrap();
                memory.active_harness_revision += 1;
                workspace.metadata.write_workspace_memory(&memory);
                failed("codex", "a")
            },
            || async { None },
            || async { None },
        )
        .await;
        assert!(matches!(result, Err(StatusCode::CONFLICT)));
        assert!(cache.lock().await.is_none());
        assert_eq!(
            refresh_observations(&state, &cache, failed("codex", "a"), None).await["codex"],
            Value::Null
        );
    }

    #[tokio::test]
    async fn refresh_route_returns_429_when_refresh_is_already_in_flight() {
        let (_dir, state) = adopted_state(&["antigravity"]);
        let lock = Arc::new(tokio::sync::Mutex::new(None));
        let route_lock = lock.clone();
        let claude_slot = Arc::new(Mutex::new(None));
        let _held = lock.lock().await;
        let router = Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let lock = route_lock.clone();
                    let claude_slot = claude_slot.clone();
                    async move {
                        refresh_with(
                            &st,
                            &lock,
                            claude_slot,
                            || async { None },
                            || async { None },
                            || async { None },
                        )
                        .await
                    }
                }),
            )
            .with_state(state);

        let (status, _) = post_refresh(router).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn refresh_route_returns_409_when_workspace_revision_changes_mid_refresh() {
        let (_dir, state) = adopted_state(&["antigravity"]);
        let lock = Arc::new(tokio::sync::Mutex::new(None));
        let claude_slot = Arc::new(Mutex::new(None));
        let router = Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let lock = lock.clone();
                    let claude_slot = claude_slot.clone();
                    async move {
                        let st_for_probe = st.clone();
                        refresh_with(
                            &st,
                            &lock,
                            claude_slot,
                            || async { None },
                            move || async move {
                                let guard = st_for_probe.workspace.lock().unwrap();
                                let workspace = guard.as_ref().unwrap();
                                let mut memory =
                                    workspace.metadata.read_workspace_memory().unwrap();
                                memory.active_harness_revision += 1;
                                workspace.metadata.write_workspace_memory(&memory);
                                Some(vec![QuotaWindow {
                                    bucket: "Gemini Models".into(),
                                    remaining_percent: 95.0,
                                    minutes: Some(300),
                                    resets_at: None,
                                    unlimited: None,
                                }])
                            },
                            || async { None },
                        )
                        .await
                    }
                }),
            )
            .with_state(state);

        let (status, _) = post_refresh(router).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn claude_rate_limits_report_surfaces_in_refresh_and_is_scoped_to_workspace() {
        let (dir, state) = adopted_state(&["claude-code"]);
        let mut session = crate::test_support::test_session_metadata(
            "claude-session",
            "Claude session",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude-code".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        insert_live_claude_handle(
            &state,
            dir.path(),
            "claude-session",
            Some(command_digest("claude")),
        );

        let future_reset = chrono::Utc::now().timestamp() + 3600;
        let claude_slot = Arc::new(Mutex::new(None));
        let status = report_claude_rate_limits_with(
            &state,
            claude_slot.clone(),
            "claude-session",
            None,
            &json!({
                "fiveHour": { "usedPercentage": 12.5, "resetsAt": future_reset },
                "sevenDay": { "usedPercentage": 24.0 }
            }),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let bad_status = report_claude_rate_limits_with(
            &state,
            claude_slot.clone(),
            "missing-session",
            None,
            &json!({}),
            None,
        )
        .await;
        assert_eq!(bad_status, StatusCode::NOT_FOUND);

        let lock = Arc::new(tokio::sync::Mutex::new(None));
        let slot_for_route = claude_slot.clone();
        let router = Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let lock = lock.clone();
                    let slot = slot_for_route.clone();
                    async move {
                        refresh_with(
                            &st,
                            &lock,
                            slot,
                            || async { None },
                            || async { None },
                            || async { None },
                        )
                        .await
                    }
                }),
            )
            .with_state(state.clone());

        let (status, body) = post_refresh(router).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["claude-code"]["observedAt"].as_str().is_some());
        assert_eq!(body["claude-code"]["windows"][0]["remainingPercent"], 87.5);
        assert_eq!(body["claude-code"]["windows"][0]["minutes"], 300);
        assert_eq!(body["claude-code"]["windows"][1]["remainingPercent"], 76.0);
        assert_eq!(body["claude-code"]["windows"][1]["minutes"], 10080);

        // A different workspace hides the previous workspace's passive reading.
        let (_other_dir, other_state) = adopted_state(&["claude-code"]);
        let lock2 = Arc::new(tokio::sync::Mutex::new(None));
        let router2 = Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let lock = lock2.clone();
                    let slot = claude_slot.clone();
                    async move {
                        refresh_with(
                            &st,
                            &lock,
                            slot,
                            || async { None },
                            || async { None },
                            || async { None },
                        )
                        .await
                    }
                }),
            )
            .with_state(other_state);
        let (status, body) = post_refresh(router2).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["claude-code"], Value::Null);
    }

    #[tokio::test]
    async fn rate_limits_route_rejects_oversized_body_with_413() {
        use axum::extract::DefaultBodyLimit;

        let (dir, state) = adopted_state(&["claude-code"]);
        let mut session = crate::test_support::test_session_metadata(
            "claude-session",
            "Claude session",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude-code".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);

        let claude_slot = Arc::new(Mutex::new(None));
        let router = Router::new()
            .route(
                "/sessions/:id/rate-limits",
                post(
                    move |State(st): State<Arc<AppState>>,
                          Path(id): Path<String>,
                          Json(payload): Json<Value>| {
                        let slot = claude_slot.clone();
                        async move {
                            report_claude_rate_limits_with(&st, slot, &id, None, &payload, None)
                                .await
                        }
                    },
                ),
            )
            .layer(DefaultBodyLimit::max(MAX_RATE_LIMITS_BODY_BYTES))
            .with_state(state);

        let oversized = format!(
            r#"{{"fiveHour":{{"usedPercentage":10}},"padding":"{}"}}"#,
            "x".repeat(MAX_RATE_LIMITS_BODY_BYTES + 64)
        );
        let response = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/sessions/claude-session/rate-limits")
                    .header("content-type", "application/json")
                    .body(Body::from(oversized))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn rate_limits_route_rejects_non_claude_session_and_invalid_payload_with_400() {
        let (dir, state) = adopted_state(&["claude-code", "codex"]);
        let mut codex_session = crate::test_support::test_session_metadata(
            "codex-session",
            "Codex session",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        codex_session.harness = "codex".into();
        let mut claude_session = crate::test_support::test_session_metadata(
            "claude-session",
            "Claude session",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        claude_session.harness = "claude-code".into();
        {
            let guard = state.workspace.lock().unwrap();
            let meta = &guard.as_ref().unwrap().metadata;
            meta.write_session(&codex_session);
            meta.write_session(&claude_session);
        }

        let claude_slot = Arc::new(Mutex::new(None));
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                claude_slot.clone(),
                "codex-session",
                None,
                &json!({"fiveHour": {"usedPercentage": 25.0}}),
                None,
            )
            .await,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                claude_slot.clone(),
                "claude-session",
                None,
                &json!({"fiveHour": {"usedPercentage": 101.0}}),
                None,
            )
            .await,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                claude_slot.clone(),
                "claude-session",
                None,
                &json!({}),
                None
            )
            .await,
            StatusCode::BAD_REQUEST
        );
        assert!(claude_slot.lock().unwrap().is_none());
    }

    fn write_claude_session(state: &AppState, dir: &std::path::Path, id: &str) {
        let mut session = crate::test_support::test_session_metadata(
            id,
            "Claude session",
            dir.display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude-code".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
    }

    fn set_claude_command_override(state: &AppState, command: &str) {
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                document.overrides.insert(
                    "claude-code".into(),
                    serde_json::from_value(json!({
                        "launch": { "command": command }
                    }))
                    .unwrap(),
                );
                Ok(())
            })
            .unwrap();
    }

    fn refresh_router(
        state: Arc<AppState>,
        claude_slot: Arc<Mutex<Option<ClaudeQuotaSnapshot>>>,
    ) -> Router {
        let lock = Arc::new(tokio::sync::Mutex::new(None));
        Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let lock = lock.clone();
                    let slot = claude_slot.clone();
                    async move {
                        refresh_with(
                            &st,
                            &lock,
                            slot,
                            || async { None },
                            || async { None },
                            || async { None },
                        )
                        .await
                    }
                }),
            )
            .with_state(state)
    }

    #[tokio::test]
    async fn claude_custom_absolute_path_override_enables_quota_refresh_and_rejects_relative() {
        let (dir, state) = adopted_state(&["claude-code"]);
        write_claude_session(&state, dir.path(), "claude-session");

        let custom_claude = dir.path().join("bin").join("claude");
        let custom_claude_str = custom_claude.to_string_lossy().to_string();
        set_claude_command_override(&state, &custom_claude_str);
        insert_live_claude_handle(
            &state,
            dir.path(),
            "claude-session",
            Some(command_digest(&custom_claude_str)),
        );

        let future_reset = chrono::Utc::now().timestamp() + 3600;
        let claude_slot = Arc::new(Mutex::new(None));
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                claude_slot.clone(),
                "claude-session",
                None,
                &json!({
                    "fiveHour": { "usedPercentage": 20.0, "resetsAt": future_reset },
                    "sevenDay": { "usedPercentage": 10.0 }
                }),
                None,
            )
            .await,
            StatusCode::NO_CONTENT
        );

        let (status, body) = post_refresh(refresh_router(state.clone(), claude_slot.clone())).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["claude-code"]["windows"][0]["remainingPercent"], 80.0);
        assert_eq!(body["claude-code"]["windows"][1]["remainingPercent"], 90.0);

        // Persisted snapshot stores only the command digest (never the raw path) with private permissions.
        let metadata_root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let quota_file = metadata_root.join(CLAUDE_QUOTA_FILENAME);
        let persisted_raw = std::fs::read_to_string(&quota_file).unwrap();
        assert!(!persisted_raw.contains(&*custom_claude.to_string_lossy()));
        assert!(persisted_raw.contains(&command_digest(&custom_claude.to_string_lossy())));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&quota_file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Changing the override to a relative non-"claude" command excludes Claude usage.
        set_claude_command_override(&state, "bin/claude");
        let (status, body) = post_refresh(refresh_router(state, claude_slot)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["claude-code"], Value::Null);
    }

    #[tokio::test]
    async fn claude_rate_limits_persist_across_cold_start_and_stay_scoped_to_workspace_and_command()
    {
        let (dir_a, state_a) = adopted_state(&["claude-code"]);
        write_claude_session(&state_a, dir_a.path(), "claude-session");
        insert_live_claude_handle(
            &state_a,
            dir_a.path(),
            "claude-session",
            Some(command_digest("claude")),
        );

        let future_reset = chrono::Utc::now().timestamp() + 3600;
        let first_slot = Arc::new(Mutex::new(None));
        assert_eq!(
            report_claude_rate_limits_with(
                &state_a,
                first_slot.clone(),
                "claude-session",
                None,
                &json!({
                    "fiveHour": { "usedPercentage": 15.0, "resetsAt": future_reset },
                    "sevenDay": { "usedPercentage": 30.0 }
                }),
                None,
            )
            .await,
            StatusCode::NO_CONTENT
        );
        let original_observed_at = first_slot
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .observed_at
            .clone();

        // A fresh empty in-memory slot (sidecar restart) loads the persisted workspace snapshot.
        let restarted_slot = Arc::new(Mutex::new(None));
        let (status, body) =
            post_refresh(refresh_router(state_a.clone(), restarted_slot.clone())).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["claude-code"]["observedAt"], original_observed_at);
        assert_eq!(body["claude-code"]["windows"][0]["remainingPercent"], 85.0);
        assert_eq!(body["claude-code"]["windows"][1]["remainingPercent"], 70.0);

        // Changing the configured claude-code command invalidates the persisted reading.
        let custom_claude = dir_a.path().join("other-claude");
        set_claude_command_override(&state_a, &custom_claude.to_string_lossy());
        let after_override_slot = Arc::new(Mutex::new(None));
        let (status, body) =
            post_refresh(refresh_router(state_a.clone(), after_override_slot)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["claude-code"], Value::Null);

        // A different workspace never sees workspace A's persisted or in-memory snapshot.
        let (_dir_b, state_b) = adopted_state(&["claude-code"]);
        let (status, body) = post_refresh(refresh_router(state_b, restarted_slot)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["claude-code"], Value::Null);
    }

    #[tokio::test]
    async fn claude_persisted_quota_filters_expired_windows_and_removes_fully_expired_file() {
        let (dir, state) = adopted_state(&["claude-code"]);
        write_claude_session(&state, dir.path(), "claude-session");
        insert_live_claude_handle(
            &state,
            dir.path(),
            "claude-session",
            Some(command_digest("claude")),
        );
        let metadata_root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let quota_file = metadata_root.join("claude-quota.json");

        let orphan_tmp = metadata_root.join(".claude-quota-orphaned.tmp");
        std::fs::write(&orphan_tmp, b"stale staged bytes").unwrap();

        let past_reset = chrono::Utc::now().timestamp() - 60;
        let future_reset = chrono::Utc::now().timestamp() + 7200;
        let slot = Arc::new(Mutex::new(None));
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                slot.clone(),
                "claude-session",
                None,
                &json!({
                    "fiveHour": { "usedPercentage": 90.0, "resetsAt": past_reset },
                    "sevenDay": { "usedPercentage": 25.0, "resetsAt": future_reset }
                }),
                None,
            )
            .await,
            StatusCode::NO_CONTENT
        );
        assert!(quota_file.is_file());
        assert!(!orphan_tmp.exists());

        // Cold-start refresh drops the expired 5h window and keeps the live 7d window.
        let cold_slot = Arc::new(Mutex::new(None));
        let (status, body) = post_refresh(refresh_router(state.clone(), cold_slot)).await;
        assert_eq!(status, StatusCode::OK);
        let windows = body["claude-code"]["windows"].as_array().unwrap();
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0]["minutes"], 10080);
        assert_eq!(windows[0]["remainingPercent"], 75.0);

        // When all reported windows have passed reset, refresh returns null and removes the file
        // as well as any orphaned staging file left behind by an interrupted write.
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                slot.clone(),
                "claude-session",
                None,
                &json!({
                    "fiveHour": { "usedPercentage": 95.0, "resetsAt": past_reset }
                }),
                None,
            )
            .await,
            StatusCode::NO_CONTENT
        );
        let orphan_tmp_2 = metadata_root.join(".claude-quota-orphaned-2.tmp");
        std::fs::write(&orphan_tmp_2, b"stale staged bytes").unwrap();
        assert!(quota_file.is_file());
        let cold_slot_2 = Arc::new(Mutex::new(None));
        let (status, body) = post_refresh(refresh_router(state, cold_slot_2)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["claude-code"], Value::Null);
        assert!(!quota_file.exists());
        assert!(!orphan_tmp_2.exists());
    }

    #[tokio::test]
    async fn claude_persisted_quota_rejects_symlink_oversized_and_malformed_files() {
        let (_dir, state) = adopted_state(&["claude-code"]);
        let metadata_root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let quota_file = metadata_root.join("claude-quota.json");

        // Malformed JSON
        std::fs::write(&quota_file, "{not valid json").unwrap();
        let (status, body) =
            post_refresh(refresh_router(state.clone(), Arc::new(Mutex::new(None)))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["claude-code"], Value::Null);

        // Oversized payload (> MAX_RATE_LIMITS_BODY_BYTES)
        let huge = format!(
            r#"{{"padding":"{}"}}"#,
            "a".repeat(MAX_RATE_LIMITS_BODY_BYTES + 128)
        );
        std::fs::write(&quota_file, huge).unwrap();
        let (status, body) =
            post_refresh(refresh_router(state.clone(), Arc::new(Mutex::new(None)))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["claude-code"], Value::Null);

        // Symlinked file on Unix must never be followed
        #[cfg(unix)]
        {
            let outside = tempfile::NamedTempFile::new().unwrap();
            let future_reset = chrono::Utc::now().timestamp() + 3600;
            std::fs::write(
                outside.path(),
                serde_json::to_vec(&json!({
                    "schemaVersion": 1,
                    "commandDigest": hex::encode(<sha2::Sha256 as sha2::Digest>::digest(b"claude")),
                    "observedAt": chrono::Utc::now().to_rfc3339(),
                    "windows": [{
                        "bucket": "claude-code",
                        "remainingPercent": 50.0,
                        "minutes": 300,
                        "resetsAt": future_reset
                    }]
                }))
                .unwrap(),
            )
            .unwrap();
            std::fs::remove_file(&quota_file).unwrap();
            std::os::unix::fs::symlink(outside.path(), &quota_file).unwrap();
            let (status, body) =
                post_refresh(refresh_router(state, Arc::new(Mutex::new(None)))).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(body["claude-code"], Value::Null);
        }
    }

    #[tokio::test]
    async fn refresh_route_returns_409_when_scope_changes_during_blocking_claude_read() {
        let (dir, state) = adopted_state(&["claude-code"]);
        write_claude_session(&state, dir.path(), "claude-session");
        insert_live_claude_handle(
            &state,
            dir.path(),
            "claude-session",
            Some(command_digest("claude")),
        );

        let future_reset = chrono::Utc::now().timestamp() + 3600;
        let write_slot = Arc::new(Mutex::new(None));
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                write_slot,
                "claude-session",
                None,
                &json!({
                    "fiveHour": { "usedPercentage": 20.0, "resetsAt": future_reset }
                }),
                None,
            )
            .await,
            StatusCode::NO_CONTENT
        );

        // Hold an empty `cold_slot` so `refresh_with` passes the pre-blocking
        // scope check and parks inside `spawn_blocking` waiting on the mutex.
        let cold_slot = Arc::new(Mutex::new(None));
        let held = cold_slot.lock().unwrap();
        let refresh_task = tokio::spawn(post_refresh(refresh_router(
            state.clone(),
            cold_slot.clone(),
        )));
        tokio::task::yield_now().await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        let new_override = dir.path().join("other-claude");
        set_claude_command_override(&state, &new_override.to_string_lossy());
        drop(held);

        let (status, _) = refresh_task.await.unwrap();
        assert_eq!(status, StatusCode::CONFLICT);
        // Proves the blocking worker actually ran and loaded the persisted file
        // before the post-blocking scope check rejected the superseded scope.
        assert!(cold_slot.lock().unwrap().is_some());
    }

    fn insert_live_claude_handle(
        state: &AppState,
        dir: &std::path::Path,
        id: &str,
        launched_command_digest: Option<String>,
    ) {
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut runtime = crate::runtime::session_runtime::SessionRuntime::detached_test();
        runtime.claude_command_digest = launched_command_digest;
        let mut info = crate::test_support::test_session_info(
            id,
            "Claude session",
            dir.display().to_string(),
            "running",
            "now",
        );
        info.harness = Some("claude-code".into());
        state.sessions.lock().unwrap().insert(
            id.into(),
            crate::SessionHandle {
                info,
                active_work_hook: false,
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(32),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: Default::default(),
            },
        );
    }

    #[tokio::test]
    async fn rate_limits_route_rejects_reports_after_command_override_changes_or_without_live_binding(
    ) {
        let (dir, state) = adopted_state(&["claude-code"]);
        write_claude_session(&state, dir.path(), "claude-launched-a");
        insert_live_claude_handle(
            &state,
            dir.path(),
            "claude-launched-a",
            Some(command_digest("claude")),
        );

        let metadata_root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let quota_file = metadata_root.join(CLAUDE_QUOTA_FILENAME);
        let future_reset = chrono::Utc::now().timestamp() + 3600;
        let payload = json!({
            "fiveHour": { "usedPercentage": 25.0, "resetsAt": future_reset }
        });

        // Change the configured claude-code command to B while session A is still running.
        let override_b = dir.path().join("bin").join("claude-b");
        set_claude_command_override(&state, &override_b.to_string_lossy());

        let slot = Arc::new(Mutex::new(None));
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                slot.clone(),
                "claude-launched-a",
                None,
                &payload,
                None
            )
            .await,
            StatusCode::CONFLICT
        );
        assert!(slot.lock().unwrap().is_none());
        assert!(!quota_file.exists());
        let (status, body) = post_refresh(refresh_router(state.clone(), slot.clone())).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["claude-code"], Value::Null);

        // Reset override back to "claude": a live session launched without a supported
        // command binding (None) is still rejected.
        set_claude_command_override(&state, "claude");
        write_claude_session(&state, dir.path(), "claude-unbound");
        insert_live_claude_handle(&state, dir.path(), "claude-unbound", None);
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                slot.clone(),
                "claude-unbound",
                None,
                &payload,
                None
            )
            .await,
            StatusCode::CONFLICT
        );
        assert!(slot.lock().unwrap().is_none());
        assert!(!quota_file.exists());

        // A closed/saved-only Claude session with no live SessionHandle is also rejected.
        write_claude_session(&state, dir.path(), "claude-closed");
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                slot.clone(),
                "claude-closed",
                None,
                &payload,
                None
            )
            .await,
            StatusCode::CONFLICT
        );
        assert!(slot.lock().unwrap().is_none());
        assert!(!quota_file.exists());

        // A retained ended SessionHandle in `state.sessions` (lifecycle dead/ended) is also rejected.
        write_claude_session(&state, dir.path(), "claude-ended-handle");
        insert_live_claude_handle(
            &state,
            dir.path(),
            "claude-ended-handle",
            Some(command_digest("claude")),
        );
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut("claude-ended-handle").unwrap();
            handle.info.lifecycle = "dead".into();
            handle.info.lifecycle_phase = "ended".into();
        }
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                slot.clone(),
                "claude-ended-handle",
                None,
                &payload,
                None
            )
            .await,
            StatusCode::CONFLICT
        );
        assert!(slot.lock().unwrap().is_none());
        assert!(!quota_file.exists());

        // A stale bearer token from an earlier runtime is rejected with 409 even if
        // the session has since resumed with a new command matching the current override.
        let resumed_id = format!("claude-resumed-{}", uuid::Uuid::new_v4());
        let override_c = dir.path().join("bin").join("claude-c");
        let override_c_str = override_c.to_string_lossy().to_string();
        set_claude_command_override(&state, &override_c_str);
        write_claude_session(&state, dir.path(), &resumed_id);
        insert_live_claude_handle(
            &state,
            dir.path(),
            &resumed_id,
            Some(command_digest(&override_c_str)),
        );
        crate::runtime::terminal_runtime::set_workflow_report_token(
            &resumed_id,
            "resumed-runtime-token".into(),
        );
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                slot.clone(),
                &resumed_id,
                Some("old-runtime-token"),
                &payload,
                None
            )
            .await,
            StatusCode::CONFLICT
        );
        assert!(slot.lock().unwrap().is_none());
        assert!(!quota_file.exists());

        // The current runtime's token is accepted and persisted.
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                slot.clone(),
                &resumed_id,
                Some("resumed-runtime-token"),
                &payload,
                None
            )
            .await,
            StatusCode::NO_CONTENT
        );
        assert!(slot.lock().unwrap().is_some());
        crate::runtime::terminal_runtime::clear_workflow_report_token(&resumed_id);
    }
}
