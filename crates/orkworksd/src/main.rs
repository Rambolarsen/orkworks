mod workspace_updates;
use axum::{
    extract::DefaultBodyLimit,
    routing::{delete, get, post, put},
    Router,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, RwLock as StdRwLock};
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tracing_subscriber::{fmt::MakeWriter, layer::SubscriberExt, util::SubscriberInitExt};

mod branch_documents;
mod branch_documents_store;
mod capacity_analysis;
mod capacity_state;
#[cfg(any(
    test,
    all(debug_assertions, target_os = "macos", target_arch = "aarch64")
))]
mod claude_diagnostics;
mod codex_session_store;
mod durable_file;
mod git;
mod git_changes;
mod git_changes_eol;
mod git_changes_fs;
mod harness;
mod harness_integration_application;
mod held_dir;
mod http;
mod image_context;
mod input_fence_metrics;
mod managed_worktree;
mod metadata;
mod migration;
mod next_prompt;
mod opencode_session_store;
mod peon;
mod peon_evaluation_capture;
mod plan_handoff;
mod privacy_authority;
mod probe_process;
#[cfg(windows)]
mod process_job;
mod procfs;
mod providers;
mod repository_identity;
mod resume_diagnostics;
mod runtime;
mod session_application;
mod session_archive;
mod session_location;
mod session_projection;
mod session_registry;
mod session_store;
mod session_types;
mod session_view;
mod startup_failure;
mod taskmaster;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "image_context/storage/windows/native.rs"]
mod windows_fs;
mod workflow_observations;
mod workspace_runtime;

use crate::harness::definition::{BuiltinDocument, EMBEDDED_BUILTINS};
use crate::harness::probe_cache::VersionProbeCache;
use crate::harness::registry::HarnessCatalog;
use crate::harness::store::{global_harnesses_path, HarnessStore};
use crate::http::harness_handlers::{
    create_harness, delete_harness, duplicate_harness, list_harnesses, remove_harness_profile,
    update_harness,
};
use crate::http::integration_handlers::{
    get_grouped_integration_status, get_integration_status, get_workspace_integrations,
    install_grouped_integration, install_integration, repair_grouped_integration,
    uninstall_grouped_integration, uninstall_integration,
};
use crate::http::provider_handlers::{
    discover_provider_models, get_applied_peon_provider, get_providers, set_provider_settings,
    test_and_apply_peon_provider, verify_ollama_settings, verify_peon_provider,
};
use crate::http::retention_handlers::set_retention;
use crate::http::session_handlers::{
    apply_debug_attention, attach_session_images, create_session, delete_session, forget_session,
    get_workspace_git_branches, remove_managed_worktree, report_attention_http,
    report_harness_session_envelope_with_headers, report_session_plan_path, resume_session,
    select_terminal_plan, session_action, set_active_harnesses, set_active_session, set_workspace,
};
use crate::http::taskmaster_handlers::{
    accept_recommendation, complete_recommendation, dismiss_recommendation, get_recommendation,
    list_recommendations, recommendation_inbox, report_completion_packet,
};
use crate::http::taskmaster_settings_handlers::{
    get_taskmaster_settings, post_taskmaster_knowledge, refresh_taskmaster_models,
    set_taskmaster_settings,
};
use crate::http::workflow_observation_handlers::report_workflow_observation;
use crate::runtime::peon_runtime::peon_loop;
use crate::runtime::retention::retention_cleanup_task;
use crate::runtime::terminal_http::{
    get_session_workflow_observations, get_summary_log, get_terminal_output,
    session_terminal_handler,
};
use crate::runtime::workspace_gc::gc_stale_workspaces_task;
use crate::session_types::{PeonDiagnostics, PeonSchedulerState, SessionInfo};

struct SessionHandle {
    info: SessionInfo,
    active_work_hook: bool,
    kill_tx: tokio::sync::watch::Sender<bool>,
    output_buffer: peon::RingBuffer,
    // Rolling raw PTY text for TUI apps that use cursor positioning instead of
    // newlines. Capacity detection strips it after all read chunks are joined,
    // so an ANSI escape split across chunks remains parseable.
    scan_buf: String,
    pending_work_signal: Option<runtime::session_runtime::PendingWorkSignal>,
    runtime: runtime::session_runtime::SessionRuntime,
    terminal_attached: bool,
    // Runtime-only ownership claim installed atomically before a resumed PTY starts.
    // It remains set for the live runtime and is cleared by terminal finalization.
    resume_in_progress: bool,
    capacity: capacity_state::CapacityState,
}

struct WorkspaceState {
    // The actual adoption identity is retained for privacy qualification;
    // directly constructed legacy fixtures do not have that authority.
    adopted_identity: Option<Arc<workspace_runtime::WorkspaceIdentity>>,
    evaluation_revocation: Option<taskmaster::publication_lifecycle::WorkspaceRevocation>,
    path: PathBuf,
    metadata: metadata::MetadataStore,
    workflow_observations: workflow_observations::WorkflowObservationStore,
    recommendation_store: taskmaster::store::RecommendationStore,
    lease: Option<Arc<workspace_runtime::WorkspaceLease>>,
}

/// A queued `InputLabel` refinement request: the input line Peon should turn
/// into a topic, tagged with the session's label epoch at the moment it was
/// queued. A harness-declared reset command bumps that epoch (ADR 0040), so a
/// refinement from the previous conversation can be recognized as stale. The
/// initial prompt marker prevents a late refinement of an inherited startup
/// prompt from restoring a label after the first real terminal prompt wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LabelHint {
    text: String,
    epoch: u64,
    from_initial_prompt: bool,
    context: Vec<String>,
}

struct PeonState {
    evaluation_capture: Arc<peon_evaluation_capture::CaptureOwner>,
    last_output: StdRwLock<HashMap<String, tokio::time::Instant>>,
    last_inference: StdRwLock<HashMap<String, String>>,
    in_flight: StdRwLock<HashSet<String>>,
    diagnostics: StdRwLock<HashMap<String, PeonDiagnosticEntry>>,
    label_hint: StdRwLock<HashMap<String, LabelHint>>,
    label_pending: StdRwLock<HashSet<String>>,
    // Per-session label generation. Incremented by a harness-declared label
    // reset; queued and in-flight label work carries the epoch it was created
    // under so a reset can invalidate it.
    label_epochs: StdRwLock<HashMap<String, u64>>,
    // Pending (not yet newline-terminated) terminal input line per session, used
    // to detect a descriptive label. Cleared on an attention-hook report, since
    // that signals a harness turn boundary — without it, isolated hotkey
    // keystrokes (e.g. single-key "accept" prompts) from unrelated turns would
    // otherwise glue together into one garbled label the next time a real line
    // is submitted.
    input_buf: StdRwLock<HashMap<String, String>>,
    // The harness's own logical cwd, when it reports one via its hook (issue
    // #241 / ADR 0032) — authoritative over the pid-probed/launch-time cwd
    // fallbacks. Currently only populated for Claude Code sessions.
    reported_cwd: StdRwLock<HashMap<String, String>>,
    config: peon::PeonConfig,
}

const MAX_PEON_DIAGNOSTIC_SESSIONS: usize = 1_024;

struct PeonDiagnosticEntry {
    snapshot: PeonDiagnostics,
    attempt_generation: u64,
    runtime_identity: Option<crate::runtime::session_runtime::RuntimeIdentity>,
    privacy_blocked_retry_after: Option<tokio::time::Instant>,
}

impl PeonDiagnosticEntry {
    fn new() -> Self {
        Self {
            snapshot: PeonDiagnostics {
                scheduler_state: PeonSchedulerState::Idle,
                reason: None,
                last_attempt_at: None,
                last_successful_inference_at: None,
                provider_id: None,
                provider_model: None,
                attempt_count: None,
                error_summary: None,
                observation_count: None,
            },
            attempt_generation: 0,
            runtime_identity: None,
            privacy_blocked_retry_after: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RetentionConfig {
    pub(crate) version: u8,
    pub(crate) auto_archive_after_days: u32,
    pub(crate) auto_archive_active_sessions: bool,
    pub(crate) delete_archived_after_days: u32,
    #[serde(skip)]
    pub(crate) applied: bool,
    #[serde(skip)]
    pub(crate) last_tick_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl Default for RetentionConfig {
    fn default() -> Self {
        Self {
            version: 2,
            auto_archive_after_days: 7,
            auto_archive_active_sessions: true,
            delete_archived_after_days: 30,
            applied: false,
            last_tick_at: None,
        }
    }
}

struct AppState {
    sessions: Mutex<session_registry::SessionRegistry>,
    // Coordinates complete session projections with workspace replacement.
    projection_lock: Mutex<()>,
    // Lock-free wait/hold timings for `projection_lock` (#1222).
    input_fence_metrics: input_fence_metrics::InputFenceMetrics,
    // Serializes prompt-authority transitions per AppState (lock order:
    // projection_lock -> prompt_transition_lock -> workspace -> sessions).
    prompt_transition_lock: Mutex<()>,
    updates: workspace_updates::UpdateHub,
    session_directory_state: Mutex<session_projection::SessionDirectoryState>,
    git_context_cache: Mutex<session_projection::GitContextCache>,
    // OS pid of each session's PTY child, captured at spawn. Used to probe
    // the process's live cwd (issue #241) instead of trusting the frozen
    // launch-time cwd forever.
    session_pids: Mutex<HashMap<String, u32>>,
    workspace: Mutex<Option<WorkspaceState>>,
    peon: PeonState,
    providers: providers::ProviderManager,
    harness_catalog: HarnessCatalog,
    harness_store: Arc<HarnessStore>,
    integration_probe_cache: VersionProbeCache,
    retention_config: tokio::sync::RwLock<RetentionConfig>,
    brain_analysis: taskmaster::brain_analysis::BrainAnalysisManager,
    bound_port: AtomicU16,
}

impl AppState {
    fn bump_harness_probe_generation(&self) {
        self.integration_probe_cache.bump_generation();
    }

    pub(crate) fn lock_projection_fence(
        &self,
        holder: input_fence_metrics::FenceHolder,
    ) -> input_fence_metrics::ProjectionFenceGuard<'_> {
        self.input_fence_metrics
            .lock(&self.projection_lock, holder)
            .expect("projection lock poisoned")
    }

    pub(crate) fn lock_projection_fence_result(
        &self,
        holder: input_fence_metrics::FenceHolder,
    ) -> Result<
        input_fence_metrics::ProjectionFenceGuard<'_>,
        std::sync::PoisonError<std::sync::MutexGuard<'_, ()>>,
    > {
        self.input_fence_metrics.lock(&self.projection_lock, holder)
    }

    pub(crate) fn try_lock_projection_fence(
        &self,
        holder: input_fence_metrics::FenceHolder,
    ) -> Result<
        input_fence_metrics::ProjectionFenceGuard<'_>,
        std::sync::TryLockError<std::sync::MutexGuard<'_, ()>>,
    > {
        self.input_fence_metrics
            .try_lock(&self.projection_lock, holder)
    }
}

fn main() {
    #[cfg(all(
        windows,
        target_arch = "x86_64",
        feature = "windows-brain-qualification"
    ))]
    if taskmaster::brain_analysis::run_packaged_child() {
        return;
    }
    if let Some(code) = run_workspace_storage_command() {
        std::process::exit(code);
    }
    if peon_evaluation_capture::export_worker::run_if_requested() {
        return;
    }
    #[cfg(all(target_os = "macos", feature = "pinned-git-scanner"))]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new(git::SCAN_ARGUMENT)) {
        std::process::exit(2);
    }
    #[cfg(not(all(target_os = "macos", feature = "pinned-git-scanner")))]
    if git::run_scan_worker() {
        return;
    }
    run_sidecar_runtime(run_sidecar());
    #[cfg(all(target_os = "macos", feature = "pinned-git-scanner", not(test)))]
    git::shutdown_scanner();
}

/// The owner's offline storage command. A build that cannot open a switched
/// workspace says so instead of starting a sidecar.
fn run_workspace_storage_command() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != "workspace-storage" {
        return None;
    }
    #[cfg(any(test, feature = "sqlite-activation"))]
    return Some(session_store::maintenance::run(args));
    #[cfg(not(any(test, feature = "sqlite-activation")))]
    {
        eprintln!("This build of OrkWorks cannot manage workspace storage.");
        Some(2)
    }
}

fn run_sidecar_runtime(main: impl std::future::Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("create sidecar runtime");
    runtime.block_on(main);
    // Probe owners have already drained within their budget. PTY readers and
    // child waiters may still be blocked; they must not delay process shutdown.
    runtime.shutdown_timeout(std::time::Duration::ZERO);
}

fn sidecar_log_writer(
    stdout: impl for<'a> MakeWriter<'a>,
    stderr: impl for<'a> MakeWriter<'a>,
) -> impl for<'a> MakeWriter<'a> {
    use tracing_subscriber::fmt::writer::MakeWriterExt;

    // Keep comparison traces out of stdout. ADR 0166 emits its own fixed records.
    stderr
        .with_filter(|meta| {
            meta.target() == session_application::harness_reporting::CLAUDE_JOBS_TARGET
        })
        .or_else(stdout)
}

async fn run_sidecar() {
    #[cfg(all(debug_assertions, target_os = "macos", target_arch = "aarch64"))]
    claude_diagnostics::start();
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "orkworksd=debug,tower_http=debug".into()),
        )
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(sidecar_log_writer(std::io::stdout, std::io::stderr)),
        )
        .init();

    let (harness_catalog, harness_store, providers) = {
        let builtins =
            Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).expect("embedded harnesses parse"));
        let harness_path = global_harnesses_path();
        let harness_store = Arc::new(HarnessStore::new(harness_path, builtins));
        let (loaded_harnesses, startup_error) = harness_store.load_for_startup();
        if startup_error.is_some() {
            tracing::warn!(
                "harness configuration could not be loaded; running with built-in harnesses \
                 only. Stored harness changes are ignored until the file is fixed or removed."
            );
        }
        if loaded_harnesses.migrated_from_v1 {
            tracing::info!("migrated legacy harness configuration to version 2");
        }
        let harness_catalog: HarnessCatalog = Arc::new(StdRwLock::new(loaded_harnesses.registry));
        let providers = providers::ProviderManager::new_with_catalog(harness_catalog.clone());
        (harness_catalog, harness_store, providers)
    };

    let state = Arc::new(AppState {
        sessions: Default::default(),
        projection_lock: Mutex::new(()),
        input_fence_metrics: Default::default(),
        prompt_transition_lock: Mutex::new(()),
        updates: Default::default(),
        session_directory_state: Default::default(),
        git_context_cache: Default::default(),
        session_pids: Mutex::new(HashMap::new()),
        workspace: Mutex::new(None),
        peon: PeonState {
            evaluation_capture: Default::default(),
            last_output: StdRwLock::new(HashMap::new()),
            last_inference: StdRwLock::new(HashMap::new()),
            in_flight: StdRwLock::new(HashSet::new()),
            label_hint: StdRwLock::new(HashMap::new()),
            label_pending: StdRwLock::new(HashSet::new()),
            label_epochs: StdRwLock::new(HashMap::new()),
            input_buf: StdRwLock::new(HashMap::new()),
            reported_cwd: StdRwLock::new(HashMap::new()),
            diagnostics: StdRwLock::new(HashMap::new()),
            config: peon::PeonConfig::from_env(),
        },
        providers,
        harness_catalog,
        harness_store,
        integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
        retention_config: tokio::sync::RwLock::new(RetentionConfig::default()),
        brain_analysis: taskmaster::brain_analysis::BrainAnalysisManager::new(),
        bound_port: AtomicU16::new(0),
    });

    // Start Peon background task
    if state.peon.config.enabled {
        let peon_state = state.clone();
        tokio::spawn(async move {
            peon_loop(peon_state).await;
        });
    }

    {
        let taskmaster_state = state.clone();
        tokio::spawn(async move {
            crate::taskmaster::evaluator::periodic_evaluation(taskmaster_state).await;
        });
    }

    // Start retention cleanup background task
    {
        let retention_state = state.clone();
        tokio::spawn(async move {
            retention_cleanup_task(retention_state).await;
        });
    }

    // One-shot cleanup of stale ~/.orkworks/workspaces/<hash>/ directories
    // (e.g. left behind by a removed git worktree). Independent of any
    // opened workspace, so it can run concurrently with startup.
    tokio::spawn(gc_stale_workspaces_task());

    let app = build_router_with_access(state.clone(), http::api_auth::ApiAccess::from_env());

    let addr = SocketAddr::from(([127, 0, 0, 1], 0));
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    let bound_addr = listener.local_addr().unwrap();
    state.bound_port.store(bound_addr.port(), Ordering::Relaxed);

    #[cfg(all(
        windows,
        target_arch = "x86_64",
        feature = "windows-brain-qualification"
    ))]
    println!("ORKWORKSD_SHUTDOWN=1\nORKWORKSD_PORT={}", bound_addr.port());
    #[cfg(not(all(
        windows,
        target_arch = "x86_64",
        feature = "windows-brain-qualification"
    )))]
    println!("ORKWORKSD_PORT={}", bound_addr.port());

    tracing::info!(addr = %bound_addr, "orkworksd listening");

    #[cfg(all(
        windows,
        target_arch = "x86_64",
        feature = "windows-brain-qualification"
    ))]
    http::brain_lifecycle_qualification::serve(listener, app).await;
    #[cfg(not(all(
        windows,
        target_arch = "x86_64",
        feature = "windows-brain-qualification"
    )))]
    tokio::select! {
        result = async { axum::serve(listener, app).await } => { result.unwrap(); }
        _ = sidecar_shutdown_signal() => {}
    }
    let _ = state.peon.evaluation_capture.revoke_all();
    let retiring_workspace = state.workspace.lock().ok().and_then(|mut ws| ws.take());
    if let Some(ws) = retiring_workspace {
        state
            .brain_analysis
            .cancel_and_drain(&ws.path, ws.workflow_observations.instance_id());
        drop(ws);
    }
    probe_process::shutdown().await;
}

async fn sidecar_shutdown_signal() {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("install termination signal");
        tokio::select! { _ = terminate.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn health_check() -> &'static str {
    "ok"
}

/// Single source of truth for the HTTP router. Both the runtime `main`
/// listener and the test fixtures build their `Router` through this so
/// route drift between production and tests is structurally impossible.
#[cfg(test)]
pub(crate) fn build_router(state: Arc<AppState>) -> Router {
    build_router_with_access(state, http::api_auth::ApiAccess::open_for_tests())
}

/// Builds the router behind the listener-wide access layer (ADR 0117).
/// Production always passes an enforcing [`http::api_auth::ApiAccess`].
pub(crate) fn build_router_with_access(
    state: Arc<AppState>,
    access: http::api_auth::ApiAccess,
) -> Router {
    // Only the desktop renderer's own origins may read responses. The access
    // layer below rejects other browser origins outright; this keeps their
    // preflights from being granted as well.
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin, _| {
            origin
                .to_str()
                .is_ok_and(|origin| http::api_auth::origin_allowed(Some(origin)))
        }))
        .allow_methods(Any)
        .allow_headers(Any);

    let hook_diagnostics = Arc::new(http::codex_diagnostics::Hub::default());
    let router = Router::new();
    #[cfg(any(test, all(debug_assertions, feature = "orklore-session-trial")))]
    let router = router.route("/orklore/session-trial", post(http::orklore_trial::start));
    #[cfg(all(
        windows,
        target_arch = "x86_64",
        feature = "windows-brain-qualification"
    ))]
    let router = router.merge(http::brain_lifecycle_qualification::routes());

    router
        .route("/health", get(health_check))
        .route(
            "/diagnostics/input-fence",
            get(http::input_fence_diagnostics_handlers::get_input_fence_diagnostics),
        )
        .merge(http::session_read_routes::routes())
        .route("/session-image-context", get(image_context::capabilities))
        .route("/providers", get(get_providers))
        .route("/settings/providers", post(set_provider_settings))
        .route(
            "/settings/providers/ollama/verify",
            post(verify_ollama_settings),
        )
        .route(
            "/settings/providers/:provider_id/models",
            post(discover_provider_models),
        )
        .route("/settings/peon/provider/verify", post(verify_peon_provider))
        .route(
            "/settings/peon/test-and-apply",
            post(test_and_apply_peon_provider),
        )
        .route("/settings/peon/applied", get(get_applied_peon_provider))
        .route(
            "/settings/taskmaster",
            get(get_taskmaster_settings).post(set_taskmaster_settings),
        )
        .route(
            "/settings/taskmaster/models",
            post(refresh_taskmaster_models),
        )
        .route(
            "/settings/taskmaster/knowledge",
            post(post_taskmaster_knowledge).layer(axum::extract::DefaultBodyLimit::max(
                taskmaster::knowledge::MAX_ACTIVATION_BYTES,
            )),
        )
        .route(
            "/settings/taskmaster/inference",
            get(http::inference_trust_handlers::get_inference_trust)
                .post(http::inference_trust_handlers::post_inference_trust),
        )
        .route(
            "/settings/privacy/authority",
            get(http::privacy_authority_handlers::get_authority)
                .post(http::privacy_authority_handlers::post_authority)
                .layer(axum::extract::DefaultBodyLimit::max(8 * 1024)),
        )
        .route(
            "/settings/privacy/peon-disclosure",
            get(http::privacy_authority_handlers::get_peon_disclosure),
        )
        .route(
            "/settings/privacy/peon-disclosure/review",
            post(http::privacy_authority_handlers::post_peon_disclosure_review)
                .layer(axum::extract::DefaultBodyLimit::max(8 * 1024)),
        )
        .route(
            "/settings/privacy/taskmaster-disclosure",
            get(http::privacy_authority_handlers::get_taskmaster_disclosure),
        )
        .route(
            "/settings/privacy/taskmaster-disclosure/review",
            post(http::privacy_authority_handlers::post_taskmaster_disclosure_review)
                .layer(axum::extract::DefaultBodyLimit::max(8 * 1024)),
        )
        .route(
            "/sessions/:id/codex-diagnostic-control",
            post(http::codex_diagnostics::control)
                .layer::<_, std::convert::Infallible>(axum::Extension(hook_diagnostics.clone()))
                .layer(DefaultBodyLimit::max(2048)),
        )
        .route(
            "/sessions/:id/codex-diagnostic-report",
            post(http::codex_diagnostics::report)
                .layer::<_, std::convert::Infallible>(axum::Extension(hook_diagnostics))
                .layer(DefaultBodyLimit::max(2048)),
        )
        .route(
            "/sessions/:id/peon-evaluation-capture",
            post(http::peon_capture_handlers::capture_control)
                .layer(axum::extract::DefaultBodyLimit::max(2048)),
        )
        .route("/workspace", post(set_workspace))
        .route("/workspace/git/branches", get(get_workspace_git_branches))
        .route("/workspace/active-session", post(set_active_session))
        .route("/workspace/active-harnesses", put(set_active_harnesses))
        .route(
            "/workspace/integrations/:harness_id/status",
            get(get_integration_status),
        )
        .route(
            "/workspace/integrations/:harness_id/install",
            post(install_integration),
        )
        .route(
            "/workspace/integrations/:harness_id/uninstall",
            post(uninstall_integration),
        )
        .route("/workspace/integrations", get(get_workspace_integrations))
        .route(
            "/workspace/integrations/:adapter_id/:target_id/status",
            get(get_grouped_integration_status),
        )
        .route(
            "/workspace/integrations/:adapter_id/:target_id/install",
            post(install_grouped_integration),
        )
        .route(
            "/workspace/integrations/:adapter_id/:target_id/repair",
            post(repair_grouped_integration),
        )
        .route(
            "/workspace/integrations/:adapter_id/:target_id/uninstall",
            post(uninstall_grouped_integration),
        )
        .route(
            "/sessions",
            post(create_session).layer(DefaultBodyLimit::max(image_context::BODY_LIMIT)),
        )
        .route(
            "/sessions/worktree-transfer",
            post(http::session_handlers::transfer_worktree).layer(DefaultBodyLimit::max(65536)),
        )
        .route(
            "/sessions/:id/images",
            post(attach_session_images).layer(DefaultBodyLimit::max(image_context::BODY_LIMIT)),
        )
        .route("/sessions/:id", delete(delete_session))
        .route("/sessions/:id/forget", delete(forget_session))
        .route(
            "/sessions/:id/title",
            post(http::session_title_handlers::session_title),
        )
        .route(
            "/sessions/:id/attention-override",
            post(http::session_attention_override_handlers::session_attention_override),
        )
        .route(
            "/sessions/:id/startup-diagnostics",
            get(http::startup_diagnostics_handlers::get_startup_diagnostics),
        )
        .route("/sessions/:id/state", post(session_action))
        .route(
            "/sessions/:id/managed-worktree/remove",
            post(remove_managed_worktree),
        )
        .route(
            "/sessions/:id/resume",
            post(resume_session).layer(DefaultBodyLimit::max(
                http::session_handlers::MAX_RESUME_ROUTE_BODY_BYTES,
            )),
        )
        .route(
            "/sessions/:id/harness-session",
            post(report_harness_session_envelope_with_headers),
        )
        .route(
            "/sessions/:id/attention",
            post(report_attention_http).layer(DefaultBodyLimit::max(
                http::session_handlers::MAX_ATTENTION_BODY_BYTES,
            )),
        )
        .route("/sessions/:id/plan-path", post(report_session_plan_path))
        .merge(
            Router::new()
                .route(
                    "/sessions/:id/rate-limits",
                    post(http::quota_handlers::report_claude_rate_limits),
                )
                .layer(DefaultBodyLimit::max(
                    http::quota_handlers::MAX_RATE_LIMITS_BODY_BYTES,
                )),
        )
        .route(
            "/sessions/:id/select-terminal-plan",
            post(select_terminal_plan),
        )
        .route("/sessions/:id/debug-injection", post(apply_debug_attention))
        .route(
            "/sessions/:id/git-change-bases",
            get(http::git_changes_handlers::get_bases),
        )
        .route(
            "/sessions/:id/git-changes",
            get(http::git_changes_handlers::get_changes),
        )
        .route(
            "/sessions/:id/git-changes/:snapshot/files/:file",
            get(http::git_changes_handlers::get_file),
        )
        .route(
            "/sessions/:id/plan-content",
            get(crate::http::branch_documents_handlers::content),
        )
        .route(
            "/sessions/:id/plan-document-reset",
            post(http::branch_documents_handlers::reset_invalid),
        )
        .route(
            "/sessions/:id/plan-document-latest",
            post(crate::http::branch_documents_handlers::use_latest),
        )
        .route(
            "/sessions/:id/request-plan-review",
            post(crate::http::branch_documents_handlers::review),
        )
        .route("/settings/retention", post(set_retention))
        .route(
            "/taskmaster/brain-analysis",
            get(http::brain_analysis_handlers::get_status)
                .post(http::brain_analysis_handlers::trigger),
        )
        .route(
            "/taskmaster/brain-analysis/focus",
            post(http::brain_analysis_handlers::focus).layer(DefaultBodyLimit::max(
                http::brain_analysis_handlers::MAX_FOCUS_BODY_BYTES,
            )),
        )
        .route(
            "/taskmaster/brain-analysis/cancel",
            post(http::brain_analysis_handlers::cancel),
        )
        .route(
            "/taskmaster/brain-retention-preview",
            post(http::brain_analysis_handlers::retention_preview).layer(DefaultBodyLimit::max(
                http::brain_analysis_handlers::MAX_RETENTION_PREVIEW_BODY_BYTES,
            )),
        )
        .route("/taskmaster/recommendations", get(list_recommendations))
        .route(
            "/taskmaster/recommendation-inbox/:view",
            get(recommendation_inbox),
        )
        .route("/taskmaster/recommendations/:id", get(get_recommendation))
        .route(
            "/taskmaster/recommendations/:id/dismiss",
            post(dismiss_recommendation),
        )
        .route(
            "/taskmaster/recommendations/:id/accept",
            post(accept_recommendation),
        )
        .route(
            "/taskmaster/recommendations/:id/complete",
            post(complete_recommendation).layer(DefaultBodyLimit::max(
                http::taskmaster_handlers::MAX_COMPLETE_BODY_BYTES,
            )),
        )
        .route(
            "/taskmaster/recommendations/:id/completion-packet",
            post(report_completion_packet).layer(DefaultBodyLimit::max(
                http::taskmaster_handlers::MAX_COMPLETION_PACKET_BODY_BYTES,
            )),
        )
        .route("/harnesses", get(list_harnesses).post(create_harness))
        .route(
            "/harnesses/usage/refresh",
            post(http::quota_handlers::refresh),
        )
        .route("/harnesses/:source_id/duplicate", post(duplicate_harness))
        .route(
            "/harnesses/:id/remove-profile",
            post(remove_harness_profile),
        )
        .route("/harnesses/:id", put(update_harness).delete(delete_harness))
        .route("/sessions/:id/terminal", get(session_terminal_handler))
        .route("/sessions/:id/terminal-output", get(get_terminal_output))
        .merge(http::session_metadata_handlers::routes())
        .route("/sessions/:id/summary-log", get(get_summary_log))
        .route(
            "/sessions/:id/workflow-observations",
            get(get_session_workflow_observations),
        )
        .merge(
            // Isolated so the 8 KiB body cap (ADR 0042) applies only to this
            // route, not the rest of the API.
            Router::new()
                .route(
                    "/sessions/:id/workflow-observations",
                    post(report_workflow_observation),
                )
                .layer(DefaultBodyLimit::max(
                    http::workflow_observation_handlers::MAX_WORKFLOW_OBSERVATION_BODY_BYTES,
                )),
        )
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            workspace_updates::invalidate_mutations,
        ))
        .layer(axum::middleware::from_fn_with_state(
            access,
            http::api_auth::require_api_access,
        ))
        .layer(cors)
        .with_state(state)
}

#[cfg(test)]
#[test]
fn session_metadata_serializes_connectivity_terminal_outcome_and_last_activity() {
    metadata::assert_session_metadata_serializes_connectivity_terminal_outcome_and_last_activity();
}

#[cfg(test)]
pub(crate) mod test_support {
    pub(crate) mod isolated_git_fixture;
    pub(crate) mod native_inference;
    pub(crate) mod open_plan_token;
    use super::*;

    /// A minimal `improve_workflow` recommendation whose evidence cites the
    /// given observation IDs, for tests that exercise the interaction
    /// between recommendations and workflow-observation retention.
    pub(crate) fn test_recommendation_with_evidence_ids(
        id: &str,
        observation_ids: Vec<String>,
        status: taskmaster::RecommendationStatus,
    ) -> taskmaster::Recommendation {
        let evidence: Vec<taskmaster::WorkflowObservationEvidence> = observation_ids
            .iter()
            .map(|observation_id| taskmaster::WorkflowObservationEvidence {
                observation_id: observation_id.clone(),
                sequence: 1,
                session_id: "session-a".into(),
                kind: crate::workflow_observations::ObservationKind::Obstacle,
                description: "A recurring obstacle".into(),
                evidence: "Test evidence".into(),
                problem_area: None,
                reported_impact: crate::workflow_observations::Impact::Medium,
                source: crate::workflow_observations::ObservationSource::Peon,
                confidence: 0.8,
                observed_at: "2026-09-27T00:00:00Z".into(),
            })
            .collect();
        taskmaster::Recommendation {
            assessment: None,
            id: id.into(),
            workspace_id: "workspace-1".into(),
            chain_id: id.into(),
            chain_depth: 0,
            recommendation_type: taskmaster::RecommendationType::ImproveWorkflow,
            status,
            priority: crate::workflow_observations::Impact::Medium,
            title: "Improve workflow".into(),
            summary: "Make the obstacle easier to avoid".into(),
            reason: vec!["It recurred".into()],
            evidence,
            repository_evidence: vec![],
            knowledge_evidence: vec![],
            source_session_ids: vec!["session-a".into()],
            target_session_id: None,
            suggested_harness_id: None,
            suggested_model: None,
            suggested_working_directory: None,
            suggested_prompt: None,
            confidence: taskmaster::RecommendationConfidence::Medium,
            requires_approval: false,
            dedupe_key: format!("improve_workflow:v1:test:{id}"),
            created_at: "2026-09-27T00:00:00Z".into(),
            updated_at: "2026-09-27T00:00:00Z".into(),
            expires_at: None,
            workflow_improvement: taskmaster::WorkflowImprovement {
                proposed_improvement: "Remove the obstacle".into(),
                target_surface: taskmaster::TargetSurface::Tooling,
                observation_ids,
                recurrence_count: 1,
                affected_session_ids: vec!["session-a".into()],
                impact: crate::workflow_observations::Impact::Medium,
                expected_benefit: "Less repeated failure".into(),
                supersedes_recommendation_id: None,
                dismissal_watermark: None,
            },
            completion_packet: None,
            audit: None,
            rollup_member_ids: Vec::new(),
            rollup_member_dedupe_keys: Vec::new(),
            rollup_generation: None,
            rolled_up_by: None,
            proposed_change: None,
            brain_analysis: None,
        }
    }
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_HARNESS_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn test_harness_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "orkworksd-test-harnesses-{}-{}.json",
            std::process::id(),
            TEST_HARNESS_COUNTER.fetch_add(1, Ordering::Relaxed),
        ))
    }

    pub(crate) fn test_harness_components() -> (HarnessCatalog, Arc<HarnessStore>) {
        test_harness_components_at(test_harness_path())
    }

    fn test_harness_components_at(path: PathBuf) -> (HarnessCatalog, Arc<HarnessStore>) {
        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let store = Arc::new(HarnessStore::new(path, builtins));
        let registry = store.load().unwrap().registry;
        let catalog = Arc::new(StdRwLock::new(registry));
        (catalog, store)
    }
    use crate::session_types::MemoryState;
    use crate::session_view::{connectivity_for_status, terminal_outcome_for_status};
    use std::sync::{Mutex as StdMutex, MutexGuard, OnceLock};

    pub(crate) struct FakeHome {
        previous: Option<std::ffi::OsString>,
        _lock: MutexGuard<'static, ()>,
    }

    impl FakeHome {
        pub(crate) fn set(home: &std::path::Path) -> Self {
            static HOME_LOCK: OnceLock<StdMutex<()>> = OnceLock::new();
            let lock = HOME_LOCK.get_or_init(|| StdMutex::new(()));
            let _lock = lock.lock().unwrap();
            let previous = std::env::var_os("HOME");
            std::env::set_var("HOME", home);
            Self { previous, _lock }
        }
    }

    impl Drop for FakeHome {
        fn drop(&mut self) {
            match self.previous.take() {
                Some(value) => std::env::set_var("HOME", value),
                None => std::env::remove_var("HOME"),
            }
        }
    }

    pub(crate) struct FakePath {
        previous: Option<std::ffi::OsString>,
        _lock: MutexGuard<'static, ()>,
    }

    impl FakePath {
        /// Prepends `dir` to the real `PATH`, so a test can plant a fake
        /// executable that resolves first without stripping real system
        /// binaries other concurrently-running tests may need.
        pub(crate) fn prepend(dir: &std::path::Path) -> Self {
            static PATH_LOCK: OnceLock<StdMutex<()>> = OnceLock::new();
            let lock = PATH_LOCK.get_or_init(|| StdMutex::new(()));
            let _lock = lock.lock().unwrap();
            let previous = std::env::var_os("PATH");
            let mut dirs = vec![dir.to_path_buf()];
            if let Some(existing) = &previous {
                dirs.extend(std::env::split_paths(existing));
            }
            let joined =
                std::env::join_paths(dirs).expect("test PATH directories must be joinable");
            std::env::set_var("PATH", joined);
            Self { previous, _lock }
        }
    }

    impl Drop for FakePath {
        fn drop(&mut self) {
            match self.previous.take() {
                Some(value) => std::env::set_var("PATH", value),
                None => std::env::remove_var("PATH"),
            }
        }
    }

    #[cfg(unix)]
    pub(crate) fn make_test_executable(path: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(not(unix))]
    pub(crate) fn make_test_executable(_path: &std::path::Path) {}

    #[cfg(unix)]
    pub(crate) fn write_test_executable(path: &std::path::Path, script: &str) {
        // Keep the writer out of the test runner. A parallel fork can retain
        // its writable descriptor and cause ETXTBSY when the script executes.
        let setup = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                r#"umask 077; printf '%s' "$2" > "$1" && /bin/chmod 700 "$1""#,
                "fixture-setup",
            ])
            .arg(path)
            .arg(script)
            .status()
            .expect("run the test executable setup shell");
        assert!(
            setup.success(),
            "fixture executable setup failed for {}: {setup}",
            path.display()
        );
    }

    pub(crate) fn with_fake_home<T>(home: &std::path::Path, f: impl FnOnce() -> T) -> T {
        let _home = FakeHome::set(home);
        f()
    }

    pub(crate) fn test_app_state_with_workspace(path: &std::path::Path) -> Arc<AppState> {
        test_app_state_with_workspace_and_harness_path(path, test_harness_path())
    }

    pub(crate) fn test_app_state_with_workspace_and_harness_path(
        path: &std::path::Path,
        harness_path: PathBuf,
    ) -> Arc<AppState> {
        let metadata_root = path.join(".orkworks-test");
        let (harness_catalog, harness_store) = test_harness_components_at(harness_path);
        Arc::new(AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: path.to_path_buf(),
                metadata: metadata::MetadataStore::new(&metadata_root),
                workflow_observations: workflow_observations::WorkflowObservationStore::open(
                    metadata_root.clone(),
                )
                .expect("open workflow observation store"),
                recommendation_store: taskmaster::store::RecommendationStore::open(
                    metadata_root.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: PeonState {
                evaluation_capture: Default::default(),
                last_output: StdRwLock::new(HashMap::new()),
                last_inference: StdRwLock::new(HashMap::new()),
                in_flight: StdRwLock::new(HashSet::new()),
                label_hint: StdRwLock::new(HashMap::new()),
                label_pending: StdRwLock::new(HashSet::new()),
                label_epochs: StdRwLock::new(HashMap::new()),
                input_buf: StdRwLock::new(HashMap::new()),
                reported_cwd: StdRwLock::new(HashMap::new()),
                diagnostics: StdRwLock::new(HashMap::new()),
                config: peon::PeonConfig::from_env(),
            },
            harness_catalog: harness_catalog.clone(),
            harness_store,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(RetentionConfig::default()),
            brain_analysis: taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::new_with_catalog(harness_catalog),
        })
    }

    /// Replaces the active workspace with a fresh one rooted at `path`,
    /// simulating a mid-request workspace switch. `WorkspaceState` is
    /// private to this module, so tests elsewhere in the crate that need to
    /// exercise a workspace change (rather than just clearing it, which
    /// `*state.workspace.lock().unwrap() = None` already handles inline)
    /// go through this helper instead of constructing one directly.
    pub(crate) fn swap_workspace(state: &AppState, path: &std::path::Path) {
        let metadata_root = path.join(".orkworks-test");
        *state.workspace.lock().unwrap() = Some(WorkspaceState {
            adopted_identity: None,
            evaluation_revocation: None,
            path: path.to_path_buf(),
            metadata: metadata::MetadataStore::new(&metadata_root),
            workflow_observations: workflow_observations::WorkflowObservationStore::open(
                metadata_root.clone(),
            )
            .expect("open workflow observation store"),
            recommendation_store: taskmaster::store::RecommendationStore::open(
                metadata_root.clone(),
            )
            .expect("open recommendation store"),
            lease: None,
        });
        state.bump_harness_probe_generation();
    }

    /// Invalidate a SQL fixture's application generation without a legacy open.
    /// Retain its original recommendation owner: this creates no replacement
    /// file/cleanup authority and leaves the production constructor gate intact.
    pub(crate) fn replace_sql_workspace_context(state: &AppState, path: &std::path::Path) {
        let mut guard = state.workspace.lock().unwrap();
        let workspace = guard.as_mut().expect("SQL fixture has a workspace");
        assert_eq!(workspace.path, path);
        workspace.metadata = metadata::MetadataStore::new(&workspace.metadata.root_path());
        workspace.lease = None;
        workspace.evaluation_revocation = None;
        drop(guard);
        state.bump_harness_probe_generation();
    }

    pub(crate) fn test_session_info(
        id: impl Into<String>,
        label: impl Into<String>,
        cwd: impl Into<String>,
        status: impl Into<String>,
        created_at: impl Into<String>,
    ) -> SessionInfo {
        let status = status.into();
        let connectivity = Some(connectivity_for_status(&status).to_string());
        let terminal_outcome = terminal_outcome_for_status(&status);
        let created_at = created_at.into();

        SessionInfo {
            worktree_binding: None,
            git_context_source: None,
            organization: Default::default(),
            provenance: Default::default(),
            id: id.into(),
            label: label.into(),
            harness_id: None,
            model_provider_id: None,
            model_id: None,
            harness: None,
            model: None,
            work_phase: "unknown".into(),
            lifecycle_phase: "active".into(),
            lifecycle: "alive".into(),
            attention: None,
            status,
            connectivity,
            terminal_outcome,
            startup_failure: None,
            cwd: cwd.into(),
            created_at: created_at.clone(),
            last_activity_at: Some(created_at),
            last_output_at: None,
            final_observed_status: None,
            observed_status: None,
            summary: None,
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            at_usage_limit: None,
            capacity_check_pending: None,
            usage_limit_reset_hint: None,
            usage_limit_inherited: None,
            usage_limit_latched_at: None,
            usage_limit_evidence: None,
            attention_reason: None,
            metadata_source: None,
            metadata_confidence: None,
            repo_root: None,
            branch: None,
            dirty: None,
            changed_files: None,
            line_changes: None,
            is_worktree: None,
            conflict_warning: None,
            recommendation: None,
            peon_last_inference: None,
            prompt_suggestion: None,
            peon_diagnostics: None,
            next_prompt_enabled: None,
            provider: None,
            provider_model: None,
            provider_state: None,
            memory_state: MemoryState::Live,
            resume_strategy: harness::ResumeStrategy::None,
            resume: None,
            resume_options: vec![],
            resumed_from: None,
            continuation_lineage: None,
            has_openable_plan: None,
            plan_documents: None,
            auto_archive_warning: None,
        }
    }

    pub(crate) fn test_session_metadata(
        id: impl Into<String>,
        label: impl Into<String>,
        workspace: impl Into<String>,
        status: impl Into<String>,
        created_at: impl Into<String>,
        last_activity: impl Into<String>,
    ) -> metadata::SessionMetadata {
        metadata::SessionMetadata {
            worktree_binding: None,
            provenance: Default::default(),
            id: id.into(),
            label: label.into(),
            label_source: metadata::LabelSource::Legacy,
            label_from_initial_prompt: false,
            label_context_refined: false,
            workspace: workspace.into(),
            task: String::new(),
            harness: String::new(),
            model: String::new(),
            cwd: "/tmp".into(),
            status: status.into(),
            work_phase: "unknown".into(),
            lifecycle_phase: "ended".into(),
            lifecycle: "dead".into(),
            attention: None,
            plan_path: None,
            connectivity: "offline".into(),
            terminal_outcome: Some("ended".into()),
            startup_failure: None,
            pending_terminal_status: None,
            observed_status: None,
            ending_observed_status_snapshot: None,
            final_observed_status_snapshot: Some(metadata::ObservedStatusSnapshotMetadata {
                attention_origin: None,
                value: None,
                source: "recovery".into(),
                confidence: None,
                observed_at: None,
            }),
            summary: None,
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            peon_last_inference: None,
            provider_id: None,
            provider_label: None,
            provider_model: None,
            provider_state: None,
            created_at: created_at.into(),
            last_activity: last_activity.into(),
            last_output_at: None,
            metadata_source: "process".into(),
            metadata_confidence: 1.0,
            repo_root: None,
            branch: None,
            dirty: None,
            changed_files: None,
            is_worktree: None,
            resume: None,
            resume_options: vec![],
            harness_session_id_source: None,
            harness_session_id_confidence: None,
            harness_session_id_captured_at: None,
            resumed_from: None,
            continuation_lineage: None,
            last_user_input: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;

    #[test]
    fn sidecar_runtime_shutdown_does_not_wait_for_started_blocking_tasks() {
        const FIXTURE: &str = "ORKWORKS_RUNTIME_SHUTDOWN_FIXTURE";
        if std::env::var_os(FIXTURE).is_some() {
            let (hold, blocked) = std::sync::mpsc::channel::<()>();
            run_sidecar_runtime(async {
                let (started, ready) = tokio::sync::oneshot::channel();
                // PTY readers/child waiters use the same uncancellable blocking
                // pool. Keep one real task blocked across sidecar shutdown.
                tokio::task::spawn_blocking(move || {
                    let _ = started.send(());
                    let _ = blocked.recv();
                });
                ready.await.unwrap();
                probe_process::shutdown().await;
            });
            drop(hold);
            return;
        }
        let mut fixture = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::sidecar_runtime_shutdown_does_not_wait_for_started_blocking_tasks",
            ])
            .env(FIXTURE, "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            if let Some(status) = fixture.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            if std::time::Instant::now() >= deadline {
                fixture.kill().unwrap();
                fixture.wait().unwrap();
                panic!("sidecar runtime shutdown waited on a started blocking task");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn test_router(state: Arc<AppState>) -> Router {
        // The shared builder is the production router; the test fixture
        // delegates to it so route-registration drift is impossible.
        build_router(state)
    }

    async fn test_server_base_url(state: Arc<AppState>) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let app = test_router(state);
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{}", addr), server)
    }

    #[tokio::test]
    async fn session_routes_remain_registered_with_current_methods_and_paths() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let (base_url, server) = test_server_base_url(state).await;
        let client = reqwest::Client::new();

        let cases = [
            (reqwest::Method::GET, format!("{}/workspace", base_url)),
            (
                reqwest::Method::GET,
                format!("{}/workspace/active-session", base_url),
            ),
            (
                reqwest::Method::GET,
                format!("{}/workspace/active-harnesses", base_url),
            ),
            (reqwest::Method::PUT, format!("{}/sessions", base_url)),
            (
                reqwest::Method::GET,
                format!("{}/sessions/test-id/forget", base_url),
            ),
            (
                reqwest::Method::GET,
                format!("{}/sessions/test-id/resume", base_url),
            ),
            (
                reqwest::Method::GET,
                format!("{}/sessions/test-id/harness-session", base_url),
            ),
            (
                reqwest::Method::POST,
                format!("{}/sessions/test-id", base_url),
            ),
            // Pins the fix that wired `/sessions/:id/plan-path` through the
            // shared `build_router` so production and tests cannot drift.
            (
                reqwest::Method::GET,
                format!("{}/sessions/test-id/plan-path", base_url),
            ),
        ];

        for (method, url) in cases {
            let response = client.request(method, url).send().await.unwrap();
            assert_eq!(response.status(), reqwest::StatusCode::METHOD_NOT_ALLOWED);
        }

        server.abort();
        let _ = server.await;
    }

    #[tokio::test]
    async fn peon_provider_routes_expose_staged_api_and_remove_legacy_model_listing() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let (base_url, server) = test_server_base_url(state).await;
        let client = reqwest::Client::new();

        let applied = client
            .get(format!("{base_url}/settings/peon/applied"))
            .send()
            .await
            .unwrap();
        assert_eq!(applied.status(), reqwest::StatusCode::OK);
        let applied_body: serde_json::Value = applied.json().await.unwrap();
        assert_eq!(applied_body["provider"], serde_json::Value::Null);
        assert_eq!(applied_body["connectionRevision"], 0);

        let legacy_models = client
            .get(format!("{base_url}/providers/ollama/models"))
            .send()
            .await
            .unwrap();
        assert_eq!(legacy_models.status(), reqwest::StatusCode::NOT_FOUND);

        let apply = client
            .post(format!("{base_url}/settings/peon/test-and-apply"))
            .json(&serde_json::json!({
                "selection": {
                    "provider": "ollama",
                    "model": "manual-model"
                },
                "generation": 1
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(apply.status(), reqwest::StatusCode::CONFLICT);
        let apply_body: serde_json::Value = apply.json().await.unwrap();
        assert_eq!(apply_body["error"]["code"], "verification_required");

        let malformed_verify = client
            .post(format!("{base_url}/settings/peon/provider/verify"))
            .header("content-type", "application/json")
            .body("not-json")
            .send()
            .await
            .unwrap();
        assert_eq!(malformed_verify.status(), reqwest::StatusCode::BAD_REQUEST);
        let verify_body: serde_json::Value = malformed_verify.json().await.unwrap();
        assert_eq!(verify_body["error"]["code"], "malformed");

        server.abort();
        let _ = server.await;
    }

    #[tokio::test]
    async fn peon_provider_routes_verify_apply_and_serialize_applied_state() {
        use std::io::{BufRead as _, Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                // Read all of it: closing a socket with unread data resets the
                // connection on Windows, and the client may lose the answer.
                let mut reader = std::io::BufReader::new(&stream);
                let mut request = String::new();
                while !request.ends_with("\r\n\r\n") {
                    assert_ne!(reader.read_line(&mut request).unwrap(), 0);
                }
                let length = request
                    .to_ascii_lowercase()
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:")?.trim().parse().ok())
                    .unwrap_or(0);
                reader.read_exact(&mut vec![0; length]).unwrap();
                let body = if request.starts_with("GET /api/tags") {
                    r#"{"models":[{"name":"manual-model"}]}"#
                } else {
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

        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let (base_url, app_server) = test_server_base_url(state).await;
        let client = reqwest::Client::new();
        let ollama_url = format!("http://{address}/");

        let verify = client
            .post(format!("{base_url}/settings/peon/provider/verify"))
            .json(&serde_json::json!({
                "provider": "ollama",
                "ollamaBaseUrl": ollama_url,
                "generation": 1
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(verify.status(), reqwest::StatusCode::OK);
        let verify_body: serde_json::Value = verify.json().await.unwrap();
        assert_eq!(verify_body["ok"], true);
        assert_eq!(verify_body["provider"], "ollama");
        assert_eq!(verify_body["capabilities"]["connectivity"], true);
        assert_eq!(verify_body["capabilities"]["modelDiscovery"], true);
        assert_eq!(verify_body["capabilities"]["providerDefault"], false);
        assert_eq!(verify_body["capabilities"]["testInference"], true);
        assert_eq!(verify_body["models"], serde_json::json!(["manual-model"]));
        assert_eq!(verify_body["ollamaBaseUrl"], format!("http://{address}"));
        assert_eq!(verify_body["generation"], 1);

        let apply = client
            .post(format!("{base_url}/settings/peon/test-and-apply"))
            .json(&serde_json::json!({
                "selection": {
                    "provider": "ollama",
                    "model": "manual-model",
                    "ollamaBaseUrl": ollama_url
                },
                "generation": 1
            }))
            .send()
            .await
            .unwrap();
        let apply_status = apply.status();
        let apply_body: serde_json::Value = apply.json().await.unwrap();
        assert_eq!(apply_status, reqwest::StatusCode::OK, "{apply_body}");
        assert_eq!(apply_body["provider"], "ollama");
        assert_eq!(apply_body["model"], "manual-model");
        assert_eq!(apply_body["ollamaBaseUrl"], format!("http://{address}"));
        assert_eq!(apply_body["connectionRevision"], 1);
        assert!(apply_body["appliedAt"].as_str().is_some());

        let applied = client
            .get(format!("{base_url}/settings/peon/applied"))
            .send()
            .await
            .unwrap();
        assert_eq!(applied.status(), reqwest::StatusCode::OK);
        let applied_body: serde_json::Value = applied.json().await.unwrap();
        assert_eq!(applied_body, apply_body);

        server.join().unwrap();
        app_server.abort();
        let _ = app_server.await;
    }

    #[tokio::test]
    async fn summary_log_route_is_registered() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let (base_url, server) = test_server_base_url(state).await;

        let response = reqwest::get(format!("{}/sessions/missing-session/summary-log", base_url))
            .await
            .unwrap();

        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert_eq!(
            response.json::<serde_json::Value>().await.unwrap(),
            serde_json::json!({ "entries": [] })
        );

        server.abort();
        let _ = server.await;
    }

    #[tokio::test]
    async fn deleting_a_harness_distinguishes_unknown_id_from_builtin() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let (base_url, server) = test_server_base_url(state).await;
        let client = reqwest::Client::new();
        let revision = serde_json::json!({"expectedRevision": null});

        let missing = client
            .delete(format!("{}/harnesses/not-a-real-harness", base_url))
            .json(&revision)
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), reqwest::StatusCode::NOT_FOUND);

        let builtin = client
            .delete(format!("{}/harnesses/codex", base_url))
            .json(&revision)
            .send()
            .await
            .unwrap();
        assert_eq!(builtin.status(), reqwest::StatusCode::CONFLICT);

        server.abort();
        let _ = server.await;
    }

    #[test]
    fn session_registry_create_and_list() {
        let state = Arc::new(AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(None),
            peon: PeonState {
                evaluation_capture: Default::default(),
                last_output: StdRwLock::new(HashMap::new()),
                last_inference: StdRwLock::new(HashMap::new()),
                in_flight: StdRwLock::new(HashSet::new()),
                label_hint: StdRwLock::new(HashMap::new()),
                label_pending: StdRwLock::new(HashSet::new()),
                label_epochs: StdRwLock::new(HashMap::new()),
                input_buf: StdRwLock::new(HashMap::new()),
                reported_cwd: StdRwLock::new(HashMap::new()),
                diagnostics: StdRwLock::new(HashMap::new()),
                config: peon::PeonConfig::from_env(),
            },
            harness_catalog: test_harness_components().0,
            harness_store: test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(RetentionConfig::default()),
            brain_analysis: taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::new(),
        });

        assert!(state.sessions.lock().unwrap().is_empty());

        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let id = "test-1".to_string();
        let info = test_session_info(id.clone(), "Test", "/tmp", "creating", "now");

        state.sessions.lock().unwrap().insert(
            id,
            SessionHandle {
                info: info.clone(),
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(sessions.len(), 1);
        let stored = sessions.get("test-1").unwrap();
        assert_eq!(stored.info.label, "Test");
        assert_eq!(stored.info.status, "creating");
    }

    #[test]
    fn kill_signal_detected_by_subscriber() {
        let (kill_tx, _rx) = tokio::sync::watch::channel(false);

        let _ = kill_tx.send(true);

        // subscribe after send — should see current value as true
        let rx = kill_tx.subscribe();
        assert!(*rx.borrow());
    }

    #[test]
    fn kill_signal_not_seen_when_false() {
        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        drop(kill_rx);

        let rx = kill_tx.subscribe();
        assert!(!*rx.borrow());
    }
}
