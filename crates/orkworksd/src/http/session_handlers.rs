use crate::http::session_read_protocol::{ClientSessionReadCapability, StorageFormatVersion};
use crate::runtime::prompt_authority::ClaudePrompt;
use crate::session_application::saved_record::{ReadFailure, SavedRecord};
#[cfg(test)]
use crate::session_application::try_install_claimed_resume_handle;
#[cfg(test)]
use crate::session_application::{resolve_session_launch, CreateSessionCommand};
use crate::session_application::{DebugAttentionSignal, SessionApplication, SessionError};
#[cfg(test)]
use crate::session_projection::enrich_sessions_with_git_context as project_git_context;
use crate::session_projection::SessionProjection;
#[cfg(test)]
use crate::session_types::{PeonDiagnostics, SessionInfo};
#[cfg(test)]
use crate::workspace_runtime::{fixture_workspace_metadata_dir, WorkspaceLease};
#[cfg(test)]
use crate::{git, peon, SessionHandle, WorkspaceState};
use crate::{harness, metadata, AppState};
use crate::{workspace_runtime::WorkspaceIdentity, workspace_updates::MutationImpact};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Deserialize)]
pub(crate) struct WorkspaceRequest {
    pub(crate) path: String,
    #[serde(rename = "workspaceIdentity")]
    pub(crate) workspace_identity: String,
}

#[derive(Deserialize)]
pub(crate) struct ActiveSessionRequest {
    #[serde(rename = "sessionId")]
    pub(crate) session_id: String,
}

#[derive(Deserialize)]
pub(crate) struct ActiveHarnessesRequest {
    #[serde(rename = "activeHarnessIds", default)]
    pub(crate) active_harness_ids: Vec<String>,
    #[serde(rename = "expectedActiveHarnessRevision")]
    pub(crate) expected_active_harness_revision: u64,
}

pub(crate) use crate::session_application::harness_reporting::HarnessSessionReportRequest;

#[derive(Deserialize)]
pub(crate) struct HarnessSessionReportEnvelope {
    #[serde(default, rename = "claudePromptDigest")]
    claude_prompt_digest: Option<String>,
    #[serde(default, rename = "claudeJobs")]
    claude_jobs: Option<crate::runtime::prompt_authority::ClaudeJobs>,
    #[serde(flatten)]
    report: HarnessSessionReportRequest,
    #[serde(default)]
    cwd: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct AttentionReportRequest {
    pub(crate) status: String,
    #[serde(default)]
    pub(crate) message: Option<String>,
    #[serde(rename = "planPath", default)]
    pub(crate) plan_path: metadata::PlanPathUpdate,
    #[serde(rename = "observedAt", default)]
    pub(crate) observed_at: Option<String>,
    /// The harness's own logical working directory, when it reports one
    /// (currently Claude Code only, forwarded from its hook JSON payload).
    /// Authoritative over the pid-probed/launch-time cwd fallbacks — see
    /// ADR 0032.
    #[serde(default)]
    pub(crate) cwd: Option<String>,
    #[serde(default)]
    pub(crate) source: Option<String>,
    #[serde(default)]
    pub(crate) event: Option<String>,
    #[serde(rename = "hookFingerprint", default)]
    pub(crate) hook_fingerprint: Option<String>,
}

pub(crate) const MAX_RESUME_BODY_BYTES: usize = 1024;
pub(crate) const MAX_RESUME_ROUTE_BODY_BYTES: usize = 4 * 1024;
pub(crate) const MAX_ATTENTION_BODY_BYTES: usize = 64 * 1024;

#[derive(Deserialize)]
struct RawAttentionRouteRequest {
    #[serde(default, rename = "claudePromptDigest")]
    claude_prompt_digest: Option<String>,
    status: String,
    #[serde(default)]
    message: Option<String>,
    #[serde(rename = "planPath", default)]
    plan_path: metadata::PlanPathUpdate,
    #[serde(rename = "observedAt", default)]
    observed_at: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    event: Option<String>,
    #[serde(rename = "hookFingerprint", default)]
    hook_fingerprint: Option<String>,
    #[serde(rename = "notificationType", default)]
    notification_type: Option<String>,
    #[serde(rename = "harnessSessionId", default)]
    harness_session_id: Option<String>,
    #[serde(rename = "promptHookGeneration", default)]
    prompt_hook_generation: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct PlanPathReportRequest {
    #[serde(rename = "planPath")]
    pub(crate) plan_path: String,
}

#[derive(Deserialize)]
pub(crate) struct TerminalPlanSelectionRequest {
    #[serde(rename = "printedPath")]
    pub(crate) printed_path: String,
}

#[derive(Deserialize)]
pub(crate) struct DebugAttentionRequest {
    pub(crate) attention: String,
    #[serde(default)]
    pub(crate) message: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct WorkspaceResponse {
    pub(crate) path: String,
    #[serde(rename = "workspaceIdentity")]
    pub(crate) workspace_identity: String,
    pub(crate) repo_root: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) dirty: Option<bool>,
    #[serde(rename = "lastActiveSessionId")]
    pub(crate) last_active_session_id: Option<String>,
    #[serde(rename = "activeHarnessIds", skip_serializing_if = "Vec::is_empty")]
    pub(crate) active_harness_ids: Vec<String>,
    #[serde(rename = "activeHarnessRevision")]
    pub(crate) active_harness_revision: u64,
    /// Which session reads this workspace answers.
    #[serde(rename = "sessionReadProtocol")]
    pub(crate) session_read_protocol: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) integration_cleanup:
        Option<crate::harness_integration_application::IntegrationCleanupResponse>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActiveHarnessesResponse {
    pub(crate) active_harness_ids: Vec<String>,
    pub(crate) active_harness_revision: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ActiveHarnessesConflictResponse {
    error: &'static str,
    diagnostics: Vec<harness::definition::HarnessDiagnostic>,
    active_harness_revision: u64,
}

pub(crate) fn authorize_plan_request(headers: &HeaderMap) -> Result<(), axum::http::StatusCode> {
    let Ok(token) = std::env::var("ORKWORKS_OPEN_PLAN_TOKEN") else {
        return Err(axum::http::StatusCode::SERVICE_UNAVAILABLE);
    };
    if token.is_empty() {
        return Err(axum::http::StatusCode::SERVICE_UNAVAILABLE);
    }
    (Some(token.as_str())
        == headers
            .get("x-orkworks-open-plan-token")
            .and_then(|value| value.to_str().ok()))
    .then_some(())
    .ok_or(axum::http::StatusCode::UNAUTHORIZED)
}

pub(crate) async fn report_session_plan_path(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<PlanPathReportRequest>,
) -> impl IntoResponse {
    let result = tokio::task::spawn_blocking(move || {
        SessionApplication::new(state).report_plan_path(&id, &req.plan_path)
    })
    .await;
    match result {
        Ok(Ok(())) => axum::http::StatusCode::NO_CONTENT.into_response(),
        Ok(Err(error)) => application_error_response(error),
        Err(error) => {
            tracing::error!(error = %error, "plan path metadata task failed");
            axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub(crate) async fn set_workspace(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<WorkspaceRequest>,
) -> Response {
    let capability = match ClientSessionReadCapability::parse_headers(&headers) {
        Ok(capability) => capability,
        Err(error) => return error.into_response(),
    };
    set_workspace_inner(
        state,
        req,
        capability,
        || {},
        #[cfg(test)]
        None,
    )
    .await
}

#[cfg(test)]
async fn set_workspace_in_fixture_root(
    State(state): State<Arc<AppState>>,
    Json(req): Json<WorkspaceRequest>,
    fixture_storage_root: &std::path::Path,
) -> Response {
    let capability = ClientSessionReadCapability::V2Only;
    set_workspace_as(state, req, capability, fixture_storage_root).await
}

#[cfg(test)]
pub(crate) async fn set_workspace_as(
    state: Arc<AppState>,
    req: WorkspaceRequest,
    capability: ClientSessionReadCapability,
    fixture_storage_root: &std::path::Path,
) -> Response {
    let root = Some(fixture_storage_root.to_path_buf());
    set_workspace_inner(state, req, capability, || {}, root).await
}

#[cfg(test)]
async fn set_workspace_after_identity_validation(
    State(state): State<Arc<AppState>>,
    Json(req): Json<WorkspaceRequest>,
    fixture_storage_root: &std::path::Path,
    after_identity_validation: impl FnOnce(),
) -> Response {
    set_workspace_inner(
        state,
        req,
        ClientSessionReadCapability::V2Only,
        after_identity_validation,
        Some(fixture_storage_root.to_path_buf()),
    )
    .await
}

async fn set_workspace_inner(
    state: Arc<AppState>,
    req: WorkspaceRequest,
    capability: ClientSessionReadCapability,
    after_identity_validation: impl FnOnce(),
    #[cfg(test)] fixture_storage_root: Option<PathBuf>,
) -> Response {
    let display_path = req.path.clone();
    let requested_path = PathBuf::from(&req.path);
    let identity = match tokio::task::spawn_blocking(move || {
        WorkspaceIdentity::resolve(&requested_path)
    })
    .await
    {
        Ok(Ok(identity)) => identity,
        Ok(Err(error)) => {
            tracing::warn!(error_kind = ?error.kind(), "workspace identity could not be resolved");
            return (
                axum::http::StatusCode::BAD_REQUEST,
                "workspace identity could not be resolved",
            )
                .into_response();
        }
        Err(_) => return axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    after_identity_validation();
    if identity.canonical_path().to_string_lossy() != req.workspace_identity {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            "workspace identity changed before adoption",
        )
            .into_response();
    }
    // The application owns projection admission for every caller; do not
    // reenter that non-reentrant mutex at the HTTP boundary.
    let open_result = SessionApplication::new(state.clone())
        .open_workspace_with_identity(
            identity,
            // A client that cannot read pages is refused like a build that cannot.
            cfg!(any(test, feature = "sqlite-activation")) && capability.reads_pages(),
            #[cfg(test)]
            fixture_storage_root,
        )
        .await;
    match open_result {
        Ok(snapshot) => {
            let cleanup_keys = snapshot.integration_cleanup_keys.clone();
            let integration_cleanup = if cleanup_keys.is_empty() {
                None
            } else {
                Some(
                    crate::harness_integration_application::HarnessIntegrationApplication::new(
                        state.clone(),
                    )
                    .reconcile_unreferenced(
                        cleanup_keys,
                        Some(PathBuf::from(snapshot.canonical_path.clone())),
                    )
                    .await,
                )
            };
            crate::taskmaster::brain_analysis::spawn_background_on_workspace_selected(
                state.clone(),
            );
            Json(WorkspaceResponse {
                path: display_path,
                workspace_identity: snapshot.canonical_path,
                repo_root: snapshot.repo_root,
                branch: snapshot.branch,
                dirty: snapshot.dirty,
                last_active_session_id: snapshot.last_active_session_id,
                active_harness_ids: snapshot.active_harness_ids,
                active_harness_revision: snapshot.active_harness_revision,
                session_read_protocol: StorageFormatVersion::of(snapshot.is_sql).read_protocol(),
                integration_cleanup,
            })
            .into_response()
        }
        Err(crate::session_application::SessionError::BadRequest(message)) => {
            (axum::http::StatusCode::BAD_REQUEST, message).into_response()
        }
        Err(crate::session_application::SessionError::Internal(message)) => {
            (axum::http::StatusCode::INTERNAL_SERVER_ERROR, message).into_response()
        }
        Err(crate::session_application::SessionError::Conflict) => (
            axum::http::StatusCode::CONFLICT,
            "workspace is already owned by another sidecar",
        )
            .into_response(),
        Err(crate::session_application::SessionError::ConflictWithMessage(message)) => (
            axum::http::StatusCode::CONFLICT,
            Json(serde_json::json!({ "reasonCode": "workspace_busy", "message": message })),
        )
            .into_response(),
        Err(_) => axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

pub(crate) async fn set_active_session(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ActiveSessionRequest>,
) -> axum::response::Response {
    match tokio::task::spawn_blocking(move || {
        SessionApplication::new(state).set_active_session(&req.session_id)
    })
    .await
    {
        Ok(Ok(())) => crate::workspace_updates::MutationImpact::Recommendations
            .annotate(axum::http::StatusCode::OK),
        Ok(Err(crate::session_application::SessionError::Conflict)) => {
            axum::http::StatusCode::CONFLICT.into_response()
        }
        Ok(Err(_)) | Err(_) => axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

pub(crate) async fn get_workspace_git_branches(
    State(state): State<Arc<AppState>>,
) -> axum::response::Response {
    let workspace_path = state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .map(|ws| ws.path.clone());
    let Some(workspace_path) = workspace_path else {
        return axum::http::StatusCode::CONFLICT.into_response();
    };
    match tokio::task::spawn_blocking(move || {
        crate::managed_worktree::list_workspace_branches(&workspace_path)
    })
    .await
    {
        Ok(branches) => Json(branches).into_response(),
        Err(error) => {
            tracing::error!(%error, "workspace git branch listing task failed");
            axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub(crate) async fn set_active_harnesses(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ActiveHarnessesRequest>,
) -> impl IntoResponse {
    let app_state = state.clone();
    match tokio::task::spawn_blocking(move || {
        let result = SessionApplication::new(app_state.clone())
            .set_active_harnesses_at(req.active_harness_ids, req.expected_active_harness_revision);
        match result {
            Ok(memory) => Json(ActiveHarnessesResponse {
                active_harness_ids: memory.active_harness_ids,
                active_harness_revision: memory.active_harness_revision,
            })
            .into_response(),
            Err(crate::session_application::SessionError::Conflict) => {
                active_harness_revision_conflict_response(&app_state)
            }
            Err(crate::session_application::SessionError::BadRequest(message)) => {
                (axum::http::StatusCode::BAD_REQUEST, message).into_response()
            }
            Err(_) => axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    })
    .await
    {
        Ok(response) => response,
        Err(_) => axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

fn active_harness_revision_conflict_response(state: &Arc<AppState>) -> axum::response::Response {
    let active_harness_revision = state
        .workspace
        .lock()
        .expect("workspace lock poisoned")
        .as_ref()
        .and_then(|workspace| workspace.metadata.read_workspace_memory())
        .map_or(0, |memory| memory.active_harness_revision);
    (
        axum::http::StatusCode::CONFLICT,
        Json(ActiveHarnessesConflictResponse {
            error: "Active coding tools changed; retry the request.",
            diagnostics: vec![harness::definition::HarnessDiagnostic::document(
                "active_harness_revision_changed",
                "Active coding tools changed; reload the workspace before retrying.",
                Some("$.expectedActiveHarnessRevision"),
            )],
            active_harness_revision,
        }),
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AttachSessionImagesRequest {
    pub(crate) expected_workspace_path: String,
    pub(crate) images: Vec<crate::image_context::ImageInput>,
}

struct LiveImageTarget {
    metadata_root: std::path::PathBuf,
    lease: Option<Arc<crate::workspace_runtime::WorkspaceLease>>,
    reservation: Option<crate::session_archive::Reservation>,
}

const IMAGES_NEED_A_RUNNING_SESSION: &str = "Images can only be attached to a running session.";

fn check_live_image_target(
    state: &Arc<AppState>,
    id: &str,
    expected_workspace_path: &str,
    reserve_session: bool,
) -> Result<LiveImageTarget, (StatusCode, &'static str)> {
    let ws_guard = state.workspace.lock().unwrap();
    let ws = ws_guard
        .as_ref()
        .ok_or((StatusCode::CONFLICT, "No workspace is open."))?;
    if ws.path.display().to_string() != expected_workspace_path {
        return Err((
            StatusCode::CONFLICT,
            "Workspace changed before images were attached.",
        ));
    }
    let metadata_root = ws.metadata.root_path();
    let lease = ws.lease.clone();
    // Preserve lock order matching forget_session: workspace -> organization.reserve -> sessions.
    let reservation = if reserve_session {
        Some(ws.metadata.organization.reserve(id).ok_or((
            StatusCode::CONFLICT,
            "Session is busy with another operation.",
        ))?)
    } else {
        None
    };
    let sessions = state.sessions.lock().unwrap();
    match sessions.get(id) {
        Some(handle)
            if handle.info.lifecycle == "alive"
                && handle.info.lifecycle_phase == "active"
                && handle.info.status == "running" =>
        {
            Ok(LiveImageTarget {
                metadata_root,
                lease,
                reservation,
            })
        }
        Some(_) => Err((StatusCode::CONFLICT, IMAGES_NEED_A_RUNNING_SESSION)),
        None => {
            if ws.metadata.read_session(id).is_some() {
                Err((StatusCode::CONFLICT, IMAGES_NEED_A_RUNNING_SESSION))
            } else {
                Err((StatusCode::NOT_FOUND, "Session not found."))
            }
        }
    }
}

/// As `check_live_image_target`, and asks the store about a session it does not know.
async fn live_image_target(
    state: &Arc<AppState>,
    id: &str,
    expected_workspace_path: &str,
    reserve_session: bool,
) -> Result<LiveImageTarget, (StatusCode, &'static str)> {
    let target = check_live_image_target(state, id, expected_workspace_path, reserve_session);
    if !matches!(target, Err((StatusCode::NOT_FOUND, _))) {
        return target;
    }
    match SavedRecord::find(state, id).await {
        Ok(Some(_)) => Err((StatusCode::CONFLICT, IMAGES_NEED_A_RUNNING_SESSION)),
        Err(failure @ ReadFailure::Unavailable) => {
            Err((StatusCode::SERVICE_UNAVAILABLE, failure.message()))
        }
        Ok(None) | Err(ReadFailure::Missing) => target,
    }
}

pub(crate) async fn attach_session_images(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<AttachSessionImagesRequest>,
) -> axum::response::Response {
    if let Err(status) = authorize_plan_request(&headers) {
        return status.into_response();
    }
    if !crate::image_context::is_canonical_session_id(&id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Invalid session ID." })),
        )
            .into_response();
    }
    if req.images.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Attach between one and eight images." })),
        )
            .into_response();
    }
    if let Err((status, message)) =
        live_image_target(&state, &id, &req.expected_workspace_path, false).await
    {
        return (status, Json(serde_json::json!({ "error": message }))).into_response();
    }
    let image_inputs = req.images;
    let validated = match tokio::task::spawn_blocking(move || {
        crate::image_context::validate(&image_inputs, "")
    })
    .await
    {
        Ok(Ok(images)) => images,
        Ok(Err(message)) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": message })),
            )
                .into_response();
        }
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Could not validate session images." })),
            )
                .into_response();
        }
    };
    let LiveImageTarget {
        metadata_root,
        lease,
        reservation,
    } = match live_image_target(&state, &id, &req.expected_workspace_path, true).await {
        Ok(target) => target,
        Err((status, message)) => {
            return (status, Json(serde_json::json!({ "error": message }))).into_response();
        }
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    let namespace = match crate::workspace_runtime::pin_metadata_root(
        &metadata_root,
        lease.as_deref(),
    ) {
        Ok(namespace) => namespace,
        Err(error) => {
            tracing::warn!(%error, "Live image attachment lost its workspace binding");
            return (
                StatusCode::CONFLICT,
                Json(serde_json::json!({ "error": "Workspace changed before images were attached." })),
            )
                .into_response();
        }
    };
    let session_id = id.clone();
    let appended = match tokio::task::spawn_blocking(move || {
        #[cfg(all(windows, target_arch = "x86_64"))]
        let _namespace = namespace;
        let _lease = lease;
        let _reservation = reservation;
        crate::image_context::ImageBundle::append(&metadata_root, &session_id, validated)
    })
    .await
    {
        Ok(Ok(paths)) => paths,
        Ok(Err(error))
            if matches!(
                error.kind(),
                std::io::ErrorKind::InvalidInput | std::io::ErrorKind::Unsupported
            ) =>
        {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": error.to_string() })),
            )
                .into_response();
        }
        Ok(Err(error)) => {
            tracing::warn!(%error, "Failed to save live session images");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Could not save session images." })),
            )
                .into_response();
        }
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Could not save session images." })),
            )
                .into_response();
        }
    };
    let mut path_strings = Vec::with_capacity(appended.len());
    for path in appended {
        let Some(text) = path.to_str() else {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Saved image path is not valid UTF-8." })),
            )
                .into_response();
        };
        path_strings.push(text.to_owned());
    }
    Json(serde_json::json!({ "paths": path_strings })).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TransferRequest {
    transfer: crate::session_application::worktree_transfer::Request,
    continuation_lineage: metadata::ContinuationLineage,
    initial_prompt: String,
    #[serde(default)]
    terminal_color_mode: serde_json::Value,
    #[serde(default)]
    terminal_color_reply_version: serde_json::Value,
}

pub(crate) async fn transfer_worktree(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<TransferRequest>,
) -> Response {
    if let Err(status) = authorize_plan_request(&headers) {
        return status.into_response();
    }
    let command = crate::session_application::CreateSessionCommand {
        harness_id: Some("claude-code".into()),
        continuation_lineage: Some(req.continuation_lineage),
        initial_prompt: Some(req.initial_prompt),
        terminal_color: crate::runtime::terminal_color::TerminalColorRequest::from_request(
            &req.terminal_color_mode,
            Some(&req.terminal_color_reply_version),
        ),
        ..Default::default()
    };
    match crate::session_application::worktree_transfer::start(state, command, req.transfer).await {
        Ok(info) => Json(info).into_response(),
        Err(error) => application_error_response(error),
    }
}

pub(crate) async fn create_session(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreateSessionRequest>,
) -> axum::response::Response {
    if !req.initial_images.is_empty()
        || req.worktree_mode == Some(crate::session_application::WorktreeMode::New)
    {
        if let Err(status) = authorize_plan_request(&headers) {
            return status.into_response();
        }
    }
    if let Some(ref lineage) = req.continuation_lineage {
        if lineage.validate().is_err() {
            return axum::http::StatusCode::BAD_REQUEST.into_response();
        }
        if req.harness_id.as_deref() == Some("generic-shell") {
            return axum::http::StatusCode::BAD_REQUEST.into_response();
        }
        if req
            .initial_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.len() > metadata::MAX_CONTINUATION_INITIAL_PROMPT_BYTES)
        {
            return axum::http::StatusCode::PAYLOAD_TOO_LARGE.into_response();
        }
    }
    let projection_state = state.clone();
    SessionApplication::new(state)
        .create_session(crate::session_application::CreateSessionCommand {
            terminal_color: crate::runtime::terminal_color::TerminalColorRequest::from_request(
                &req.terminal_color_mode,
                Some(&req.terminal_color_reply_version),
            ),
            reasoning_effort: req.reasoning_effort,
            initial_images: req.initial_images,
            expected_workspace_path: req.expected_workspace_path,
            harness_id: req.harness_id,
            model: req.model,
            initial_prompt: req.initial_prompt,
            worktree_mode: req.worktree_mode,
            base_ref: req.base_ref,
            continuation_lineage: req.continuation_lineage,
        })
        .await
        .map(|mut info| {
            crate::session_projection::project_live_peon_diagnostics_one(
                &projection_state,
                &mut info,
            );
            Json(info).into_response()
        })
        .unwrap_or_else(application_error_response)
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResumeRequest {
    #[serde(default, deserialize_with = "deserialize_present")]
    strategy: Option<harness::ResumeStrategy>,
    #[serde(default, deserialize_with = "deserialize_present")]
    terminal_color_mode: Option<serde_json::Value>,
    terminal_color_reply_version: Option<serde_json::Value>,
}

fn deserialize_present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

pub(crate) async fn resume_session(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let request = if body.is_empty() {
        ResumeRequest::default()
    } else {
        match super::parse_bounded_json::<ResumeRequest>(&body, MAX_RESUME_BODY_BYTES) {
            Ok(request)
                if request.strategy != Some(harness::ResumeStrategy::None)
                    && (request.strategy.is_some() || request.terminal_color_mode.is_some()) =>
            {
                request
            }
            Err(super::BoundedJsonError::TooLarge) => {
                return application_error_response(SessionError::BadRequest(
                    "Resume request is too large",
                ));
            }
            _ => {
                return application_error_response(SessionError::BadRequest(
                    "Choose exact, latest_cwd or latest_repo resume",
                ));
            }
        }
    };
    let terminal_color = request.terminal_color_mode.as_ref().and_then(|mode| {
        crate::runtime::terminal_color::TerminalColorRequest::from_request(
            mode,
            request.terminal_color_reply_version.as_ref(),
        )
    });
    let projection_state = state.clone();
    SessionApplication::new(state)
        .resume_session(&id, request.strategy, terminal_color)
        .await
        .map(|mut info| {
            crate::session_projection::project_live_peon_diagnostics_one(
                &projection_state,
                &mut info,
            );
            Json(info).into_response()
        })
        .unwrap_or_else(application_error_response)
}

pub(crate) async fn report_attention_with_headers(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<AttentionReportRequest>,
) -> axum::response::Response {
    report_attention_with_application(SessionApplication::new(state), id, headers, req).await
}

#[cfg(test)]
pub(crate) async fn report_attention_with_fixture_home(
    state: Arc<AppState>,
    home: &std::path::Path,
    id: String,
    req: AttentionReportRequest,
) -> axum::response::Response {
    report_attention_with_application(
        SessionApplication::new(state).with_fixture_codex_reporter_home(home),
        id,
        HeaderMap::new(),
        req,
    )
    .await
}

async fn report_attention_with_application(
    application: SessionApplication,
    id: String,
    headers: HeaderMap,
    req: AttentionReportRequest,
) -> axum::response::Response {
    match application
        .report_attention(
            &id,
            crate::session_application::AttentionSignal {
                status: req.status,
                message: req.message,
                plan_path: req.plan_path,
                observed_at: req.observed_at,
                cwd: req.cwd,
                source: req.source,
                event: req.event,
                hook_fingerprint: req.hook_fingerprint,
                report_token: bearer_token(&headers).map(str::to_owned),
            },
        )
        .await
    {
        Ok(()) => MutationImpact::Status.annotate(axum::http::StatusCode::OK),
        Err(error @ (SessionError::EmptyBadRequest | SessionError::Conflict)) => {
            MutationImpact::Unchanged.annotate(application_error_response(error))
        }
        // A storage error can surface as NotFound after a partial write.
        Err(error) => application_error_response(error),
    }
}

pub(crate) async fn report_attention_http(
    state: State<Arc<AppState>>,
    path: Result<Path<String>, axum::extract::rejection::PathRejection>,
    headers: HeaderMap,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Response {
    match (path, body) {
        (Ok(path), Ok(body)) => report_attention_route(state, path, headers, body).await,
        (Err(rejection), _) => MutationImpact::Unchanged.annotate(rejection),
        (_, Err(rejection)) => MutationImpact::Unchanged.annotate(rejection),
    }
}

pub(crate) async fn report_attention_route(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let raw = match super::parse_bounded_json::<RawAttentionRouteRequest>(
        &body,
        MAX_ATTENTION_BODY_BYTES,
    ) {
        Ok(raw) => raw,
        Err(super::BoundedJsonError::TooLarge) => {
            return MutationImpact::Unchanged.annotate(axum::http::StatusCode::PAYLOAD_TOO_LARGE);
        }
        Err(super::BoundedJsonError::InvalidJson) => {
            return MutationImpact::Unchanged.annotate(axum::http::StatusCode::BAD_REQUEST);
        }
    };
    if matches!(raw.source.as_deref(), Some("claude_hook" | "copilot_hook")) {
        let (Some(source), Some(event), Some(harness_session_id), Some(prompt_hook_generation)) = (
            raw.source,
            raw.event,
            raw.harness_session_id,
            raw.prompt_hook_generation,
        ) else {
            return MutationImpact::Unchanged.annotate(axum::http::StatusCode::BAD_REQUEST);
        };
        let token = bearer_token(&headers).map(str::to_owned);
        let notification_type = raw.notification_type;
        let status = raw.status;
        let observed_at = raw.observed_at;
        let cwd = raw.cwd;
        return match tokio::task::spawn_blocking(move || {
            let application = SessionApplication::new(state);
            let (result, write_attempted) = application.report_prompt_attention_with_effect(
                crate::session_application::PromptAttentionRequest {
                    id: &id,
                    source: &source,
                    event: Some(&event),
                    notification_type: notification_type.as_deref(),
                    native_session_id: &harness_session_id,
                    status: &status,
                    generation: Some(&prompt_hook_generation),
                    observed_at: observed_at.as_deref(),
                    cwd: cwd.as_deref(),
                    token: token.as_deref(),
                },
                raw.claude_prompt_digest
                    .as_deref()
                    .and_then(ClaudePrompt::parse),
            );
            match result {
                Ok(()) => MutationImpact::Status.annotate(axum::http::StatusCode::OK),
                Err(SessionError::Accepted) => {
                    if crate::runtime::prompt_authority::registry().reset_acknowledged(&id) {
                        application.commit_prompt_identity_reset(&id);
                    }
                    axum::http::StatusCode::ACCEPTED.into_response()
                }
                Err(error) if !write_attempted => {
                    MutationImpact::Unchanged.annotate(application_error_response(error))
                }
                Err(error) => application_error_response(error),
            }
        })
        .await
        {
            Ok(response) => response,
            Err(_) => axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
    }
    let request = AttentionReportRequest {
        status: raw.status,
        message: raw.message,
        plan_path: raw.plan_path,
        observed_at: raw.observed_at,
        cwd: raw.cwd,
        source: raw.source,
        event: raw.event,
        hook_fingerprint: raw.hook_fingerprint,
    };
    report_attention_with_headers(State(state), Path(id), headers, Json(request)).await
}

#[cfg(test)]
pub(crate) async fn report_attention(
    state: State<Arc<AppState>>,
    id: Path<String>,
    request: Json<AttentionReportRequest>,
) -> axum::response::Response {
    report_attention_with_headers(state, id, HeaderMap::new(), request).await
}

pub(crate) async fn select_terminal_plan(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<TerminalPlanSelectionRequest>,
) -> axum::response::Response {
    if let Err(status) = authorize_plan_request(&headers) {
        return status.into_response();
    }
    SessionApplication::new(state)
        .select_plan(
            &id,
            crate::session_application::PlanSelection {
                printed_path: req.printed_path,
            },
        )
        .await
        .map(|selection| axum::Json(selection).into_response())
        .unwrap_or_else(application_error_response)
}

pub(crate) async fn delete_session(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> axum::response::Response {
    SessionApplication::new(state)
        .delete_session(&id)
        .await
        .map(|_| axum::http::StatusCode::OK.into_response())
        .unwrap_or_else(application_error_response)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RemoveManagedWorktreeRequest {
    pub(crate) token: String,
}

pub(crate) async fn remove_managed_worktree(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(request): Json<RemoveManagedWorktreeRequest>,
) -> Response {
    if let Err(status) = authorize_plan_request(&headers) {
        return status.into_response();
    }
    match SessionApplication::new(state)
        .remove_managed_worktree(&id, &request.token)
        .await
    {
        Ok(projection) => Json(projection).into_response(),
        Err(error) => application_error_response(error),
    }
}

pub(crate) async fn session_action(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<crate::session_application::session_actions::SessionActionRequest>,
) -> Response {
    action_response(
        SessionApplication::new(state)
            .session_action(&id, request)
            .await,
    )
}

fn action_response(
    result: Result<
        crate::session_application::session_actions::SessionActionOutcome,
        crate::session_application::SessionError,
    >,
) -> Response {
    use crate::session_application::session_actions::SessionActionOutcome;
    match result {
        Ok(SessionActionOutcome::Projection(projection)) => Json(projection).into_response(),
        Ok(SessionActionOutcome::PreservedWorktree(notice)) => Json(notice).into_response(),
        Ok(SessionActionOutcome::Empty) => axum::http::StatusCode::OK.into_response(),
        Err(error) => application_error_response(error),
    }
}

pub(crate) async fn forget_session(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> axum::response::Response {
    action_response(SessionApplication::new(state).forget_session(&id).await)
}

pub(super) fn application_error_response(
    error: crate::session_application::SessionError,
) -> axum::response::Response {
    match error {
        crate::session_application::SessionError::StartupFailed(failure) => {
            (axum::http::StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                "error": "session_startup_failed", "message": failure.code.message(), "startupFailure": failure,
            }))).into_response()
        }
        crate::session_application::SessionError::BadRequest(message) => {
            (axum::http::StatusCode::BAD_REQUEST, message).into_response()
        }
        crate::session_application::SessionError::BadRequestOwned(message) => {
            (axum::http::StatusCode::BAD_REQUEST, message).into_response()
        }
        crate::session_application::SessionError::EmptyBadRequest => {
            axum::http::StatusCode::BAD_REQUEST.into_response()
        }
        crate::session_application::SessionError::Accepted => {
            axum::http::StatusCode::ACCEPTED.into_response()
        }
        crate::session_application::SessionError::Conflict => {
            axum::http::StatusCode::CONFLICT.into_response()
        }
        crate::session_application::SessionError::ConflictWithMessage(message) => {
            (axum::http::StatusCode::CONFLICT, message).into_response()
        }
        crate::session_application::SessionError::ConflictOwned(message) => {
            (axum::http::StatusCode::CONFLICT, message).into_response()
        }
        crate::session_application::SessionError::NotFound => {
            axum::http::StatusCode::NOT_FOUND.into_response()
        }
        crate::session_application::SessionError::CleanupIncomplete { record_removed } => {
            let message = if record_removed {
                "The session record was removed, but cleanup is incomplete. Review remaining local data before restoring any backup."
            } else {
                "Session deletion could not be confirmed. Check the session and remaining local data before taking further action."
            };
            (axum::http::StatusCode::INTERNAL_SERVER_ERROR, message).into_response()
        }
        crate::session_application::SessionError::DeletionPending(kept) => {
            let message = crate::session_application::sql_actions::pending_deletion_message(kept.as_ref());
            (axum::http::StatusCode::INTERNAL_SERVER_ERROR, message).into_response()
        }
        crate::session_application::SessionError::Internal(_) => {
            axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
pub(crate) async fn report_harness_session(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<HarnessSessionReportRequest>,
) -> impl IntoResponse {
    report_harness_session_http(state, id, HeaderMap::new(), req, None, None).await
}

pub(crate) async fn report_harness_session_envelope_with_headers(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(envelope): Json<HarnessSessionReportEnvelope>,
) -> impl IntoResponse {
    report_harness_session_http(
        state,
        id,
        headers,
        envelope.report,
        envelope.cwd,
        envelope.claude_jobs.map(|event| {
            (
                event,
                envelope
                    .claude_prompt_digest
                    .as_deref()
                    .and_then(ClaudePrompt::parse),
            )
        }),
    )
    .await
}

#[cfg(test)]
pub(crate) async fn report_harness_session_with_headers(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<HarnessSessionReportRequest>,
) -> impl IntoResponse {
    report_harness_session_http(state, id, headers, req, None, None).await
}

async fn report_harness_session_http(
    state: Arc<AppState>,
    id: String,
    headers: HeaderMap,
    req: HarnessSessionReportRequest,
    reported_cwd: Option<String>,
    claude_jobs: Option<(
        crate::runtime::prompt_authority::ClaudeJobs,
        Option<ClaudePrompt>,
    )>,
) -> axum::response::Response {
    use crate::session_application::harness_reporting::{
        report_harness_session, HarnessReportOutcome, HarnessSessionReportCommand,
    };
    let outcome = report_harness_session(
        state,
        HarnessSessionReportCommand {
            id,
            auth_token: bearer_token(&headers).map(str::to_owned),
            req,
            reported_cwd,
            claude_jobs,
            observation_stamp: None,
        },
    )
    .await;
    match outcome {
        HarnessReportOutcome::Ok => axum::http::StatusCode::OK.into_response(),
        HarnessReportOutcome::Accepted => axum::http::StatusCode::ACCEPTED.into_response(),
        HarnessReportOutcome::BadRequest => axum::http::StatusCode::BAD_REQUEST.into_response(),
        HarnessReportOutcome::Unauthorized => axum::http::StatusCode::UNAUTHORIZED.into_response(),
        HarnessReportOutcome::NotFound => axum::http::StatusCode::NOT_FOUND.into_response(),
        HarnessReportOutcome::Conflict => axum::http::StatusCode::CONFLICT.into_response(),
        HarnessReportOutcome::ServiceUnavailable => {
            axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
        HarnessReportOutcome::InternalError => {
            axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
use crate::session_application::identity_completion::should_schedule_codex_label_refresh;

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    value
        .strip_prefix("Bearer ")
        .filter(|token| !token.is_empty())
}

/// Dev-only convenience for exercising UI/runtime convergence without a real
/// coding-agent session. Writes through the same merge path as `report_attention`
/// but tagged `source = "debug"`, `confidence = 0.0` — the lowest documented
/// priority tier, so any real signal (including the next peon inference pass)
/// reclaims the session immediately. That reclaim is the intended behavior, not
/// a bug: injecting a value and watching it get overwritten by a real signal is
/// itself the convergence test this endpoint exists to support.
pub(crate) async fn apply_debug_attention(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<DebugAttentionRequest>,
) -> impl IntoResponse {
    let result = match SessionApplication::new(state)
        .apply_debug_attention(
            &id,
            DebugAttentionSignal {
                attention: req.attention,
                message: req.message,
            },
        )
        .await
    {
        Ok(result) => result,
        Err(SessionError::EmptyBadRequest) => {
            return axum::http::StatusCode::BAD_REQUEST.into_response();
        }
        Err(SessionError::Conflict) => {
            return axum::http::StatusCode::CONFLICT.into_response();
        }
        Err(SessionError::NotFound) => {
            return axum::http::StatusCode::NOT_FOUND.into_response();
        }
        Err(_) => return axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };

    match result {
        metadata::AttentionMergeResult::Accepted => axum::http::StatusCode::OK.into_response(),
        metadata::AttentionMergeResult::Ignored => axum::http::StatusCode::OK.into_response(),
        metadata::AttentionMergeResult::NotFound => {
            axum::http::StatusCode::NOT_FOUND.into_response()
        }
        metadata::AttentionMergeResult::PersistFailed => {
            axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[derive(Deserialize, Default)]
pub(crate) struct CreateSessionRequest {
    #[serde(rename = "terminalColorMode", default)]
    pub(crate) terminal_color_mode: serde_json::Value,
    #[serde(rename = "terminalColorReplyVersion", default)]
    pub(crate) terminal_color_reply_version: serde_json::Value,
    #[serde(rename = "expectedWorkspacePath", default)]
    pub(crate) expected_workspace_path: Option<String>,
    #[serde(rename = "initialImages", default)]
    pub(crate) initial_images: Vec<crate::image_context::ImageInput>,
    #[serde(rename = "harnessId", default)]
    pub(crate) harness_id: Option<String>,
    #[serde(default)]
    pub(crate) model: Option<String>,
    #[serde(rename = "reasoningEffort", default)]
    pub(crate) reasoning_effort: Option<String>,
    #[serde(rename = "initialPrompt", default)]
    pub(crate) initial_prompt: Option<String>,
    #[serde(rename = "worktreeMode", default)]
    pub(crate) worktree_mode: Option<crate::session_application::WorktreeMode>,
    #[serde(rename = "baseRef", default)]
    pub(crate) base_ref: Option<String>,
    #[serde(rename = "continuationLineage", default)]
    pub(crate) continuation_lineage: Option<metadata::ContinuationLineage>,
}

#[cfg(test)]
fn enrich_sessions_with_git_context<F>(
    infos: &mut [SessionInfo],
    effective_cwds: &HashMap<String, String>,
    detect_git: F,
) where
    F: FnMut(&std::path::Path) -> git::GitContext,
{
    project_git_context(infos, effective_cwds, detect_git);
}

/// Optional filter for `GET /sessions`. The default (no parameter) returns every
/// session, including archived history, exactly as before.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ArchivedFilter {
    /// Omit sessions whose organization state is `archived`.
    Exclude,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ListSessionsQuery {
    #[serde(default)]
    archived: Option<ArchivedFilter>,
    /// In a SQLite workspace: also list this session if it has ended.
    #[serde(default)]
    selected: Option<String>,
}

pub(crate) async fn list_sessions(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListSessionsQuery>,
) -> impl IntoResponse {
    let result = tokio::task::spawn_blocking(move || {
        let selected = query
            .selected
            .filter(|id| crate::session_archive::is_valid_session_id(id));
        let projection = SessionProjection::new(state).with_selected(selected);
        match query.archived {
            Some(ArchivedFilter::Exclude) => projection.list_excluding_archived(),
            None => projection.list_with_transient_retries(),
        }
    })
    .await;

    match result {
        Ok(Ok(infos)) => Json(infos).into_response(),
        Ok(Err(error)) => {
            tracing::error!(error = %error, "session projection failed");
            axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
        Err(error) => {
            tracing::error!(error = %error, "session projection task failed");
            axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::api_auth::{ApiAccess, RENDERER_TOKEN_HEADER};
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    include!("copilot_attention_tests.rs");
    include!("claude_attention_tests.rs");
    #[cfg(unix)]
    include!("capped_handover_tests.rs");

    #[test]
    fn unchanged_codex_reports_refresh_native_titles_but_preserve_user_titles() {
        assert!(should_schedule_codex_label_refresh(
            metadata::HarnessSessionMergeResult::IgnoredUnchanged,
            metadata::LabelSource::Placeholder,
        ));
        assert!(should_schedule_codex_label_refresh(
            metadata::HarnessSessionMergeResult::Accepted,
            metadata::LabelSource::TerminalInput,
        ));
        assert!(should_schedule_codex_label_refresh(
            metadata::HarnessSessionMergeResult::Accepted,
            metadata::LabelSource::Codex,
        ));
        assert!(should_schedule_codex_label_refresh(
            metadata::HarnessSessionMergeResult::IgnoredUnchanged,
            metadata::LabelSource::Codex,
        ));
        assert!(!should_schedule_codex_label_refresh(
            metadata::HarnessSessionMergeResult::IgnoredIdentityChange,
            metadata::LabelSource::Placeholder,
        ));
        assert!(!should_schedule_codex_label_refresh(
            metadata::HarnessSessionMergeResult::Accepted,
            metadata::LabelSource::User,
        ));
    }
    use crate::runtime::terminal_runtime::set_session_status;
    use crate::test_support::*;
    use std::io::Write;
    use std::sync::Mutex;

    async fn listed_sessions(state: Arc<AppState>) -> Vec<serde_json::Value> {
        let response = list_sessions(State(state), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn sessions_at(state: Arc<AppState>, uri: &str) -> (axum::http::StatusCode, Vec<u8>) {
        let response = crate::build_router(state)
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, bytes.to_vec())
    }

    fn state_with_one_archived_session(dir: &std::path::Path) -> Arc<AppState> {
        let state = test_app_state_with_workspace(dir);
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            for (id, created_at) in [
                ("kept-session", "2026-06-28T09:00:00Z"),
                ("archived-session", "2026-06-28T08:00:00Z"),
            ] {
                let mut meta = test_session_metadata(
                    id,
                    id,
                    dir.display().to_string(),
                    "ended",
                    created_at,
                    created_at,
                );
                meta.lifecycle_phase = "ended".into();
                meta.lifecycle = "dead".into();
                ws.metadata.write_session(&meta);
            }
            ws.metadata
                .organization
                .write(
                    "archived-session",
                    "2026-06-28T08:00:00Z",
                    crate::session_archive::SessionState::Archived,
                )
                .unwrap();
        }
        state
    }

    #[tokio::test]
    async fn list_sessions_archived_exclude_keeps_live_session_even_with_stale_archived_record() {
        let dir = tempfile::tempdir().unwrap();
        let state = state_with_one_archived_session(dir.path());
        let live_id = "live-session";
        let created_at = "2026-06-28T10:00:00Z";
        let (runtime, _rx) = crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        {
            let mut handle = attention_test_handle(live_id, dir.path());
            handle.info.created_at = created_at.into();
            handle.info.lifecycle = "alive".into();
            handle.info.lifecycle_phase = "active".into();
            handle.runtime = runtime;
            state
                .sessions
                .lock()
                .unwrap()
                .insert(live_id.to_string(), handle);
            // Even if a stale archived organization record exists on disk, an active runtime
            // always projects as Active and must never be dropped by archived=exclude.
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata
                .organization
                .write(
                    live_id,
                    created_at,
                    crate::session_archive::SessionState::Archived,
                )
                .unwrap();
        }

        let (status, body) = sessions_at(state, "/sessions?archived=exclude").await;
        assert_eq!(status, axum::http::StatusCode::OK);
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
        let ids: Vec<&str> = rows.iter().map(|row| row["id"].as_str().unwrap()).collect();
        assert!(ids.contains(&live_id));
        assert!(ids.contains(&"kept-session"));
        assert!(!ids.contains(&"archived-session"));
        let live_row = rows.iter().find(|row| row["id"] == live_id).unwrap();
        assert_eq!(live_row["lifecycle"], "alive");
        assert_eq!(live_row["sessionState"], "active");
    }

    #[tokio::test]
    async fn list_sessions_archived_exclude_omits_only_archived_rows() {
        let dir = tempfile::tempdir().unwrap();
        let state = state_with_one_archived_session(dir.path());

        let (status, body) = sessions_at(state.clone(), "/sessions").await;
        assert_eq!(status, axum::http::StatusCode::OK);
        let all: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
        let ids = |rows: &[serde_json::Value]| -> Vec<String> {
            rows.iter()
                .map(|row| row["id"].as_str().unwrap().to_string())
                .collect()
        };
        let all_ids = ids(&all);
        assert!(all_ids.contains(&"archived-session".to_string()));
        assert!(all_ids.contains(&"kept-session".to_string()));

        let (status, body) = sessions_at(state, "/sessions?archived=exclude").await;
        assert_eq!(status, axum::http::StatusCode::OK);
        let filtered: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
        assert_eq!(ids(&filtered), vec!["kept-session".to_string()]);
        // Surviving rows are the unmodified default projection, same order.
        let expected: Vec<&serde_json::Value> = all
            .iter()
            .filter(|row| row["id"] != "archived-session")
            .collect();
        assert_eq!(filtered.iter().collect::<Vec<_>>(), expected);
    }

    #[tokio::test]
    async fn list_sessions_archived_exclude_matches_default_without_archived_rows() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let mut meta = test_session_metadata(
            "only-session",
            "only-session",
            dir.path().display().to_string(),
            "ended",
            "2026-06-28T09:00:00Z",
            "2026-06-28T09:00:00Z",
        );
        meta.lifecycle_phase = "ended".into();
        meta.lifecycle = "dead".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        let (_, default_body) = sessions_at(state.clone(), "/sessions").await;
        let (status, filtered_body) = sessions_at(state, "/sessions?archived=exclude").await;
        assert_eq!(status, axum::http::StatusCode::OK);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&filtered_body).unwrap(),
            serde_json::from_slice::<serde_json::Value>(&default_body).unwrap()
        );
    }

    #[tokio::test]
    async fn list_sessions_rejects_unknown_archived_value() {
        let dir = tempfile::tempdir().unwrap();
        let state = state_with_one_archived_session(dir.path());
        let (status, _) = sessions_at(state, "/sessions?archived=include").await;
        assert_eq!(status, axum::http::StatusCode::BAD_REQUEST);
    }

    /// `create_session` now returns before the detached spawn completes (see
    /// issue #302), so any test that needs the session past its `"creating"`
    /// interval — e.g. to call an endpoint that requires `lifecycle ==
    /// "alive"` — must wait for the spawn like a real client polling would.
    async fn wait_for_session_status(state: &Arc<AppState>, id: &str, status: &str) {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let matches = state
                    .sessions
                    .lock()
                    .unwrap()
                    .get(id)
                    .is_some_and(|handle| handle.info.status == status);
                if matches {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("session {id} did not reach status {status:?} in time"));
    }

    #[test]
    fn session_git_context_is_resolved_once_per_unique_cwd() {
        let shared = "/workspace/shared";
        let separate = "/workspace/separate";
        let mut infos = vec![
            test_session_info("one", "One", shared, "running", "now"),
            test_session_info("two", "Two", shared, "running", "now"),
            test_session_info("three", "Three", separate, "ended", "now"),
        ];
        let mut calls: HashMap<String, usize> = HashMap::new();

        enrich_sessions_with_git_context(&mut infos, &HashMap::new(), |cwd| {
            *calls.entry(cwd.display().to_string()).or_default() += 1;
            git::GitContext {
                repo_root: Some(format!("{}/repo", cwd.display())),
                branch: Some("test-branch".into()),
                dirty: true,
                changed_files: 2,
                line_changes: None,
                is_worktree: cwd == std::path::Path::new(separate),
                unavailable_reason: None,
            }
        });

        assert_eq!(calls.get(shared), Some(&1));
        assert_eq!(calls.get(separate), Some(&1));
        assert_eq!(calls.len(), 2);
        assert_eq!(
            infos[0].repo_root.as_deref(),
            Some("/workspace/shared/repo")
        );
        assert_eq!(infos[1].branch.as_deref(), Some("test-branch"));
        assert_eq!(infos[1].dirty, Some(true));
        assert_eq!(infos[1].changed_files, Some(2));
        assert_eq!(infos[2].is_worktree, Some(true));
        assert!(infos[0].recommendation.is_some());
    }

    #[test]
    fn session_git_context_uses_supplied_effective_cwd_over_launch_cwd() {
        let launch_cwd = "/workspace/launched-here";
        let mut infos = vec![
            test_session_info("moved", "Moved", launch_cwd, "running", "now"),
            test_session_info("stayed", "Stayed", launch_cwd, "running", "now"),
        ];
        // "moved" resolved to a live cwd distinct from its launch cwd (e.g. via
        // `resolve_effective_cwds`); "stayed" has no entry, so it should fall
        // back to its launch cwd.
        let effective_cwds: HashMap<String, String> =
            HashMap::from([("moved".to_string(), "/workspace/worktree".to_string())]);
        let mut detect_calls: Vec<String> = Vec::new();

        enrich_sessions_with_git_context(&mut infos, &effective_cwds, |cwd| {
            detect_calls.push(cwd.display().to_string());
            git::GitContext {
                repo_root: Some(format!("{}/repo", cwd.display())),
                branch: Some(format!("branch-for-{}", cwd.display())),
                dirty: false,
                changed_files: 0,
                line_changes: None,
                is_worktree: false,
                unavailable_reason: None,
            }
        });

        assert_eq!(
            infos[0].branch.as_deref(),
            Some("branch-for-/workspace/worktree")
        );
        assert_eq!(
            infos[1].branch.as_deref(),
            Some(format!("branch-for-{launch_cwd}").as_str())
        );
        assert!(detect_calls.contains(&"/workspace/worktree".to_string()));
        assert!(detect_calls.contains(&launch_cwd.to_string()));
    }

    #[test]
    fn session_git_context_falls_back_to_launch_cwd_when_not_in_effective_cwds() {
        let launch_cwd = "/workspace/no-entry-tracked";
        let mut infos = vec![test_session_info(
            "untracked",
            "Untracked",
            launch_cwd,
            "running",
            "now",
        )];

        enrich_sessions_with_git_context(&mut infos, &HashMap::new(), |cwd| git::GitContext {
            repo_root: Some(cwd.display().to_string()),
            branch: None,
            dirty: false,
            changed_files: 0,
            line_changes: None,
            is_worktree: false,
            unavailable_reason: None,
        });

        assert_eq!(infos[0].repo_root.as_deref(), Some(launch_cwd));
    }

    fn attention_test_handle(id: &str, cwd: &std::path::Path) -> SessionHandle {
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        SessionHandle {
            info: test_session_info(id, "Known", cwd.display().to_string(), "running", "now"),
            active_work_hook: false,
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
        }
    }

    fn test_peon_diagnostics() -> PeonDiagnostics {
        PeonDiagnostics {
            scheduler_state: crate::session_types::PeonSchedulerState::Completed,
            reason: None,
            last_attempt_at: Some("2026-08-27T10:00:00Z".into()),
            last_successful_inference_at: Some("2026-08-27T10:00:01Z".into()),
            provider_id: Some("ollama".into()),
            provider_model: Some("llama3.2".into()),
            attempt_count: Some(2),
            error_summary: None,
            observation_count: Some(99),
        }
    }

    #[tokio::test]
    async fn list_sessions_prefers_live_records_and_keeps_durable_metadata_in_live_then_remembered_order(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let duplicate_id = "duplicate-live";
        let mut duplicate_metadata = test_session_metadata(
            duplicate_id,
            "Remembered durable label",
            dir.path().display().to_string(),
            "ended",
            "before",
            "durable-activity",
        );
        duplicate_metadata.harness = "codex".into();
        duplicate_metadata.lifecycle_phase = "ended".into();
        duplicate_metadata.lifecycle = "dead".into();
        duplicate_metadata.summary = Some("durable summary".into());
        duplicate_metadata.metadata_source = "agent".into();
        duplicate_metadata.metadata_confidence = 0.9;
        duplicate_metadata.provenance.attention_source = Some("peon".into());
        duplicate_metadata.provenance.attention_confidence = Some(0.7);
        duplicate_metadata.provenance.attention_origin = Some("backend_inference".into());
        duplicate_metadata.provenance.summary_source = Some("user".into());
        duplicate_metadata.final_observed_status_snapshot =
            Some(metadata::ObservedStatusSnapshotMetadata {
                value: Some("done".into()),
                source: "peon".into(),
                confidence: Some(0.7),
                attention_origin: Some("backend_inference".into()),
                observed_at: Some("durable-activity".into()),
            });
        let mut remembered_one = test_session_metadata(
            "remembered-one",
            "Remembered one",
            dir.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        remembered_one.harness = "codex".into();
        let mut remembered_two = test_session_metadata(
            "remembered-two",
            "Remembered two",
            dir.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        remembered_two.harness = "codex".into();
        {
            let workspace = state.workspace.lock().unwrap();
            let metadata = &workspace.as_ref().unwrap().metadata;
            metadata.write_session(&duplicate_metadata);
            metadata.write_session(&remembered_one);
            metadata.write_session(&remembered_two);
        }

        let mut duplicate_live = attention_test_handle(duplicate_id, dir.path());
        duplicate_live.info.label = "Live runtime label".into();
        duplicate_live.info.status = "running".into();
        duplicate_live.info.cwd = "/live/runtime/cwd".into();
        duplicate_live.info.lifecycle_phase = "active".into();
        duplicate_live.info.lifecycle = "alive".into();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(duplicate_id.into(), duplicate_live);
        state.sessions.lock().unwrap().insert(
            "live-only".into(),
            attention_test_handle("live-only", dir.path()),
        );

        let sessions = listed_sessions(state.clone()).await;
        let duplicate: Vec<_> = sessions
            .iter()
            .filter(|session| session["id"] == duplicate_id)
            .collect();
        assert_eq!(
            duplicate.len(),
            1,
            "live id must suppress its remembered duplicate"
        );
        let duplicate = duplicate[0];
        assert_eq!(duplicate["status"], "running");
        assert_eq!(duplicate["connectivity"], "online");
        assert_eq!(duplicate.get("terminalOutcome"), None);
        assert_eq!(duplicate["cwd"], "/live/runtime/cwd");
        assert_eq!(duplicate["label"], "Remembered durable label");
        assert_eq!(duplicate["harnessId"], "codex");
        assert_eq!(duplicate["harness"], "codex");
        assert_eq!(duplicate["lifecyclePhase"], "ended");
        assert_eq!(duplicate["lifecycle"], "dead");
        assert_eq!(duplicate["memoryState"], "remembered");
        assert_eq!(duplicate["summary"], "durable summary");
        assert_eq!(duplicate["metadataSource"], "agent");
        assert_eq!(duplicate["metadataConfidence"], 0.9);
        assert_eq!(duplicate["attentionSource"], "peon");
        assert_eq!(duplicate["attentionConfidence"], 0.7);
        assert_eq!(duplicate["attentionOrigin"], "backend_inference");
        assert_eq!(duplicate["summarySource"], "user");

        let live_ids = [duplicate_id, "live-only"];
        let first_remembered = sessions
            .iter()
            .position(|session| !live_ids.contains(&session["id"].as_str().unwrap()))
            .unwrap();
        assert!(
            sessions[..first_remembered]
                .iter()
                .all(|session| live_ids.contains(&session["id"].as_str().unwrap())),
            "live HashMap records precede remembered metadata records"
        );
        assert!(
            sessions[first_remembered..]
                .iter()
                .all(|session| !live_ids.contains(&session["id"].as_str().unwrap())),
            "remembered records follow all live records"
        );
    }

    #[tokio::test]
    async fn list_sessions_distinguishes_missing_metadata_from_corrupt_records() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        state.sessions.lock().unwrap().insert(
            "live-without-metadata".into(),
            attention_test_handle("live-without-metadata", dir.path()),
        );
        let sessions = listed_sessions(state.clone()).await;
        assert_eq!(
            sessions.len(),
            1,
            "a missing sessions directory is empty metadata"
        );

        let metadata_dir = dir.path().join(".orkworks-test/sessions");
        std::fs::create_dir_all(&metadata_dir).unwrap();
        std::fs::write(
            metadata_dir.join("remembered-corrupt.json"),
            b"not valid json",
        )
        .unwrap();
        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        );
        assert!(
            metadata_dir.join("remembered-corrupt.json").exists(),
            "projection must not quarantine corrupt records"
        );
        std::fs::write(
            metadata_dir.join("live-without-metadata.json"),
            b"not valid json",
        )
        .unwrap();

        let response = list_sessions(State(state), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(
            body.is_empty(),
            "projection errors must not publish a stale list"
        );
    }

    #[tokio::test]
    async fn list_sessions_without_workspace_keeps_live_sessions_and_propagates_live_capacity() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        state
            .providers
            .apply_settings(crate::providers::ProviderSettingsPayload {
                version: 1,
                revision: 1,
                peon_model: None,
                peon_selection: None,
                ollama_base_url: crate::providers::default_ollama_base_url(),
                providers: vec![crate::providers::ProviderSettingsEntry {
                    id: "codex".into(),
                    enabled: true,
                    fallback_order: 0,
                    model: None,
                    default_state: crate::providers::ProviderCapacityState::Unknown,
                    override_state: None,
                }],
            });
        {
            let workspace = state.workspace.lock().unwrap();
            workspace
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&test_session_metadata(
                    "remembered-only",
                    "Remembered only",
                    dir.path().display().to_string(),
                    "ended",
                    "before",
                    "before",
                ));
        }
        let mut live = attention_test_handle("live-capped", dir.path());
        live.info.harness_id = Some("codex".into());
        live.info.harness = Some("codex".into());
        live.capacity.at_usage_limit_latched = true;
        state
            .sessions
            .lock()
            .unwrap()
            .insert("live-capped".into(), live);
        *state.workspace.lock().unwrap() = None;

        let sessions = listed_sessions(state.clone()).await;
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["id"], "live-capped");
        assert_eq!(sessions[0]["atUsageLimit"], true);
        let codex = state
            .providers
            .get_providers_response()
            .providers
            .into_iter()
            .find(|provider| provider.id == "codex")
            .unwrap();
        assert_eq!(codex.effective_state, "capped");
    }

    #[tokio::test]
    async fn session_projection_owns_live_capacity_and_provider_publication() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        state
            .providers
            .apply_settings(crate::providers::ProviderSettingsPayload {
                version: 1,
                revision: 1,
                peon_model: None,
                peon_selection: None,
                ollama_base_url: crate::providers::default_ollama_base_url(),
                providers: vec![crate::providers::ProviderSettingsEntry {
                    id: "codex".into(),
                    enabled: true,
                    fallback_order: 0,
                    model: None,
                    default_state: crate::providers::ProviderCapacityState::Unknown,
                    override_state: None,
                }],
            });
        let mut live = attention_test_handle("projected-capacity", dir.path());
        live.info.harness_id = Some("codex".into());
        live.info.harness = Some("codex".into());
        live.capacity.at_usage_limit_latched = true;
        state
            .sessions
            .lock()
            .unwrap()
            .insert("projected-capacity".into(), live);
        *state.workspace.lock().unwrap() = None;

        let infos = SessionProjection::new(state.clone()).list().unwrap();

        assert_eq!(infos.len(), 1);
        assert_eq!(infos[0].at_usage_limit, Some(true));
        let codex = state
            .providers
            .get_providers_response()
            .providers
            .into_iter()
            .find(|provider| provider.id == "codex")
            .unwrap();
        assert_eq!(codex.effective_state, "capped");
    }

    // The write-back staleness guard itself (comparing a `CapacityState`
    // snapshot taken at the start of a projection cycle against the live
    // handle at write-back time) is unit-tested directly against the state
    // machine's interface in `capacity_state::tests::
    // stale_write_back_is_detected_by_equality`, rather than through an
    // HTTP-level race-injection hook (removed with issue #398's
    // `list_with_hook`/`before_write_back`).

    #[tokio::test]
    async fn list_sessions_maps_a_poisoned_projection_lock_to_an_empty_500_response() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let poisoned_state = state.clone();
        let _ = std::thread::spawn(move || {
            let _guard = poisoned_state.projection_lock.lock().unwrap();
            panic!("poison projection lock for join-error coverage");
        })
        .join();

        let response = list_sessions(State(state), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(body.is_empty());
    }

    #[tokio::test]
    async fn list_sessions_retries_transient_startup_pid_registration_during_inspection() {
        let dir = tempfile::tempdir().unwrap();
        git2::Repository::init(dir.path()).unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "creating-session";
        let mut handle = attention_test_handle(id, dir.path());
        handle.info.status = "creating".into();
        handle.info.lifecycle_phase = "creating".into();
        handle.info.lifecycle = "creating".into();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        let scans = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mutate_state = state.clone();
        let hook_store = store.clone();
        let hook_scans = scans.clone();
        *store.before_scan.lock().unwrap() = Some(Box::new(move || {
            hook_scans.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            mutate_state
                .session_pids
                .lock()
                .unwrap()
                .insert(id.into(), u32::MAX);
            let second_scans = hook_scans.clone();
            *hook_store.before_scan.lock().unwrap() = Some(Box::new(move || {
                second_scans.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }));
        }));

        let response = list_sessions(State(state), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::OK,
            "transient startup PID registration during inspection must retry outside the fence instead of returning 500"
        );
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["id"], id);
        assert_eq!(
            scans.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "first pass must be rejected and retried once"
        );
    }

    #[tokio::test]
    async fn list_sessions_does_not_retry_workspace_replacement_during_inspection() {
        let dir = tempfile::tempdir().unwrap();
        git2::Repository::init(dir.path()).unwrap();
        let state = test_app_state_with_workspace(dir.path());
        state.sessions.lock().unwrap().insert(
            "live-session".into(),
            attention_test_handle("live-session", dir.path()),
        );

        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        let scans = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mutate_state = state.clone();
        let root = dir.path().to_path_buf();
        let hook_scans = scans.clone();
        *store.before_scan.lock().unwrap() = Some(Box::new(move || {
            hook_scans.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let replacement = test_app_state_with_workspace(&root);
            *mutate_state.workspace.lock().unwrap() = replacement.workspace.lock().unwrap().take();
        }));

        let response = list_sessions(State(state), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "workspace replacement must fail closed without retrying"
        );
        assert_eq!(scans.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn list_sessions_bounds_retries_when_session_location_keeps_changing() {
        let dir = tempfile::tempdir().unwrap();
        git2::Repository::init(dir.path()).unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "churning-session";
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, dir.path()));

        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        let scans = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        fn install_churn(
            store: Arc<crate::branch_documents_store::Store>,
            state: Arc<AppState>,
            scans: Arc<std::sync::atomic::AtomicUsize>,
            id: &'static str,
        ) {
            let next_store = store.clone();
            *store.before_scan.lock().unwrap() = Some(Box::new(move || {
                let attempt = scans.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                state
                    .session_pids
                    .lock()
                    .unwrap()
                    .insert(id.into(), u32::MAX - attempt as u32);
                if attempt < 10 {
                    install_churn(next_store, state, scans, id);
                }
            }));
        }
        install_churn(store, state.clone(), scans.clone(), id);

        let response = list_sessions(State(state), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "relentless location churn must stop after bounded retries"
        );
        assert_eq!(
            scans.load(std::sync::atomic::Ordering::SeqCst),
            3,
            "expected initial attempt plus two bounded retries"
        );
    }
    fn orphan_test_metadata(id: &str, workspace: &std::path::Path) -> metadata::SessionMetadata {
        let workspace = workspace.display().to_string();
        metadata::SessionMetadata {
            worktree_binding: None,
            provenance: Default::default(),
            id: id.into(),
            label: "Test".into(),
            label_source: metadata::LabelSource::Legacy,
            label_from_initial_prompt: false,
            label_context_refined: false,
            workspace: workspace.clone(),
            task: "".into(),
            harness: "".into(),
            model: "".into(),
            cwd: workspace,
            status: "running".into(),
            work_phase: "unknown".into(),
            lifecycle_phase: "active".into(),
            lifecycle: "alive".into(),
            attention: None,
            plan_path: None,
            connectivity: "online".into(),
            terminal_outcome: None,
            startup_failure: None,
            pending_terminal_status: None,
            observed_status: None,
            ending_observed_status_snapshot: None,
            final_observed_status_snapshot: None,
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
            created_at: "now".into(),
            last_activity: "now".into(),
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

    /// A daemon restart truly does empty `state.sessions`, so a session
    /// found "running" in persisted metadata with no matching in-memory
    /// handle is genuinely orphaned and must be reconciled to "ended".
    #[tokio::test]
    async fn set_workspace_reconciles_running_session_with_no_live_handle() {
        let home_dir = tempfile::tempdir().unwrap();
        let workspace_dir = tempfile::tempdir().unwrap();

        let state = test_app_state_with_workspace(workspace_dir.path());
        let global_dir = fixture_workspace_metadata_dir(home_dir.path(), workspace_dir.path());
        std::fs::create_dir_all(global_dir.join("sessions")).unwrap();
        metadata::MetadataStore::new(&global_dir)
            .write_session(&orphan_test_metadata("orphaned", workspace_dir.path()));

        let response = set_workspace_in_fixture_root(
            State(state.clone()),
            Json(WorkspaceRequest {
                path: workspace_dir.path().display().to_string(),
                workspace_identity: workspace_dir
                    .path()
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
            }),
            home_dir.path(),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);

        let ws_guard = state.workspace.lock().unwrap();
        let reloaded = ws_guard
            .as_ref()
            .unwrap()
            .metadata
            .read_session("orphaned")
            .unwrap();
        assert_eq!(reloaded.status, "ended");
    }

    #[tokio::test]
    async fn set_workspace_reports_conflict_when_workspace_owned_by_another_sidecar() {
        let home_dir = tempfile::tempdir().unwrap();
        let workspace_dir = tempfile::tempdir().unwrap();
        let global_dir = fixture_workspace_metadata_dir(home_dir.path(), workspace_dir.path());
        let _existing_lease = WorkspaceLease::acquire(&global_dir).unwrap();
        let sentinel = global_dir.join("foreign-owner-sentinel");
        std::fs::write(&sentinel, "must survive").unwrap();
        let metadata_dirs =
            ["sessions", "events", "capacity", "skills"].map(|name| global_dir.join(name));
        assert!(metadata_dirs.iter().all(|path| !path.exists()));

        let response = set_workspace_in_fixture_root(
            State(test_app_state_with_workspace(workspace_dir.path())),
            Json(WorkspaceRequest {
                path: workspace_dir.path().display().to_string(),
                workspace_identity: workspace_dir
                    .path()
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
            }),
            home_dir.path(),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::CONFLICT);
        assert_eq!(std::fs::read_to_string(sentinel).unwrap(), "must survive");
        assert!(metadata_dirs.iter().all(|path| !path.exists()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn set_workspace_rejects_directory_replacement_after_http_validation() {
        use std::os::unix::fs::symlink;

        let home_dir = tempfile::tempdir().unwrap();
        let workspace_parent = tempfile::tempdir().unwrap();
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let display_path = workspace_parent.path().join("workspace");
        symlink(first.path(), &display_path).unwrap();
        let state = test_app_state_with_workspace(first.path());
        let identity = WorkspaceIdentity::resolve(&display_path).unwrap();

        let response = set_workspace_after_identity_validation(
            State(state),
            Json(WorkspaceRequest {
                path: display_path.display().to_string(),
                workspace_identity: identity.canonical_path().display().to_string(),
            }),
            home_dir.path(),
            || {
                std::fs::remove_file(&display_path).unwrap();
                symlink(second.path(), &display_path).unwrap();
            },
        )
        .await;

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn set_workspace_returns_display_path_and_canonical_identity_separately() {
        use std::os::unix::fs::symlink;

        let home_dir = tempfile::tempdir().unwrap();
        let workspace_parent = tempfile::tempdir().unwrap();
        let workspace_dir = tempfile::tempdir().unwrap();
        let display_path = workspace_parent.path().join("workspace");
        symlink(workspace_dir.path(), &display_path).unwrap();
        let state = test_app_state_with_workspace(workspace_dir.path());
        let response = set_workspace_in_fixture_root(
            State(state),
            Json(WorkspaceRequest {
                path: display_path.display().to_string(),
                workspace_identity: workspace_dir
                    .path()
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
            }),
            home_dir.path(),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["path"], display_path.display().to_string());
        assert_eq!(
            body["workspaceIdentity"],
            workspace_dir
                .path()
                .canonicalize()
                .unwrap()
                .display()
                .to_string()
        );
        assert_ne!(body["path"], body["workspaceIdentity"]);
    }

    #[test]
    fn workspace_request_requires_canonical_identity_and_display_path() {
        let request: WorkspaceRequest = serde_json::from_value(serde_json::json!({
            "path": "/display/workspace",
            "workspaceIdentity": "/canonical/workspace",
        }))
        .unwrap();

        assert_eq!(request.path, "/display/workspace");
        assert_eq!(request.workspace_identity, "/canonical/workspace");
    }

    /// Only the sidecar (`orkworksd`) itself restarting empties
    /// `state.sessions`. When just the Electron app restarts and
    /// reconnects to an already-running sidecar, `set_workspace` runs
    /// again against a sidecar whose in-memory session handles are still
    /// alive — a session with a live handle here must not be reconciled
    /// to "ended" out from under its still-running process.
    #[tokio::test]
    async fn set_workspace_does_not_reconcile_session_with_live_in_memory_handle() {
        let home_dir = tempfile::tempdir().unwrap();
        let workspace_dir = tempfile::tempdir().unwrap();

        let state = test_app_state_with_workspace(workspace_dir.path());
        let global_dir = fixture_workspace_metadata_dir(home_dir.path(), workspace_dir.path());
        std::fs::create_dir_all(global_dir.join("sessions")).unwrap();
        metadata::MetadataStore::new(&global_dir)
            .write_session(&orphan_test_metadata("alive", workspace_dir.path()));

        state.sessions.lock().unwrap().insert(
            "alive".into(),
            attention_test_handle("alive", workspace_dir.path()),
        );

        let response = set_workspace_in_fixture_root(
            State(state.clone()),
            Json(WorkspaceRequest {
                path: workspace_dir.path().display().to_string(),
                workspace_identity: workspace_dir
                    .path()
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
            }),
            home_dir.path(),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);

        let ws_guard = state.workspace.lock().unwrap();
        let reloaded = ws_guard
            .as_ref()
            .unwrap()
            .metadata
            .read_session("alive")
            .unwrap();
        assert_eq!(
            reloaded.status, "running",
            "a session with a live in-memory handle must not be reconciled as orphaned"
        );
    }

    #[tokio::test]
    async fn harness_session_report_rejects_invalid_native_id() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = report_harness_session(
            State(state),
            Path("missing".into()),
            Json(HarnessSessionReportRequest {
                harness_session_id: "bad id".into(),
                source: "test".into(),
                confidence: 0.9,
                hook_fingerprint: None,
                session_start_source: None,
                session_start_event: None,
                prompt_hook_generation: None,
                session_start_observed_at: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn harness_session_report_returns_500_when_native_id_persistence_fails() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            store.write_session(&test_session_metadata(
                "native-id-persist-fail",
                "OpenCode",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            ));
            std::fs::create_dir_all(
                store
                    .sessions_dir()
                    .join("native-id-persist-fail.json.write-blocked"),
            )
            .unwrap();
        }

        let response = report_harness_session(
            State(state),
            Path("native-id-persist-fail".into()),
            Json(HarnessSessionReportRequest {
                harness_session_id: "native-session".into(),
                source: "opencode_env".into(),
                confidence: 0.98,
                hook_fingerprint: None,
                session_start_source: None,
                session_start_event: None,
                prompt_hook_generation: None,
                session_start_observed_at: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    #[tokio::test]
    async fn prompt_hook_registration_requires_live_capability_and_binds_identity_once() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = format!("claude-prompt-{}", uuid::Uuid::new_v4().simple());
        let generation = format!("{}", "a".repeat(64));
        let token = format!("{}", "b".repeat(64));
        let mut session = test_session_metadata(
            &session_id,
            "Claude",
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
        let mut handle = attention_test_handle(&session_id, dir.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.clone(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(&session_id, token.clone());
        crate::runtime::prompt_authority::registry().issue(&session_id, "claude-code", &generation);

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let report = || HarnessSessionReportRequest {
            harness_session_id: "claude-native-session-1".into(),
            source: "claude_hook".into(),
            confidence: 0.98,
            hook_fingerprint: None,
            session_start_source: None,
            session_start_event: None,
            prompt_hook_generation: Some(generation.clone()),
            session_start_observed_at: None,
        };

        {
            let mut handles = state.sessions.lock().unwrap();
            let handle = handles.get_mut(&session_id).unwrap();
            handle.info.lifecycle = "creating".into();
            handle.info.lifecycle_phase = "creating".into();
        }
        let early = report_harness_session_with_headers(
            State(state.clone()),
            Path(session_id.clone()),
            headers.clone(),
            Json(report()),
        )
        .await
        .into_response();
        assert_eq!(early.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            !crate::runtime::prompt_authority::registry().native_id_matches(
                &session_id,
                "claude-code",
                &generation,
                "claude-native-session-1",
            )
        );
        let unauthorized = report_harness_session_with_headers(
            State(state.clone()),
            Path(session_id.clone()),
            HeaderMap::new(),
            Json(report()),
        )
        .await
        .into_response();
        assert_eq!(unauthorized.status(), axum::http::StatusCode::BAD_REQUEST);
        {
            let mut handles = state.sessions.lock().unwrap();
            let handle = handles.get_mut(&session_id).unwrap();
            handle.info.lifecycle = "alive".into();
            handle.info.lifecycle_phase = "active".into();
        }

        for _ in 0..2 {
            let response = if state
                .peon
                .reported_cwd
                .read()
                .unwrap()
                .contains_key(&session_id)
            {
                report_harness_session_with_headers(
                    State(state.clone()),
                    Path(session_id.clone()),
                    headers.clone(),
                    Json(report()),
                )
                .await
                .into_response()
            } else {
                report_harness_session_envelope_with_headers(
                    State(state.clone()),
                    Path(session_id.clone()),
                    headers.clone(),
                    Json(HarnessSessionReportEnvelope {
                        claude_prompt_digest: None,
                        claude_jobs: None,
                        report: report(),
                        cwd: Some("/identity-reported/worktree".into()),
                    }),
                )
                .await
                .into_response()
            };
            assert_eq!(response.status(), axum::http::StatusCode::OK);
        }

        assert!(
            crate::runtime::prompt_authority::registry().native_id_matches(
                &session_id,
                "claude-code",
                &generation,
                "claude-native-session-1",
            )
        );
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(
            saved
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            Some("claude-native-session-1")
        );
        assert!(
            saved.attention.is_none(),
            "identity registration must not change attention state"
        );
        assert_eq!(
            state
                .peon
                .reported_cwd
                .read()
                .unwrap()
                .get(&session_id)
                .map(String::as_str),
            Some("/identity-reported/worktree"),
            "authenticated identity reports preserve harness cwd without an attention event"
        );

        let rejected = report_harness_session_with_headers(
            State(state.clone()),
            Path(session_id.clone()),
            headers,
            Json(HarnessSessionReportRequest {
                harness_session_id: "claude-native-session-2".into(),
                ..report()
            }),
        )
        .await
        .into_response();
        assert_eq!(rejected.status(), axum::http::StatusCode::BAD_REQUEST);
        crate::runtime::prompt_authority::registry().remove(&session_id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&session_id);
    }

    #[tokio::test]
    async fn prompt_harness_registration_cannot_bypass_authority_with_another_source() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = format!(
            "claude-registration-source-{}",
            uuid::Uuid::new_v4().simple()
        );
        let mut session = test_session_metadata(
            &session_id,
            "Claude",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude-code".into();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        session.metadata_source = "claude_hook".into();
        session.metadata_confidence = 0.98;
        session.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("authorized-native-id".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        let mut handle = attention_test_handle(&session_id, dir.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.resume = session.resume.clone();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.clone(), handle);

        let response = report_harness_session_with_headers(
            State(state.clone()),
            Path(session_id.clone()),
            HeaderMap::new(),
            Json(HarnessSessionReportRequest {
                harness_session_id: "forged-native-id".into(),
                source: "agent".into(),
                confidence: 1.0,
                hook_fingerprint: None,
                session_start_source: None,
                session_start_event: None,
                prompt_hook_generation: None,
                session_start_observed_at: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(
            saved
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            Some("authorized-native-id")
        );
    }

    #[test]
    fn claude_native_json_checks_launch_policy_and_freshness_before_writing() {
        use crate::metadata::attention_mutations::PromptStatus;
        let (_dir, state, id, _, _) = claude_reset_fixture();
        let app = crate::session_application::SessionApplication::new(state.clone());
        let shown = || state.sessions.lock().unwrap()[&id].info.attention.clone();
        let saved = || {
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(&id)
                .unwrap()
                .attention
        };
        let runtime = state.sessions.lock().unwrap()[&id].runtime.identity();
        let initial = shown();
        app.publish_claude(&id, runtime.clone(), PromptStatus::Idle, |_| true);
        assert_eq!(shown(), initial);
        assert_eq!(saved().as_deref(), Some("needs_you"));
        {
            let mut handles = state.sessions.lock().unwrap();
            let h = handles.get_mut(&id).unwrap();
            h.runtime.claude_native = true;
            h.info.attention = Some("working".into());
            h.info.provenance.attention_source = Some("process".into());
        }
        app.publish_claude(&id, runtime.clone(), PromptStatus::Idle, |_| false);
        assert_eq!(shown().as_deref(), Some("working"));
        app.publish_claude(&id, runtime.clone(), PromptStatus::Unknown, |_| true);
        assert_eq!(shown().as_deref(), Some("unknown"));
        assert_eq!(saved(), shown());
        app.publish_claude(&id, runtime.clone(), PromptStatus::Idle, |_| true);
        assert_eq!(saved().as_deref(), Some("idle"));
        assert_eq!(shown(), saved());
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .info
            .provenance
            .attention_source = Some("user".into());
        app.publish_claude(&id, runtime, PromptStatus::Work, |_| true);
        assert_eq!(saved().as_deref(), Some("idle"));
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .info
            .provenance
            .attention_source = Some("process".into());
        app.revoke_prompt_authority_for_harness("claude-code")
            .unwrap();
        assert_eq!(saved(), None);
        assert_eq!(shown(), None);
        crate::runtime::prompt_authority::registry().remove(&id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&id);
    }

    fn claude_reset_fixture() -> (tempfile::TempDir, Arc<AppState>, String, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = format!("claude-reset-{}", uuid::Uuid::new_v4().simple());
        let generation = "e".repeat(64);
        let token = "f".repeat(64);
        let mut session = test_session_metadata(
            &session_id,
            "Claude",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude-code".into();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        session.attention = Some("needs_you".into());
        session.observed_status = Some("waiting_for_input".into());
        session.metadata_source = "peon".into();
        session.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("claude-before-clear".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        let mut handle = attention_test_handle(&session_id, dir.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.resume = session.resume.clone();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.clone(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(&session_id, token.clone());
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue(&session_id, "claude-code", &generation);
        assert_eq!(
            authority.register_native_id(
                &session_id,
                "claude-code",
                &generation,
                "claude-before-clear",
                false,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Bound
        );
        (dir, state, session_id, generation, token)
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[tokio::test]
    async fn claude_submission_requires_input_after_conflicting_jobs() {
        use crate::runtime::prompt_authority::{registry, ClaudeJobs, TaskPresence};
        use crate::session_application::{PromptAttentionRequest, SessionApplication};
        let (_dir, state, id, generation, token) = claude_reset_fixture();
        let native = "claude-before-clear";
        let stop = |tasks, input, prompt| {
            registry()
                .observe_claude_jobs(
                    &id,
                    &generation,
                    native,
                    ClaudeJobs::Stop { tasks },
                    prompt,
                    (input, 0),
                )
                .unwrap()
                .completion
                .unwrap()
        };
        let app = SessionApplication::new(state.clone());
        let submit = |prompt| {
            app.report_prompt_attention_with_effect(
                PromptAttentionRequest {
                    id: &id,
                    source: "claude_hook",
                    event: Some("UserPromptSubmit"),
                    notification_type: None,
                    native_session_id: native,
                    status: "working",
                    generation: Some(&generation),
                    observed_at: None,
                    cwd: None,
                    token: Some(&token),
                },
                prompt,
            )
            .0
        };
        stop(TaskPresence::Busy, 0, None);
        submit(ClaudePrompt::fixture(1)).unwrap();
        assert!(!stop(TaskPresence::Empty, 0, ClaudePrompt::fixture(1)).has_empty_parent());
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .runtime
            .committed_input_sequence += 1;
        assert!(!stop(TaskPresence::Empty, 1, ClaudePrompt::fixture(2)).has_empty_parent());
        submit(ClaudePrompt::fixture(2)).unwrap();
        assert!(!stop(TaskPresence::Empty, 1, ClaudePrompt::fixture(1)).has_empty_parent());
        assert!(!stop(TaskPresence::Empty, 1, None).has_empty_parent());
        assert!(stop(TaskPresence::Empty, 1, ClaudePrompt::fixture(2)).has_empty_parent());
        assert!(!registry().is_active(&id));
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn claude_jobs_reporter_compares_real_http_with_disposable_data() {
        use axum::http::StatusCode;
        use std::process::Stdio;
        use tokio::io::AsyncWriteExt;
        let (_dir, state, id, generation, token) = claude_reset_fixture();
        let registry = crate::runtime::prompt_authority::registry();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        const PROMPT: &str = "01234567-89ab-4cde-8123-456789abcdef";
        const OLD: &str = "ffffffff-89ab-4cde-8123-456789abcdef";
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .runtime
            .committed_input_sequence = 1;
        let router = axum::Router::new()
            .route(
                "/sessions/:id/attention",
                axum::routing::post(report_attention_route),
            )
            .route(
                "/sessions/:id/harness-session",
                axum::routing::post(
                    move |state: State<Arc<AppState>>,
                          path: Path<String>,
                          headers: HeaderMap,
                          Json(body): Json<serde_json::Value>| async move {
                        assert!(!body.to_string().contains("private"));
                        assert!(!body.to_string().contains(PROMPT));
                        assert!(!body.to_string().contains(OLD));
                        let envelope = serde_json::from_value(body).unwrap();
                        let response = report_harness_session_envelope_with_headers(
                            state,
                            path,
                            headers,
                            Json(envelope),
                        )
                        .await
                        .into_response();
                        tx.send(response.status()).unwrap();
                        response
                    },
                ),
            )
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let reporter =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/report-claude-jobs.py");
        let submission = reporter.with_file_name("report-harness-event.sh");
        let accepted = Some(StatusCode::ACCEPTED);
        let rejected = Some(StatusCode::BAD_REQUEST);
        for (name, agent, tasks, response, active) in [
            ("UserPromptSubmit", None, false, Some(StatusCode::OK), false),
            ("SubagentStart", Some("private-one"), false, accepted, true),
            ("SubagentStart", Some("private-one"), false, accepted, true),
            ("SubagentStart", Some("private-two"), false, accepted, true),
            ("SubagentStop", Some("private-one"), false, accepted, true),
            // An empty parent snapshot cannot settle the second child.
            ("Stop", None, false, accepted, true),
            ("Stop", Some("private-nested"), false, None, true),
            ("SubagentStop", Some("private-two"), true, accepted, true),
            // Neither a repeated nor an unmatched stop can clear the busy snapshot.
            ("SubagentStop", Some("private-two"), false, accepted, true),
            ("SubagentStop", Some("private-out"), false, accepted, true),
            // Only the matching reporter digest can replace the busy snapshot.
            ("OldStop", None, false, accepted, true),
            ("LegacyStop", None, false, accepted, true),
            ("Stop", None, false, accepted, false),
            // Late deliveries cannot revive finished work or its old busy snapshot.
            ("SubagentStart", Some("private-out"), false, rejected, false),
            ("SubagentStop", Some("private-two"), true, accepted, false),
        ] {
            let (name, prompt) = match name {
                "OldStop" => ("Stop", Some(OLD)),
                "LegacyStop" => ("Stop", None),
                other => (other, Some(PROMPT)),
            };
            let mut body = serde_json::json!({"session_id":"claude-before-clear","hook_event_name":name,
                "cwd":"private","last_assistant_message":"private","stop_hook_active":false,"background_tasks":[]});
            if let Some(prompt) = prompt {
                body["prompt_id"] = prompt.into();
            }
            if name == "UserPromptSubmit" {
                body.as_object_mut().unwrap().remove("cwd");
            }
            if let Some(agent) = agent {
                body["agent_id"] = agent.into();
                body["agent_type"] = "private-kind".into();
            }
            if tasks {
                body["background_tasks"] = serde_json::json!([{"type":"shell","id":"private-build","status":"running","command":"private"}]);
            }
            let mut child = tokio::process::Command::new(if name == "UserPromptSubmit" {
                &submission
            } else {
                &reporter
            })
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("ORKWORKS_PORT", port.to_string())
            .env("ORKWORKS_SESSION_ID", &id)
            .env("ORKWORKS_PROMPT_HOOK_GENERATION", &generation)
            .env("ORKWORKS_REPORT_TOKEN", &token)
            .args([
                "--marker",
                "orkworks:harness-integration:v2:claude-code",
                "--event",
                name,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(body.to_string().as_bytes())
                .await
                .unwrap();
            let result = child.wait_with_output().await.unwrap();
            assert!(
                result.status.success() && result.stdout.is_empty() && result.stderr.is_empty()
            );
            assert_eq!(rx.try_recv().ok(), response, "{name} {agent:?}");
            assert_eq!(registry.claude_jobs_active(&id), active, "{name} {agent:?}");
        }
        server.abort();
        registry.remove(&id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&id);
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn claude_jobs_must_be_authenticated_bound_and_observation_only() {
        let (_dir, state, id, generation, token) = claude_reset_fixture();
        let registry = crate::runtime::prompt_authority::registry();
        let send = |native: &str, secret: &str, launch: &str, event: serde_json::Value| {
            let mut headers = HeaderMap::new();
            headers.insert(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {secret}").parse().unwrap(),
            );
            let envelope = serde_json::from_value(serde_json::json!({
                "harnessSessionId":native,"source":"claude_jobs","confidence":0.98,
                "promptHookGeneration":launch,"claudeJobs":event
            }))
            .unwrap();
            report_harness_session_envelope_with_headers(
                State(state.clone()),
                Path(id.clone()),
                headers,
                Json(envelope),
            )
        };
        let native = "claude-before-clear";
        let event = serde_json::json!({"kind":"SubagentStart","agent":"a".repeat(64)});
        let bytes = || {
            std::fs::read(
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .sessions_dir()
                    .join(format!("{id}.json")),
            )
            .unwrap()
        };
        let before = bytes();
        let live = || state.sessions.lock().unwrap()[&id].info.attention.clone();
        let attention = live();
        for malformed in [
            serde_json::Value::Null,
            serde_json::json!({"kind":"SubagentStart","agent":"raw-id"}),
        ] {
            assert!(!send(native, &token, &generation, malformed)
                .await
                .into_response()
                .status()
                .is_success());
        }
        for (sid, secret, launch) in [
            ("other", token.as_str(), generation.as_str()),
            (native, "wrong", &generation),
            (native, &token, "stale"),
        ] {
            assert!(!send(sid, secret, launch, event.clone())
                .await
                .into_response()
                .status()
                .is_success());
        }
        assert_eq!(
            send(native, &token, &generation, event.clone())
                .await
                .into_response()
                .status(),
            axum::http::StatusCode::ACCEPTED
        );
        assert!(registry.claude_jobs_active(&id));
        assert_eq!(before, bytes());
        assert_eq!(attention, live());
        assert!(registry.native_id_matches(&id, "claude-code", &generation, native));
        assert_eq!(registry.epoch(&id), Some(0));
        assert!(registry.reserve_reset(&id, "claude-code", "/clear"));
        assert!(!registry.claude_jobs_active(&id));
        assert!(!send(native, &token, &generation, event)
            .await
            .into_response()
            .status()
            .is_success());
        registry.remove(&id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&id);
    }

    #[tokio::test]
    async fn claude_clear_end_is_observation_only() {
        let (_dir, state, session_id, generation, token) = claude_reset_fixture();
        let authority = crate::runtime::prompt_authority::registry();
        let send = |source: &str, native: &str, credential: &str, launch: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {credential}").parse().unwrap(),
            );
            let clear_start = source == "claude_hook";
            report_harness_session_with_headers(
                State(state.clone()),
                Path(session_id.clone()),
                headers,
                Json(HarnessSessionReportRequest {
                    harness_session_id: native.into(),
                    source: source.into(),
                    confidence: 0.98,
                    hook_fingerprint: None,
                    session_start_source: clear_start.then(|| "clear".into()),
                    session_start_event: clear_start.then(|| "SessionStart".into()),
                    prompt_hook_generation: Some(launch.into()),
                    session_start_observed_at: None,
                }),
            )
        };
        let old = "claude-before-clear";
        let new = "claude-after-clear";
        let end = "claude_clear_end";
        let bytes = || {
            std::fs::read(
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .sessions_dir()
                    .join(format!("{session_id}.json")),
            )
            .unwrap()
        };
        let before = bytes();
        for (native, secret, launch) in [
            (new, token.as_str(), generation.as_str()),
            (old, "wrong", &generation),
            (old, &token, "stale"),
        ] {
            assert!(!send(end, native, secret, launch)
                .await
                .into_response()
                .status()
                .is_success());
        }
        assert_eq!(
            send(end, old, &token, &generation)
                .await
                .into_response()
                .status(),
            axum::http::StatusCode::ACCEPTED
        );
        assert_eq!(
            send("claude_hook", new, &token, &generation)
                .await
                .into_response()
                .status(),
            axum::http::StatusCode::BAD_REQUEST
        );
        assert_eq!(before, bytes());
        assert_eq!(authority.epoch(&session_id), Some(0));
        assert!(authority.native_id_matches(&session_id, "claude-code", &generation, old));
        assert!(!authority.identity_reset_pending(&session_id));
        authority.remove(&session_id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&session_id);
    }

    #[tokio::test]
    async fn claude_reset_registration_waits_for_pty_ack_before_rebinding_metadata() {
        let (_dir, state, session_id, generation, token) = claude_reset_fixture();
        let authority = crate::runtime::prompt_authority::registry();
        assert!(authority.reserve_reset(&session_id, "claude-code", "/clear"));
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let response = report_harness_session_with_headers(
            State(state.clone()),
            Path(session_id.clone()),
            headers,
            Json(HarnessSessionReportRequest {
                harness_session_id: "claude-after-clear".into(),
                source: "claude_hook".into(),
                confidence: 0.98,
                hook_fingerprint: None,
                session_start_source: Some("clear".into()),
                session_start_event: Some("SessionStart".into()),
                prompt_hook_generation: Some(generation.clone()),
                session_start_observed_at: None,
            }),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::ACCEPTED);
        let before_ack = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(
            before_ack
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            Some("claude-before-clear")
        );
        assert_eq!(
            before_ack.observed_status.as_deref(),
            Some("waiting_for_input")
        );

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let queued_prompt = report_attention_route(
            State(state.clone()),
            Path(session_id.clone()),
            headers,
            axum::body::Bytes::from(
                serde_json::to_vec(&serde_json::json!({
                    "status":"waiting_for_input",
                    "source":"claude_hook",
                    "event":"Notification",
                    "notificationType":"permission_prompt",
                    "harnessSessionId":"claude-after-clear",
                    "promptHookGeneration":generation,
                    "cwd":"/harness-reported/after-clear"
                }))
                .unwrap(),
            ),
        )
        .await;
        assert_eq!(queued_prompt.status(), axum::http::StatusCode::ACCEPTED);

        SessionApplication::new(state.clone()).commit_prompt_identity_reset(&session_id);
        let after_ack = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(
            after_ack
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            Some("claude-after-clear")
        );
        assert_eq!(
            after_ack.observed_status.as_deref(),
            Some("waiting_for_input")
        );
        assert_eq!(after_ack.attention.as_deref(), Some("needs_you"));
        assert_eq!(
            state
                .peon
                .reported_cwd
                .read()
                .unwrap()
                .get(&session_id)
                .map(String::as_str),
            Some("/harness-reported/after-clear")
        );
        assert!(authority.reserve_reset(&session_id, "claude-code", "/clear"));
        SessionApplication::new(state.clone()).commit_prompt_identity_reset(&session_id);
        let after_reset_ack = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(
            after_reset_ack
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            None,
            "acknowledgement must retire the old resumable ID before a new lifecycle event arrives"
        );
        assert_eq!(after_reset_ack.observed_status, None);
        assert_eq!(
            state.sessions.lock().unwrap()[&session_id]
                .info
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            None,
            "the live projection must retire the same native ID"
        );
        assert_eq!(authority.epoch(&session_id), Some(2));
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let response = report_harness_session_with_headers(
            State(state.clone()),
            Path(session_id.clone()),
            headers,
            Json(HarnessSessionReportRequest {
                harness_session_id: "claude-after-second-clear".into(),
                source: "claude_hook".into(),
                confidence: 0.98,
                hook_fingerprint: None,
                session_start_source: Some("clear".into()),
                session_start_event: Some("SessionStart".into()),
                prompt_hook_generation: Some(generation.clone()),
                session_start_observed_at: None,
            }),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::ACCEPTED);
        let after_delayed_lifecycle = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(
            after_delayed_lifecycle
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            Some("claude-after-second-clear")
        );
        assert!(authority.native_id_matches(
            &session_id,
            "claude-code",
            &generation,
            "claude-after-second-clear",
        ));
        authority.remove(&session_id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&session_id);
    }

    #[tokio::test]
    async fn copilot_prompt_queued_before_reset_ack_survives_reset_input_sequence() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = format!("copilot-reset-queued-{}", uuid::Uuid::new_v4().simple());
        let generation = "9".repeat(64);
        let token = "8".repeat(64);
        let mut session = test_session_metadata(
            &session_id,
            "Copilot",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "copilot".into();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        session.metadata_source = "peon".into();
        session.observed_status = Some("working".into());
        session.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("copilot-before-new".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        let mut handle = attention_test_handle(&session_id, dir.path());
        handle.info.harness = Some("copilot".into());
        handle.info.harness_id = Some("copilot".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.clone(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(&session_id, token.clone());
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue(&session_id, "copilot", &generation);
        assert_eq!(
            authority.register_native_id(
                &session_id,
                "copilot",
                &generation,
                "copilot-before-new",
                false,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Bound
        );
        assert!(SessionApplication::new(state.clone())
            .prepare_prompt_identity_reset(&session_id, "/new"));

        let event_time = chrono::Utc::now() + chrono::Duration::seconds(2);
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let lifecycle = report_harness_session_with_headers(
            State(state.clone()),
            Path(session_id.clone()),
            headers.clone(),
            Json(HarnessSessionReportRequest {
                harness_session_id: "copilot-after-new".into(),
                source: "copilot_hook".into(),
                confidence: 0.98,
                hook_fingerprint: None,
                session_start_source: Some("new".into()),
                session_start_event: Some("sessionStart".into()),
                prompt_hook_generation: Some(generation.clone()),
                session_start_observed_at: Some(
                    event_time.to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
                ),
            }),
        )
        .await
        .into_response();
        assert_eq!(lifecycle.status(), axum::http::StatusCode::ACCEPTED);

        let prompt = report_attention_route(
            State(state.clone()),
            Path(session_id.clone()),
            headers,
            axum::body::Bytes::from(
                serde_json::to_vec(&serde_json::json!({
                    "status":"waiting_for_input",
                    "source":"copilot_hook",
                    "event":"notification",
                    "notificationType":"permission_prompt",
                    "harnessSessionId":"copilot-after-new",
                    "promptHookGeneration":generation,
                    "observedAt":event_time.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
                }))
                .unwrap(),
            ),
        )
        .await;
        assert_eq!(prompt.status(), axum::http::StatusCode::ACCEPTED);

        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(&session_id)
            .unwrap()
            .runtime
            .accepted_input_at = Some(event_time + chrono::Duration::seconds(1));
        SessionApplication::new(state.clone()).commit_prompt_identity_reset(&session_id);

        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        authority.remove(&session_id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&session_id);
    }

    #[tokio::test]
    async fn harness_session_report_returns_not_found_for_unknown_session() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = report_harness_session(
            State(state),
            Path("missing".into()),
            Json(HarnessSessionReportRequest {
                harness_session_id: "native-123".into(),
                source: "test".into(),
                confidence: 0.9,
                hook_fingerprint: None,
                session_start_source: None,
                session_start_event: None,
                prompt_hook_generation: None,
                session_start_observed_at: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
    }

    #[derive(Clone, Default)]
    struct LogCapture {
        output: Arc<Mutex<Vec<u8>>>,
    }

    impl Write for LogCapture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.output.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogCapture {
        type Writer = Self;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    #[tokio::test]
    async fn harness_session_report_logs_codex_observation_recording_failures() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let mut session = test_session_metadata(
            "known-non-codex",
            "Known",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);

        let capture = LogCapture::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(capture.clone())
            .finish();
        let _default = tracing::subscriber::set_default(subscriber);

        let response = report_harness_session(
            State(state),
            Path("known-non-codex".into()),
            Json(HarnessSessionReportRequest {
                harness_session_id: "native-123".into(),
                source: "codex_hook".into(),
                confidence: 0.98,
                hook_fingerprint: Some("a".repeat(64)),
                session_start_source: None,
                session_start_event: None,
                prompt_hook_generation: None,
                session_start_observed_at: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let logs = String::from_utf8(capture.output.lock().unwrap().clone()).unwrap();
        assert!(
            logs.contains("failed to record Codex hook observation"),
            "{logs}"
        );
        assert!(logs.contains("session_id=known-non-codex"), "{logs}");
    }

    #[tokio::test]
    async fn harness_session_report_writes_metadata_for_known_session() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let mut workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_mut().unwrap();
            ws.lease = Some(Arc::new(
                crate::workspace_runtime::WorkspaceLease::acquire(&ws.metadata.root_path())
                    .unwrap(),
            ));
        }
        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: "known".into(),
                    label: "Known".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "codex".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "active".into(),
                    lifecycle: "alive".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: None,
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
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
                    created_at: "now".into(),
                    last_activity: "now".into(),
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
                });
        }

        let response = report_harness_session(
            State(state.clone()),
            Path("known".into()),
            Json(HarnessSessionReportRequest {
                harness_session_id: "native-123".into(),
                source: "codex_hook".into(),
                confidence: 0.98,
                hook_fingerprint: Some("a".repeat(64)),
                session_start_source: None,
                session_start_event: None,
                prompt_hook_generation: None,
                session_start_observed_at: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let ws = state.workspace.lock().unwrap();
        let updated = ws.as_ref().unwrap().metadata.read_session("known").unwrap();
        assert_eq!(
            ws.as_ref()
                .unwrap()
                .metadata
                .read_codex_hook_observation()
                .unwrap()
                .fingerprint,
            "a".repeat(64)
        );
        assert_eq!(
            updated
                .resume
                .as_ref()
                .and_then(|r| r.harness_session_id.as_deref()),
            Some("native-123"),
        );
    }

    #[tokio::test]
    async fn codex_mailbox_report_uses_authenticated_harness_session_merge() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "mailbox-codex";
        let mut session = test_session_metadata(
            id,
            "Codex mailbox",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "codex".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        let mut handle = attention_test_handle(id, dir.path());
        handle.info.harness = Some("codex".into());
        handle.info.harness_id = Some("codex".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        let runtime_generation = handle.runtime.run_generation();
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let token = "mailbox-capability";
        crate::runtime::terminal_runtime::set_workflow_report_token(id, token.into());
        crate::runtime::terminal_runtime::clear_workflow_report_token(id);
        let revoked_token_outcome =
            crate::session_application::harness_reporting::report_harness_session_from_local_relay(
                state.clone(),
                id.to_string(),
                HarnessSessionReportRequest {
                    harness_session_id: "revoked-native-id".into(),
                    source: "codex_hook".into(),
                    confidence: 0.98,
                    hook_fingerprint: Some("a".repeat(64)),
                    session_start_source: None,
                    session_start_event: None,
                    prompt_hook_generation: None,
                    session_start_observed_at: None,
                },
                token,
                None,
            )
            .await;
        assert_eq!(
            revoked_token_outcome,
            crate::session_application::harness_reporting::HarnessReportOutcome::Unauthorized,
            "the local relay must reject a capability revoked during mailbox scanning"
        );
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap()
            .resume
            .is_none());
        crate::runtime::terminal_runtime::set_workflow_report_token(id, token.into());
        let relay = crate::runtime::codex_hook_report_relay::CodexHookReportRelay::new().unwrap();
        let report_path = relay
            .mailbox_path()
            .join(format!("{}.json", uuid::Uuid::new_v4().simple()));
        std::fs::write(
            &report_path,
            serde_json::json!({
                "report": {
                    "harnessSessionId": "native-mailbox-123",
                    "source": "codex_hook",
                    "confidence": 0.98,
                    "hookFingerprint": "a".repeat(64)
                }
            })
            .to_string(),
        )
        .unwrap();
        let malformed_path = relay
            .mailbox_path()
            .join(format!("{}.json", uuid::Uuid::new_v4().simple()));
        std::fs::write(&malformed_path, b"not json").unwrap();
        let oversized_path = relay
            .mailbox_path()
            .join(format!("{}.json", uuid::Uuid::new_v4().simple()));
        std::fs::write(&oversized_path, vec![b'x'; 4097]).unwrap();
        let wrong_source_path = relay
            .mailbox_path()
            .join(format!("{}.json", uuid::Uuid::new_v4().simple()));
        std::fs::write(
            &wrong_source_path,
            serde_json::json!({
                "report": {
                    "harnessSessionId": "forged-native-id",
                    "source": "claude_hook",
                    "confidence": 0.98,
                    "hookFingerprint": "a".repeat(64)
                }
            })
            .to_string(),
        )
        .unwrap();
        let missing_fingerprint_path = relay
            .mailbox_path()
            .join(format!("{}.json", uuid::Uuid::new_v4().simple()));
        std::fs::write(
            &missing_fingerprint_path,
            serde_json::json!({
                "report": {
                    "harnessSessionId": "forged-native-id",
                    "source": "codex_hook",
                    "confidence": 0.98
                }
            })
            .to_string(),
        )
        .unwrap();

        let unauthorized = relay
            .consume_ready(state.clone(), id, "wrong-capability", runtime_generation)
            .await;
        assert_eq!(unauthorized.reports_accepted, 0);
        assert!(
            report_path.exists(),
            "an unauthorized consumer leaves reports untouched"
        );
        let stale = relay
            .consume_ready(state.clone(), id, token, runtime_generation + 1)
            .await;
        assert_eq!(stale.reports_consumed, 0);
        assert!(
            report_path.exists(),
            "a stale runtime leaves reports untouched"
        );

        #[cfg(unix)]
        let (mailbox_path, moved_mailbox, outside_report, _outside_parent) = {
            use std::os::unix::fs::symlink;

            let outside_parent = tempfile::tempdir().unwrap();
            let outside_directory = outside_parent.path().join("outside");
            std::fs::create_dir(&outside_directory).unwrap();
            let outside_report =
                outside_directory.join(format!("{}.json", uuid::Uuid::new_v4().simple()));
            std::fs::write(
                &outside_report,
                serde_json::json!({
                    "report": {
                        "harnessSessionId": "outside-directory-id",
                        "source": "codex_hook",
                        "confidence": 0.98,
                        "hookFingerprint": "a".repeat(64)
                    }
                })
                .to_string(),
            )
            .unwrap();
            let mailbox_path = relay.mailbox_path().to_path_buf();
            let moved_mailbox = outside_parent.path().join("moved-mailbox");
            std::fs::rename(&mailbox_path, &moved_mailbox).unwrap();
            symlink(outside_directory, &mailbox_path).unwrap();
            (mailbox_path, moved_mailbox, outside_report, outside_parent)
        };

        let outcome = relay
            .consume_ready(state.clone(), id, token, runtime_generation)
            .await;

        #[cfg(unix)]
        {
            std::fs::remove_file(&mailbox_path).unwrap();
            std::fs::rename(&moved_mailbox, &mailbox_path).unwrap();
            assert!(
                outside_report.exists(),
                "the relay must not consume or remove files from a replacement directory"
            );
        }

        assert_eq!(outcome.reports_accepted, 1);
        assert_eq!(outcome.reports_consumed, 5);
        assert!(
            !report_path.exists()
                && !malformed_path.exists()
                && !oversized_path.exists()
                && !wrong_source_path.exists()
                && !missing_fingerprint_path.exists(),
            "each examined report is removed after one processing attempt"
        );
        let workspace = state.workspace.lock().unwrap();
        let updated = workspace
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(
            updated
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            Some("native-mailbox-123")
        );
        crate::runtime::terminal_runtime::clear_workflow_report_token(id);
    }

    #[tokio::test]
    async fn ignored_codex_identity_change_still_records_hook_fingerprint() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let mut workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_mut().unwrap();
            ws.lease = Some(Arc::new(
                crate::workspace_runtime::WorkspaceLease::acquire(&ws.metadata.root_path())
                    .unwrap(),
            ));
        }
        let fingerprint = "b".repeat(64);
        let mut session = test_session_metadata(
            "known-codex",
            "Known",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "codex".into();
        session.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("original-native-id".into()),
            latest_fallback: false,
            last_seen_at: Some("before".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);

        let response = report_harness_session(
            State(state.clone()),
            Path("known-codex".into()),
            Json(HarnessSessionReportRequest {
                harness_session_id: "nested-native-id".into(),
                source: "codex_hook".into(),
                confidence: 0.98,
                hook_fingerprint: Some(fingerprint.clone()),
                session_start_source: None,
                session_start_event: None,
                prompt_hook_generation: None,
                session_start_observed_at: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let ws = state.workspace.lock().unwrap();
        let workspace = ws.as_ref().unwrap();
        let updated = workspace.metadata.read_session("known-codex").unwrap();
        assert_eq!(
            updated
                .resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
            Some("original-native-id"),
        );
        assert_eq!(
            workspace
                .metadata
                .read_codex_hook_observation()
                .unwrap()
                .fingerprint,
            fingerprint,
        );
    }

    #[tokio::test]
    async fn harness_session_report_keeps_resume_memory_in_sync_for_later_status_updates() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "live-known".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let resume = harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestCwd,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        };

        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    harness_id: Some("opencode".into()),
                    harness: Some("opencode".into()),
                    metadata_source: Some("process".into()),
                    metadata_confidence: Some(1.0),
                    resume_strategy: harness::ResumeStrategy::LatestCwd,
                    resume: Some(resume.clone()),
                    ..test_session_info(
                        session_id.clone(),
                        "Known",
                        dir.path().display().to_string(),
                        "running",
                        "before",
                    )
                },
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

        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: session_id.clone(),
                    label: "Known".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "opencode".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "active".into(),
                    lifecycle: "alive".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: None,
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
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
                    created_at: "before".into(),
                    last_activity: "before".into(),
                    last_output_at: None,
                    metadata_source: "process".into(),
                    metadata_confidence: 1.0,
                    repo_root: None,
                    branch: None,
                    dirty: None,
                    changed_files: None,
                    is_worktree: None,
                    resume: Some(resume),
                    resume_options: vec![],
                    harness_session_id_source: None,
                    harness_session_id_confidence: None,
                    harness_session_id_captured_at: None,
                    resumed_from: None,
                    continuation_lineage: None,
                    last_user_input: None,
                });
        }

        let response = report_harness_session(
            State(state.clone()),
            Path(session_id.clone()),
            Json(HarnessSessionReportRequest {
                harness_session_id: "native-123".into(),
                source: "opencode_env".into(),
                confidence: 0.98,
                hook_fingerprint: None,
                session_start_source: None,
                session_start_event: None,
                prompt_hook_generation: None,
                session_start_observed_at: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        set_session_status(&state, &session_id, "ended").await;

        let ws = state.workspace.lock().unwrap();
        let updated = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        let updated_resume = updated.resume.unwrap();
        assert_eq!(
            updated_resume.harness_session_id.as_deref(),
            Some("native-123")
        );
        assert_ne!(updated_resume.last_seen_at.as_deref(), Some("before"));
    }

    #[tokio::test]
    async fn resume_session_replaces_unattached_ended_stale_handle() {
        #[cfg(unix)]
        use crate::test_support::make_test_executable;
        use crate::test_support::FakePath;

        let dir = tempfile::tempdir().unwrap();
        let fake_bin_dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        let _opencode = {
            let path = fake_bin_dir.path().join("opencode");
            std::fs::write(&path, "#!/bin/sh\nexec sleep 30\n").unwrap();
            make_test_executable(&path);
            path
        };
        #[cfg(windows)]
        let _opencode = {
            let path = fake_bin_dir.path().join("opencode.cmd");
            std::fs::write(
                &path,
                "@echo off\r\n%ComSpec% /c timeout /T 30 /NOBREAK >nul\r\n",
            )
            .unwrap();
            path
        };
        let _fake_path = FakePath::prepend(fake_bin_dir.path());

        let state = test_app_state_with_workspace(dir.path());
        let session_id = "resume-stale-ended".to_string();
        let resume = harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestCwd,
            harness_session_id: Some("previous-native-id".into()),
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        };
        let (kill_tx, _) = tokio::sync::watch::channel(false);

        let mut info = test_session_info(
            session_id.clone(),
            "Resume Stale Ended",
            dir.path().display().to_string(),
            "running",
            "before",
        );
        info.harness_id = Some("opencode".into());
        info.harness = Some("opencode".into());
        info.resume_strategy = harness::ResumeStrategy::LatestCwd;
        info.resume = Some(resume.clone());
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info,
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

        let mut metadata = test_session_metadata(
            session_id.clone(),
            "Resume Stale Ended",
            dir.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        metadata.startup_failure = Some(crate::startup_failure::StartupFailure::new(
            crate::startup_failure::StartupFailureCode::ProcessSpawnFailed,
            crate::startup_failure::StartupOperation::Launch,
        ));
        metadata.harness = "opencode".into();
        metadata.lifecycle_phase = "ended".into();
        metadata.lifecycle = "ended".into();
        metadata.resume = Some(resume);
        metadata.harness_session_id_source = Some("opencode_env".into());
        metadata.harness_session_id_confidence = Some(1.0);
        metadata.harness_session_id_captured_at = Some("before".into());
        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref().unwrap().metadata.write_session(&metadata);
        }
        state.peon.diagnostics.write().unwrap().insert(
            session_id.clone(),
            crate::PeonDiagnosticEntry {
                snapshot: test_peon_diagnostics(),
                attempt_generation: 1,
                runtime_identity: None,
                privacy_blocked_retry_after: None,
            },
        );

        let router = axum::Router::new()
            .route("/sessions/:id/resume", axum::routing::post(resume_session))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let response = reqwest::Client::new()
            .post(format!("http://{address}/sessions/{session_id}/resume"))
            .json(&serde_json::json!({"strategy":"latest_repo"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert!(state.sessions.lock().unwrap()[&session_id]
            .info
            .startup_failure
            .is_none());
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap()
            .startup_failure
            .is_none());
        let bytes = response.bytes().await.unwrap();
        server.abort();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["resumeStrategy"], "latest_repo");
        assert!(
            body["resume"].get("harnessSessionId").is_none(),
            "fallback must not retain the previous conversation ID"
        );
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert!(stored.resume.unwrap().harness_session_id.is_none());
        assert!(stored.harness_session_id_source.is_none());
        assert!(stored.harness_session_id_confidence.is_none());
        assert!(stored.harness_session_id_captured_at.is_none());
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .merge_harness_session_report(
                    &session_id,
                    &metadata::HarnessSessionReport {
                        harness_session_id: "actual-fallback-id".into(),
                        source: "opencode_env".into(),
                        confidence: 0.98,
                    },
                    "later"
                ),
            metadata::HarnessSessionMergeResult::Accepted
        );

        assert_eq!(body["peonDiagnostics"]["schedulerState"], "completed");
        assert_eq!(body["peonDiagnostics"]["observationCount"], 0);
        assert!(state.sessions.lock().unwrap()[&session_id].resume_in_progress);

        crate::runtime::session_runtime::send_runtime_command(
            &state,
            &session_id,
            crate::runtime::session_runtime::RuntimeCommand::Kill,
        )
        .await
        .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if !state.sessions.lock().unwrap()[&session_id].resume_in_progress {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("terminal finalization clears the runtime claim");
        assert_eq!(body["sessionState"], "active");
        assert!(body["sessionActionToken"]
            .as_str()
            .is_some_and(|token| !token.is_empty()));
    }

    #[tokio::test]
    async fn cancelled_resume_after_spawn_keeps_live_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let (program, args) = if cfg!(windows) {
            (
                "cmd.exe".to_string(),
                vec!["/C".to_string(), "timeout /T 5 /NOBREAK".to_string()],
            )
        } else {
            (
                "sh".to_string(),
                vec!["-c".to_string(), "exec sleep 5".to_string()],
            )
        };
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                let override_patch = document.overrides.entry("opencode".into()).or_default();
                override_patch.resume = Some(Some(harness::definition::ResumePatch {
                    latest_cwd: Some(Some(harness::CommandTemplate {
                        command: program,
                        args,
                    })),
                    ..Default::default()
                }));
                Ok(())
            })
            .unwrap();

        let session_id = "resume-cancelled-after-spawn".to_string();
        let resume = harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestCwd,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        };
        let mut metadata = test_session_metadata(
            session_id.clone(),
            "Cancelled Resume",
            dir.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        metadata.harness = "opencode".into();
        metadata.lifecycle_phase = "ended".into();
        metadata.lifecycle = "dead".into();
        metadata.resume = Some(resume);
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&metadata);
            ws.metadata.write_terminal_size(&session_id, 120, 40);
        }

        let (startup_checked, resume_startup) =
            crate::runtime::session_runtime::pause_startup_after_ending_check(session_id.clone());
        let task = tokio::spawn(resume_session(
            State(state.clone()),
            Path(session_id.clone()),
            axum::body::Bytes::new(),
        ));
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if state.session_pids.lock().unwrap().contains_key(&session_id) {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("resumed child reaches the PTY spawn boundary");
        startup_checked.await.unwrap();

        task.abort();
        assert!(matches!(task.await, Err(error) if error.is_cancelled()));
        let _ = resume_startup.send(());

        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let active =
                    state
                        .sessions
                        .lock()
                        .unwrap()
                        .get(&session_id)
                        .is_some_and(|handle| {
                            handle.info.status == "running"
                                && handle.info.lifecycle_phase == "active"
                        });
                if active {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("detached startup continues after request cancellation");

        let replacement_generation = state.sessions.lock().unwrap()[&session_id]
            .runtime
            .run_generation();
        assert!(state.sessions.lock().unwrap()[&session_id].resume_in_progress);
        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        assert_ne!(
            ws.metadata.read_session(&session_id).unwrap().status,
            "ended"
        );
        assert_eq!(ws.metadata.read_terminal_size(&session_id), None);
        drop(ws_guard);

        crate::runtime::session_runtime::send_runtime_command(
            &state,
            &session_id,
            crate::runtime::session_runtime::RuntimeCommand::Kill,
        )
        .await
        .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if state
                    .sessions
                    .lock()
                    .unwrap()
                    .get(&session_id)
                    .is_some_and(|handle| !handle.resume_in_progress)
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("terminal finalization releases the replacement claim");
        assert_eq!(
            state.sessions.lock().unwrap()[&session_id]
                .runtime
                .run_generation(),
            replacement_generation
        );
    }

    #[tokio::test]
    async fn delete_during_startup_finalizes_same_generation() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let (program, args) = if cfg!(windows) {
            (
                "cmd.exe".to_string(),
                vec!["/C".to_string(), "timeout /T 30 /NOBREAK".to_string()],
            )
        } else {
            (
                "sh".to_string(),
                vec!["-c".to_string(), "exec sleep 30".to_string()],
            )
        };
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                let override_patch = document.overrides.entry("opencode".into()).or_default();
                override_patch.resume = Some(Some(harness::definition::ResumePatch {
                    latest_cwd: Some(Some(harness::CommandTemplate {
                        command: program,
                        args,
                    })),
                    ..Default::default()
                }));
                Ok(())
            })
            .unwrap();

        let session_id = "delete-during-startup".to_string();
        let resume = harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestCwd,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        };
        let mut metadata = test_session_metadata(
            session_id.clone(),
            "Delete During Startup",
            dir.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        metadata.harness = "opencode".into();
        metadata.lifecycle_phase = "ended".into();
        metadata.lifecycle = "dead".into();
        metadata.resume = Some(resume);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let (checked_rx, resume_tx) =
            crate::runtime::session_runtime::pause_startup_after_ending_check(session_id.clone());
        let resume_task = tokio::spawn(resume_session(
            State(state.clone()),
            Path(session_id.clone()),
            axum::body::Bytes::new(),
        ));
        tokio::time::timeout(std::time::Duration::from_secs(5), checked_rx)
            .await
            .expect("startup reaches the post-check transition gap")
            .expect("startup test hook remains installed");
        assert!(state
            .sessions
            .lock()
            .unwrap()
            .live_ids()
            .contains(&session_id));

        let response = delete_session(State(state.clone()), Path(session_id.clone()))
            .await
            .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        resume_tx
            .send(())
            .expect("startup is waiting to attempt the running transition");

        let response = tokio::time::timeout(std::time::Duration::from_secs(5), resume_task)
            .await
            .expect("startup request returns after its generation is finalized")
            .expect("startup task does not panic");
        assert_eq!(
            response.into_response().status(),
            axum::http::StatusCode::CONFLICT
        );

        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let finalized =
                    state
                        .sessions
                        .lock()
                        .unwrap()
                        .get(&session_id)
                        .is_some_and(|handle| {
                            handle.info.status == "killed"
                                && handle.info.lifecycle_phase == "ended"
                                && !handle.resume_in_progress
                        });
                if finalized {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("deleted startup generation is finalized");
        assert!(!state
            .sessions
            .lock()
            .unwrap()
            .live_ids()
            .contains(&session_id));

        let metadata = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(metadata.status, "killed");
        assert_eq!(metadata.lifecycle_phase, "ended");
        assert!(!state.session_pids.lock().unwrap().contains_key(&session_id));
        assert!(!state
            .peon
            .last_output
            .read()
            .unwrap()
            .contains_key(&session_id));
    }

    #[tokio::test]
    async fn resume_session_startup_failure_eventually_clears_runtime_claim() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                let override_patch = document.overrides.entry("opencode".into()).or_default();
                override_patch.resume = Some(Some(harness::definition::ResumePatch {
                    latest_cwd: Some(Some(harness::CommandTemplate {
                        command: "orkworks-resume-command-that-does-not-exist".into(),
                        args: vec![],
                    })),
                    ..Default::default()
                }));
                Ok(())
            })
            .unwrap();
        let session_id = "resume-startup-failure".to_string();
        let resume = harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestCwd,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        };
        let mut metadata = test_session_metadata(
            session_id.clone(),
            "Resume Startup Failure",
            dir.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        metadata.harness = "opencode".into();
        metadata.lifecycle_phase = "ended".into();
        metadata.lifecycle = "dead".into();
        metadata.resume = Some(resume);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let response = resume_session(
            State(state.clone()),
            Path(session_id.clone()),
            axum::body::Bytes::new(),
        )
        .await
        .into_response();

        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        );
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let claim_cleared = state
                    .sessions
                    .lock()
                    .unwrap()
                    .get(&session_id)
                    .is_some_and(|handle| !handle.resume_in_progress);
                if claim_cleared {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("startup-failure finalization clears the runtime claim");
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(sessions[&session_id].info.status, "error");
        assert_eq!(sessions[&session_id].info.lifecycle_phase, "ended");
        assert!(!sessions[&session_id].resume_in_progress);
    }

    #[test]
    fn resume_admission_installs_one_claimed_runtime_after_both_callers_observe_ended_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "resume-no-handle-concurrent".to_string();
        let mut metadata = test_session_metadata(
            &session_id,
            "Concurrent Resume",
            dir.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        metadata.lifecycle_phase = "ended".into();
        metadata.lifecycle = "dead".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let barrier = Arc::new(std::sync::Barrier::new(3));
        let mut callers = Vec::new();

        for _ in 0..2 {
            let state = state.clone();
            let session_id = session_id.clone();
            let cwd = dir.path().to_path_buf();
            let barrier = barrier.clone();
            callers.push(std::thread::spawn(move || {
                // Both request paths have already read the same ended metadata
                // before either is allowed to enter atomic admission.
                let metadata_ended = true;
                let replacement = attention_test_handle(&session_id, &cwd);
                barrier.wait();
                try_install_claimed_resume_handle(
                    &state,
                    &session_id,
                    replacement,
                    metadata_ended,
                    None,
                )
            }));
        }

        barrier.wait();
        let results = callers
            .into_iter()
            .map(|caller| caller.join().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(results.iter().filter(|result| result.is_err()).count(), 1);
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(sessions.len(), 1);
        assert!(sessions.contains_key(&session_id));
        assert!(sessions[&session_id].resume_in_progress);
    }

    #[test]
    fn resume_admission_rejects_a_stale_observation_after_the_first_claim_finishes() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "resume-stale-observation";

        let mut metadata = test_session_metadata(
            session_id,
            "Stale Resume",
            dir.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        metadata.lifecycle_phase = "ended".into();
        metadata.lifecycle = "dead".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let mut old_handle = attention_test_handle(session_id, dir.path());
        old_handle.info.status = "ended".into();
        old_handle.info.lifecycle_phase = "ended".into();
        old_handle.info.lifecycle = "dead".into();
        let observed_generation = old_handle.runtime.run_generation();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.to_string(), old_handle);

        let first = try_install_claimed_resume_handle(
            &state,
            session_id,
            attention_test_handle(session_id, dir.path()),
            true,
            Some(observed_generation),
        )
        .unwrap();
        first.commit();

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.resume_in_progress = false;
            handle.info.status = "ended".into();
            handle.info.lifecycle_phase = "ended".into();
            handle.info.lifecycle = "dead".into();
        }

        let second = try_install_claimed_resume_handle(
            &state,
            session_id,
            attention_test_handle(session_id, dir.path()),
            true,
            Some(observed_generation),
        );

        assert!(second.is_err());
    }

    #[tokio::test]
    async fn late_old_runtime_exit_is_a_noop_after_resume_replaces_its_generation() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "resume-generation-replacement";
        let mut metadata = test_session_metadata(
            session_id,
            "Replacement",
            dir.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        metadata.lifecycle_phase = "ended".into();
        metadata.lifecycle = "dead".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        let old_handle = attention_test_handle(session_id, dir.path());
        let old_generation = old_handle.runtime.run_generation();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.to_string(), old_handle);

        let replacement = attention_test_handle(session_id, dir.path());
        let admission = try_install_claimed_resume_handle(
            &state,
            session_id,
            replacement,
            true,
            Some(old_generation),
        )
        .unwrap();
        let replacement_generation = admission.generation();
        admission.commit();
        assert!(replacement_generation > old_generation);

        let mut metadata = test_session_metadata(
            session_id,
            "Replacement",
            dir.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);
        state
            .session_pids
            .lock()
            .unwrap()
            .insert(session_id.to_string(), 4242);
        state
            .peon
            .last_output
            .write()
            .unwrap()
            .insert(session_id.to_string(), tokio::time::Instant::now());
        state
            .peon
            .last_inference
            .write()
            .unwrap()
            .insert(session_id.to_string(), "replacement inference".into());
        state
            .peon
            .input_buf
            .write()
            .unwrap()
            .insert(session_id.to_string(), "replacement input".into());

        assert!(
            !crate::runtime::session_runtime::handle_runtime_exit(
                &state,
                session_id,
                old_generation,
                "ended",
            )
            .await
        );
        tokio::task::yield_now().await;

        let sessions = state.sessions.lock().unwrap();
        let replacement = &sessions[session_id];
        assert_eq!(replacement.runtime.run_generation(), replacement_generation);
        assert_eq!(replacement.info.status, "running");
        assert_eq!(replacement.info.lifecycle_phase, "active");
        assert!(replacement.resume_in_progress);
        drop(sessions);
        assert_eq!(state.session_pids.lock().unwrap()[session_id], 4242);
        assert!(state
            .peon
            .last_output
            .read()
            .unwrap()
            .contains_key(session_id));
        assert_eq!(
            state.peon.last_inference.read().unwrap()[session_id],
            "replacement inference"
        );
        assert_eq!(
            state.peon.input_buf.read().unwrap()[session_id],
            "replacement input"
        );
        let persisted = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(persisted.status, "running");
        assert_eq!(persisted.lifecycle_phase, "active");

        // A finalizer that was already scheduled by the old generation must
        // also be harmless if the replacement independently enters ending.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let replacement = sessions.get_mut(session_id).unwrap();
            replacement.info.lifecycle_phase = "ending".into();
            replacement.info.lifecycle = "stopping".into();
        }
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            let mut ending = ws.metadata.read_session(session_id).unwrap();
            ending.lifecycle_phase = "ending".into();
            ending.lifecycle = "stopping".into();
            ending.pending_terminal_status = Some("killed".into());
            ws.metadata.write_session(&ending);
        }
        crate::runtime::terminal_runtime::finalize_session_ending(
            state.clone(),
            session_id.to_string(),
            old_generation,
            "ended".into(),
        )
        .await;
        let sessions = state.sessions.lock().unwrap();
        let replacement = &sessions[session_id];
        assert_eq!(replacement.runtime.run_generation(), replacement_generation);
        assert_eq!(replacement.info.lifecycle_phase, "ending");
        assert!(replacement.resume_in_progress);
        drop(sessions);
        let persisted = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(persisted.lifecycle_phase, "ending");
        assert_eq!(persisted.pending_terminal_status.as_deref(), Some("killed"));
    }

    #[test]
    fn cancelled_resume_admission_restores_prior_runtime_and_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "resume-cancelled-admission";
        let mut old_handle = attention_test_handle(session_id, dir.path());
        old_handle.info.status = "ended".into();
        old_handle.info.lifecycle_phase = "ended".into();
        old_handle.info.lifecycle = "dead".into();
        let old_generation = old_handle.runtime.run_generation();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.to_string(), old_handle);

        let mut metadata = test_session_metadata(
            session_id,
            "Prior Runtime",
            dir.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        metadata.lifecycle_phase = "ended".into();
        metadata.lifecycle = "dead".into();
        metadata.harness_session_id_source = Some("claude_hook".into());
        metadata.harness_session_id_confidence = Some(1.0);
        metadata.harness_session_id_captured_at = Some("before".into());
        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        ws.metadata.write_session(&metadata);
        ws.metadata.write_terminal_size(session_id, 120, 40);
        drop(ws_guard);

        let replacement = attention_test_handle(session_id, dir.path());
        let mut admission = try_install_claimed_resume_handle(
            &state,
            session_id,
            replacement,
            true,
            Some(old_generation),
        )
        .unwrap();
        assert!(state
            .sessions
            .lock()
            .unwrap()
            .live_ids()
            .contains(session_id));
        admission.arm_rollback(dir.path().to_path_buf(), metadata.clone(), Some((120, 40)));
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            let mut creating = metadata.clone();
            creating.status = "creating".into();
            creating.lifecycle_phase = "creating".into();
            creating.harness_session_id_source = None;
            creating.harness_session_id_confidence = None;
            creating.harness_session_id_captured_at = None;
            ws.metadata.write_session(&creating);
            ws.metadata.clear_terminal_size(session_id);
        }

        // Dropping the request future drops its admission guard.
        drop(admission);

        let sessions = state.sessions.lock().unwrap();
        let restored = &sessions[session_id];
        assert_eq!(restored.runtime.run_generation(), old_generation);
        assert_eq!(restored.info.lifecycle_phase, "ended");
        assert!(!sessions.live_ids().contains(session_id));
        assert!(!restored.resume_in_progress);
        drop(sessions);
        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        let restored_metadata = ws.metadata.read_session(session_id).unwrap();
        assert_eq!(
            restored_metadata.harness_session_id_source,
            metadata.harness_session_id_source
        );
        assert_eq!(
            restored_metadata.harness_session_id_confidence,
            metadata.harness_session_id_confidence
        );
        assert_eq!(
            restored_metadata.harness_session_id_captured_at,
            metadata.harness_session_id_captured_at
        );
        assert_eq!(restored_metadata.status, "ended");
        assert_eq!(restored_metadata.lifecycle_phase, "ended");
        assert_eq!(ws.metadata.read_terminal_size(session_id), Some((120, 40)));
    }

    #[test]
    fn cancelled_resume_does_not_overwrite_newer_generation_metadata_between_rollback_stages() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "resume-cancelled-interleaving";
        let mut old_handle = attention_test_handle(session_id, dir.path());
        old_handle.info.status = "ended".into();
        old_handle.info.lifecycle_phase = "ended".into();
        old_handle.info.lifecycle = "dead".into();
        let old_generation = old_handle.runtime.run_generation();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.to_string(), old_handle);

        let mut old_metadata = test_session_metadata(
            session_id,
            "Prior Runtime",
            dir.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        old_metadata.lifecycle_phase = "ended".into();
        old_metadata.lifecycle = "dead".into();
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&old_metadata);
            ws.metadata.write_terminal_size(session_id, 120, 40);
        }

        let replacement = attention_test_handle(session_id, dir.path());
        let mut cancelled_admission = try_install_claimed_resume_handle(
            &state,
            session_id,
            replacement,
            true,
            Some(old_generation),
        )
        .unwrap();
        cancelled_admission.arm_rollback(
            dir.path().to_path_buf(),
            old_metadata.clone(),
            Some((120, 40)),
        );
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            let mut creating = old_metadata.clone();
            creating.status = "creating".into();
            creating.lifecycle_phase = "creating".into();
            creating.lifecycle = "creating".into();
            ws.metadata.write_session(&creating);
            ws.metadata.clear_terminal_size(session_id);
        }

        // Hold the workspace lock so cancellation must pause after restoring
        // the prior handle and before attempting its persisted rollback.
        let ws_guard = state.workspace.lock().unwrap();
        let drop_thread = std::thread::spawn(move || drop(cancelled_admission));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let restored = state
                .sessions
                .lock()
                .unwrap()
                .get(session_id)
                .is_some_and(|handle| handle.runtime.run_generation() == old_generation);
            if restored {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "cancelled admission did not restore its prior handle"
            );
            std::thread::yield_now();
        }

        // Resume admission now also checks organization under the workspace
        // lock. Inject the competing generation at the registry seam here:
        // re-entering admission while this fixture owns workspace would block
        // instead of exercising the rollback's generation revalidation.
        let newer_handle = attention_test_handle(session_id, dir.path());
        let newer_generation = newer_handle.runtime.run_generation();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.into(), newer_handle);
        let ws = ws_guard.as_ref().unwrap();
        let mut newer_metadata = old_metadata.clone();
        newer_metadata.label = "Newer Runtime".into();
        newer_metadata.status = "running".into();
        newer_metadata.lifecycle_phase = "active".into();
        newer_metadata.lifecycle = "alive".into();
        ws.metadata.write_session(&newer_metadata);
        ws.metadata.write_terminal_size(session_id, 150, 50);
        drop(ws_guard);
        drop_thread.join().unwrap();

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[session_id].runtime.run_generation(),
            newer_generation
        );
        drop(sessions);
        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        let persisted = ws.metadata.read_session(session_id).unwrap();
        assert_eq!(persisted.label, "Newer Runtime");
        assert_eq!(persisted.status, "running");
        assert_eq!(persisted.lifecycle_phase, "active");
        assert_eq!(ws.metadata.read_terminal_size(session_id), Some((150, 50)));
    }

    #[test]
    fn resume_admission_rejects_active_metadata_without_a_session_handle() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "resume-no-handle-active-metadata";
        let replacement = attention_test_handle(session_id, dir.path());

        let result =
            try_install_claimed_resume_handle(&state, session_id, replacement, false, None);

        assert!(result.is_err());
        assert!(!state.sessions.lock().unwrap().contains_key(session_id));
    }

    #[test]
    fn resume_admission_rejects_tracked_pid_without_a_session_handle() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "resume-no-handle-tracked-pid";
        state
            .session_pids
            .lock()
            .unwrap()
            .insert(session_id.to_string(), 42);
        let replacement = attention_test_handle(session_id, dir.path());

        let result = try_install_claimed_resume_handle(&state, session_id, replacement, true, None);

        assert!(result.is_err());
        assert!(!state.sessions.lock().unwrap().contains_key(session_id));
    }

    #[tokio::test]
    async fn resume_admission_waits_for_ending_handle_finalization_before_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "resume-ending-finalization";
        let mut ending_handle = attention_test_handle(session_id, dir.path());
        ending_handle.info.created_at = "before".into();
        ending_handle.info.lifecycle_phase = "ending".into();
        ending_handle.info.lifecycle = "stopping".into();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.to_string(), ending_handle);
        let mut metadata = test_session_metadata(
            session_id,
            "Resume Ending Finalization",
            dir.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        metadata.lifecycle_phase = "ending".into();
        metadata.lifecycle = "stopping".into();
        metadata.pending_terminal_status = Some("ended".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        // The request-side metadata snapshot may already say `ended` while
        // the old finalizer is waiting to update the in-memory handle.
        let generation = state.sessions.lock().unwrap()[session_id]
            .runtime
            .run_generation();
        let premature_replacement = attention_test_handle(session_id, dir.path());
        let premature_result = try_install_claimed_resume_handle(
            &state,
            session_id,
            premature_replacement,
            true,
            Some(generation),
        );

        assert!(premature_result.is_err());
        assert_eq!(
            state.sessions.lock().unwrap()[session_id]
                .info
                .lifecycle_phase,
            "ending"
        );

        crate::runtime::terminal_runtime::finalize_session_ending(
            state.clone(),
            session_id.to_string(),
            generation,
            "ended".into(),
        )
        .await;
        assert_eq!(
            state.sessions.lock().unwrap()[session_id]
                .info
                .lifecycle_phase,
            "ended"
        );

        let replacement = attention_test_handle(session_id, dir.path());
        let result = try_install_claimed_resume_handle(
            &state,
            session_id,
            replacement,
            true,
            Some(generation),
        );

        assert!(result.is_ok());
        let sessions = state.sessions.lock().unwrap();
        assert!(sessions[session_id].resume_in_progress);
        assert_ne!(sessions[session_id].info.lifecycle_phase, "ended");
    }

    #[tokio::test]
    async fn resume_session_rejects_attached_live_handle() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "resume-attached".to_string();
        let resume = harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestCwd,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        };
        let (kill_tx, _) = tokio::sync::watch::channel(false);

        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    harness_id: Some("opencode".into()),
                    harness: Some("opencode".into()),
                    resume_strategy: harness::ResumeStrategy::LatestCwd,
                    resume: Some(resume.clone()),
                    ..test_session_info(
                        session_id.clone(),
                        "Resume Attached",
                        dir.path().display().to_string(),
                        "running",
                        "before",
                    )
                },
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: true,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: session_id.clone(),
                    label: "Resume Attached".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "opencode".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "active".into(),
                    lifecycle: "alive".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: None,
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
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
                    created_at: "before".into(),
                    last_activity: "before".into(),
                    last_output_at: None,
                    metadata_source: "process".into(),
                    metadata_confidence: 1.0,
                    repo_root: None,
                    branch: None,
                    dirty: None,
                    changed_files: None,
                    is_worktree: None,
                    resume: Some(resume),
                    resume_options: vec![],
                    harness_session_id_source: None,
                    harness_session_id_confidence: None,
                    harness_session_id_captured_at: None,
                    resumed_from: None,
                    continuation_lineage: None,
                    last_user_input: None,
                });
        }

        let response = resume_session(State(state), Path(session_id), axum::body::Bytes::new())
            .await
            .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn resume_session_rejects_detached_live_handle() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "resume-detached-live".to_string();
        let resume = harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::LatestCwd,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: Some("before".into()),
        };
        let (kill_tx, _) = tokio::sync::watch::channel(false);

        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    harness_id: Some("opencode".into()),
                    harness: Some("opencode".into()),
                    resume_strategy: harness::ResumeStrategy::LatestCwd,
                    resume: Some(resume.clone()),
                    ..test_session_info(
                        session_id.clone(),
                        "Resume Detached Live",
                        dir.path().display().to_string(),
                        "running",
                        "before",
                    )
                },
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

        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: session_id.clone(),
                    label: "Resume Detached Live".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "opencode".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "active".into(),
                    lifecycle: "alive".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: None,
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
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
                    created_at: "before".into(),
                    last_activity: "before".into(),
                    last_output_at: None,
                    metadata_source: "process".into(),
                    metadata_confidence: 1.0,
                    repo_root: None,
                    branch: None,
                    dirty: None,
                    changed_files: None,
                    is_worktree: None,
                    resume: Some(resume),
                    resume_options: vec![],
                    harness_session_id_source: None,
                    harness_session_id_confidence: None,
                    harness_session_id_captured_at: None,
                    resumed_from: None,
                    continuation_lineage: None,
                    last_user_input: None,
                });
        }

        let response = resume_session(State(state), Path(session_id), axum::body::Bytes::new())
            .await
            .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn report_attention_rejects_invalid_status() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = report_attention(
            State(state),
            Path("missing".into()),
            Json(AttentionReportRequest {
                status: "not_a_real_status".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: None,
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        assert!(axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn prompt_attention_requires_registered_identity_and_changes_only_the_prompt_tuple() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = format!("claude-attention-{}", uuid::Uuid::new_v4().simple());
        let generation = "c".repeat(64);
        let token = "d".repeat(64);
        let mut session = test_session_metadata(
            &session_id,
            "Claude",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude-code".into();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        session.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("claude-attention-native".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        session.metadata_source = "peon".into();
        session.summary = Some("descriptive summary survives".into());
        session.needs_user_input = Some(true);
        session.detected_question = Some("user question survives?".into());
        session.suggested_options = Some(vec!["yes".into()]);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        let mut handle = attention_test_handle(&session_id, dir.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.clone(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(&session_id, token.clone());
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue(&session_id, "claude-code", &generation);
        assert_eq!(
            authority.register_native_id(
                &session_id,
                "claude-code",
                &generation,
                "claude-attention-native",
                false,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Bound
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let response = report_attention_route(
            State(state.clone()),
            Path(session_id.clone()),
            headers,
            axum::body::Bytes::from(
                serde_json::to_vec(&serde_json::json!({
                    "status":"waiting_for_input",
                    "source":"claude_hook",
                    "event":"Notification",
                    "notificationType":"permission_prompt",
                    "harnessSessionId":"claude-attention-native",
                    "promptHookGeneration":generation,
                    "cwd":"/harness-reported/claude"
                }))
                .unwrap(),
            ),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        assert_eq!(saved.needs_user_input, None);
        assert_eq!(saved.detected_question, None);
        assert_eq!(saved.suggested_options, None);
        assert_eq!(
            saved.summary.as_deref(),
            Some("descriptive summary survives")
        );
        assert_eq!(saved.metadata_source, "peon");
        assert_eq!(
            state
                .peon
                .reported_cwd
                .read()
                .unwrap()
                .get(&session_id)
                .map(String::as_str),
            Some("/harness-reported/claude")
        );
        assert!(authority.is_active(&session_id));
        assert!(authority.reserve_reset(&session_id, "claude-code", "/clear"));
        assert_eq!(
            authority.register_native_id(
                &session_id,
                "claude-code",
                &generation,
                "claude-attention-native-after-clear",
                true,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Held
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let response = report_attention_route(
            State(state.clone()),
            Path(session_id.clone()),
            headers,
            axum::body::Bytes::from(
                serde_json::to_vec(&serde_json::json!({
                    "status":"waiting_for_input",
                    "source":"claude_hook",
                    "event":"Notification",
                    "notificationType":"permission_prompt",
                    "harnessSessionId":"claude-attention-native",
                    "promptHookGeneration":generation
                }))
                .unwrap(),
            ),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let response = report_attention_route(
            State(state.clone()),
            Path(session_id.clone()),
            headers,
            axum::body::Bytes::from(
                serde_json::to_vec(&serde_json::json!({
                    "status":"waiting_for_input",
                    "source":"claude_hook",
                    "event":"Notification",
                    "notificationType":"permission_prompt",
                    "harnessSessionId":"claude-attention-native-after-clear",
                    "promptHookGeneration":generation
                }))
                .unwrap(),
            ),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::ACCEPTED);
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(
            saved.resume.as_ref().unwrap().harness_session_id.as_deref(),
            Some("claude-attention-native")
        );
        assert_eq!(
            authority
                .acknowledge_reset(&session_id)
                .expect("reset acknowledged")
                .as_deref(),
            Some("claude-attention-native-after-clear")
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let response = report_attention_route(
            State(state.clone()),
            Path(session_id.clone()),
            headers,
            axum::body::Bytes::from(
                serde_json::to_vec(&serde_json::json!({
                    "status":"waiting_for_input",
                    "source":"claude_hook",
                    "event":"Notification",
                    "notificationType":"permission_prompt",
                    "harnessSessionId":"claude-attention-native-after-clear",
                    "promptHookGeneration":generation
                }))
                .unwrap(),
            ),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::ACCEPTED);
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(
            saved.resume.as_ref().unwrap().harness_session_id.as_deref(),
            Some("claude-attention-native-after-clear")
        );
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        assert!(authority.is_active(&session_id));
        assert!(!authority.identity_reset_pending(&session_id));
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let response = report_attention_route(
            State(state.clone()),
            Path(session_id.clone()),
            headers,
            axum::body::Bytes::from(
                serde_json::to_vec(&serde_json::json!({
                    "status":"waiting_for_input",
                    "source":"claude_hook",
                    "event":"Notification",
                    "notificationType":"permission_prompt",
                    "harnessSessionId":"claude-attention-native",
                    "promptHookGeneration":generation
                }))
                .unwrap(),
            ),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        authority.remove(&session_id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&session_id);
    }

    #[tokio::test]
    async fn held_candidate_prompt_queues_when_identity_write_has_not_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = format!(
            "claude-held-candidate-write-fail-{}",
            uuid::Uuid::new_v4().simple()
        );
        let generation = "a".repeat(64);
        let token = "b".repeat(64);
        let mut session = test_session_metadata(
            &session_id,
            "Claude reset candidate",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude-code".into();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        session.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: None,
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        let mut handle = attention_test_handle(&session_id, dir.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.resume = session.resume.clone();
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.clone(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(&session_id, token.clone());
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(
            &session_id,
            "claude-code",
            &generation,
            Some("retired-native"),
        );
        assert!(authority.reserve_reset(&session_id, "claude-code", "/clear"));
        assert!(authority.acknowledge_reset(&session_id).is_some());
        assert!(authority.complete_reset(&session_id).is_some());
        assert_eq!(
            authority.register_native_id(
                &session_id,
                "claude-code",
                &generation,
                "replacement-native",
                true,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Held
        );

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let response = report_attention_route(
            State(state.clone()),
            Path(session_id.clone()),
            headers,
            axum::body::Bytes::from(
                serde_json::to_vec(&serde_json::json!({
                    "status":"waiting_for_input",
                    "source":"claude_hook",
                    "event":"Notification",
                    "notificationType":"permission_prompt",
                    "harnessSessionId":"replacement-native",
                    "promptHookGeneration":generation
                }))
                .unwrap(),
            ),
        )
        .await;

        assert_eq!(response.status(), axum::http::StatusCode::ACCEPTED);
        authority.remove(&session_id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&session_id);
    }

    #[tokio::test]
    async fn copilot_prompt_report_after_raw_typing_uses_committed_input_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = format!("copilot-raw-input-{}", uuid::Uuid::new_v4().simple());
        let generation = "e".repeat(64);
        let token = "f".repeat(64);
        let mut session = test_session_metadata(
            &session_id,
            "Copilot",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "copilot".into();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        session.metadata_source = "agent".into();
        session.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("copilot-raw-input-native".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        let mut handle = attention_test_handle(&session_id, dir.path());
        handle.info.harness = Some("copilot".into());
        handle.info.harness_id = Some("copilot".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("agent".into());
        handle.info.observed_status = Some("working".into());
        handle.info.attention = Some("working".into());
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.clone(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(&session_id, token.clone());
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue(&session_id, "copilot", &generation);
        assert_eq!(
            authority.register_native_id(
                &session_id,
                "copilot",
                &generation,
                "copilot-raw-input-native",
                false,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Bound
        );

        let event_time = chrono::Utc::now() - chrono::Duration::seconds(5);
        crate::runtime::terminal_runtime::record_terminal_input(&state, &session_id, "x");
        assert!(state.sessions.lock().unwrap()[&session_id]
            .runtime
            .accepted_input_at
            .is_some_and(|accepted_at| accepted_at > event_time));
        assert_eq!(
            state.sessions.lock().unwrap()[&session_id]
                .runtime
                .committed_input_at,
            None,
            "raw uncommitted typing must not advance Copilot's stale-report boundary"
        );

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let response = report_attention_route(
            State(state.clone()),
            Path(session_id.clone()),
            headers,
            axum::body::Bytes::from(
                serde_json::to_vec(&serde_json::json!({
                    "status":"waiting_for_input",
                    "source":"copilot_hook",
                    "event":"notification",
                    "notificationType":"permission_prompt",
                    "harnessSessionId":"copilot-raw-input-native",
                    "promptHookGeneration":generation,
                    "observedAt":event_time.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
                }))
                .unwrap(),
            ),
        )
        .await;

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert!(authority.is_active(&session_id));
        authority.remove(&session_id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&session_id);
    }

    #[test]
    fn claude_elicitation_wait_survives_single_unsubmitted_key() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = format!("claude-elicitation-key-{}", uuid::Uuid::new_v4().simple());
        let generation = "c".repeat(64);
        let token = "d".repeat(64);
        let mut session = test_session_metadata(
            &session_id,
            "Claude",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude-code".into();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        session.metadata_source = "agent".into();
        session.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("claude-elicitation-native".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        let mut handle = attention_test_handle(&session_id, dir.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("agent".into());
        handle.info.observed_status = Some("working".into());
        handle.info.attention = Some("working".into());
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.clone(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(&session_id, token.clone());
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue(&session_id, "claude-code", &generation);
        assert_eq!(
            authority.register_native_id(
                &session_id,
                "claude-code",
                &generation,
                "claude-elicitation-native",
                false,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Bound
        );
        crate::session_application::SessionApplication::new(state.clone())
            .report_prompt_attention(crate::session_application::PromptAttentionRequest {
                id: &session_id,
                source: "claude_hook",
                event: Some("Notification"),
                notification_type: Some("elicitation_dialog"),
                native_session_id: "claude-elicitation-native",
                status: "waiting_for_input",
                generation: Some(&generation),
                observed_at: None,
                cwd: None,
                token: Some(&token),
            })
            .unwrap();

        crate::runtime::terminal_runtime::record_terminal_input(&state, &session_id, "x");

        let info = state.sessions.lock().unwrap()[&session_id].info.clone();
        assert_eq!(info.attention.as_deref(), Some("needs_you"));
        assert_eq!(info.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(&session_id)
                .unwrap()
                .attention
                .as_deref(),
            Some("needs_you")
        );
        crate::runtime::terminal_runtime::record_terminal_input(&state, &session_id, "\r");
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[&session_id].info.attention.as_deref(),
            Some("working")
        );
        assert_eq!(sessions[&session_id].runtime.active_prompt_kind, None);
        drop(sessions);
        authority.remove(&session_id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&session_id);
    }

    #[test]
    fn claude_permission_wait_clears_on_single_key_across_attention_provenance() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = format!("claude-permission-key-{}", uuid::Uuid::new_v4().simple());
        let generation = "e".repeat(64);
        let token = "f".repeat(64);
        let mut session = test_session_metadata(
            &session_id,
            "Claude",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude-code".into();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        session.metadata_source = "process".into();
        session.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("claude-permission-native".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        let mut handle = attention_test_handle(&session_id, dir.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("process".into());
        handle.info.observed_status = Some("working".into());
        handle.info.attention = Some("working".into());
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.clone(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(&session_id, token.clone());
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue(&session_id, "claude-code", &generation);
        assert_eq!(
            authority.register_native_id(
                &session_id,
                "claude-code",
                &generation,
                "claude-permission-native",
                false,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Bound
        );
        crate::session_application::SessionApplication::new(state.clone())
            .report_prompt_attention(crate::session_application::PromptAttentionRequest {
                id: &session_id,
                source: "claude_hook",
                event: Some("Notification"),
                notification_type: Some("permission_prompt"),
                native_session_id: "claude-permission-native",
                status: "waiting_for_input",
                generation: Some(&generation),
                observed_at: None,
                cwd: None,
                token: Some(&token),
            })
            .unwrap();

        crate::runtime::terminal_runtime::record_terminal_input(&state, &session_id, "y");

        let info = state.sessions.lock().unwrap()[&session_id].info.clone();
        assert_eq!(info.attention.as_deref(), Some("working"));
        assert_eq!(info.observed_status.as_deref(), Some("working"));
        assert_eq!(
            state.sessions.lock().unwrap()[&session_id]
                .runtime
                .active_prompt_kind,
            None
        );
        authority.remove(&session_id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&session_id);
    }

    #[test]
    fn prompt_report_waits_for_revocation_before_persisting_attention() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = format!("copilot-revoke-race-{}", uuid::Uuid::new_v4().simple());
        let generation = "a".repeat(64);
        let token = "b".repeat(64);
        let mut session = test_session_metadata(
            &session_id,
            "Copilot",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "copilot".into();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        session.metadata_source = "agent".into();
        session.observed_status = Some("working".into());
        session.attention = Some("working".into());
        session.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("copilot-revoke-race-native".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        let mut handle = attention_test_handle(&session_id, dir.path());
        handle.info.harness = Some("copilot".into());
        handle.info.harness_id = Some("copilot".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.metadata_source = Some("agent".into());
        handle.info.observed_status = Some("working".into());
        handle.info.attention = Some("working".into());
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.clone(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(&session_id, token.clone());
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue(&session_id, "copilot", &generation);
        assert_eq!(
            authority.register_native_id(
                &session_id,
                "copilot",
                &generation,
                "copilot-revoke-race-native",
                false,
                None,
            ),
            crate::runtime::prompt_authority::BindResult::Bound
        );

        let report_state = state.clone();
        let report_session = session_id.clone();
        let report_generation = generation.clone();
        let report_token = token.clone();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let transition_guard = state.prompt_transition_lock.lock().unwrap();
        let reporter = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let result = crate::session_application::SessionApplication::new(report_state)
                .report_prompt_attention(crate::session_application::PromptAttentionRequest {
                    id: &report_session,
                    source: "copilot_hook",
                    event: Some("notification"),
                    notification_type: Some("permission_prompt"),
                    native_session_id: "copilot-revoke-race-native",
                    status: "waiting_for_input",
                    generation: Some(&report_generation),
                    observed_at: Some("2026-10-03T05:00:00.000000Z"),
                    cwd: None,
                    token: Some(&report_token),
                });
            result.is_ok()
        });
        started_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let completed_while_revocation_owned_transition = reporter.is_finished();
        authority.revoke(&session_id, &generation);
        drop(transition_guard);
        let report_accepted = reporter.join().unwrap();

        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        authority.remove(&session_id);
        crate::runtime::terminal_runtime::clear_workflow_report_token(&session_id);
        assert!(
            !completed_while_revocation_owned_transition,
            "a prompt report must share the transition fence with revocation"
        );
        assert!(!report_accepted, "revoked generation must not be accepted");
        assert_eq!(saved.observed_status.as_deref(), Some("working"));
        assert_eq!(saved.attention.as_deref(), Some("working"));
    }

    #[tokio::test]
    async fn generic_attention_cannot_overwrite_active_prompt_authority() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = format!("claude-generic-attention-{}", uuid::Uuid::new_v4().simple());
        let generation = "a".repeat(64);
        let mut session = test_session_metadata(
            &session_id,
            "Claude",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude-code".into();
        session.lifecycle = "alive".into();
        session.lifecycle_phase = "active".into();
        session.metadata_source = "claude_hook".into();
        session.metadata_confidence = 0.98;
        session.observed_status = Some("waiting_for_input".into());
        session.attention = Some("needs_you".into());
        session.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("claude-generic-native".into()),
            latest_fallback: false,
            last_seen_at: Some("now".into()),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);
        let mut handle = attention_test_handle(&session_id, dir.path());
        handle.info.harness = Some("claude-code".into());
        handle.info.harness_id = Some("claude-code".into());
        handle.info.lifecycle = "alive".into();
        handle.info.lifecycle_phase = "active".into();
        handle.info.observed_status = Some("waiting_for_input".into());
        handle.info.attention = Some("needs_you".into());
        state
            .sessions
            .lock()
            .unwrap()
            .insert(session_id.clone(), handle);
        let authority = crate::runtime::prompt_authority::registry();
        authority.issue_with_native_id(
            &session_id,
            "claude-code",
            &generation,
            Some("claude-generic-native"),
        );
        assert!(authority.activate(
            &session_id,
            "claude-code",
            &generation,
            "claude-generic-native"
        ));

        let response = report_attention_route(
            State(state.clone()),
            Path(session_id.clone()),
            HeaderMap::new(),
            axum::body::Bytes::from(
                serde_json::to_vec(&serde_json::json!({
                    "status":"waiting_for_input",
                    "message":"forged generic update"
                }))
                .unwrap(),
            ),
        )
        .await;

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        authority.remove(&session_id);
    }

    #[tokio::test]
    async fn report_attention_rejects_malformed_observed_at() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = report_attention(
            State(state),
            Path("missing".into()),
            Json(AttentionReportRequest {
                status: "waiting_for_input".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: Some("not-a-timestamp".into()),
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn report_attention_returns_not_found_for_unknown_session() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = report_attention(
            State(state),
            Path("missing".into()),
            Json(AttentionReportRequest {
                status: "waiting_for_input".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: None,
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn report_attention_writes_metadata_for_known_session() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: "attention-known".into(),
                    label: "Known".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "claude-code".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "active".into(),
                    lifecycle: "alive".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: None,
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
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
                    created_at: "now".into(),
                    last_activity: "now".into(),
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
                });
        }

        let response = report_attention(
            State(state.clone()),
            Path("attention-known".into()),
            Json(AttentionReportRequest {
                status: "waiting_for_input".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: None,
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let ws = state.workspace.lock().unwrap();
        let updated = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session("attention-known")
            .unwrap();
        assert_eq!(
            updated.observed_status.as_deref(),
            Some("waiting_for_input")
        );
        assert_eq!(updated.metadata_source, "process");
        assert_eq!(
            updated.provenance.attention_source.as_deref(),
            Some("agent")
        );
        assert_eq!(updated.provenance.attention_confidence, Some(1.0));
    }

    #[tokio::test]
    async fn report_attention_stores_reported_cwd_when_present() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref().unwrap().metadata.write_session(
                &crate::test_support::test_session_metadata(
                    "cwd-report",
                    "CwdReport",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                    "now",
                ),
            );
        }

        let response = report_attention(
            State(state.clone()),
            Path("cwd-report".into()),
            Json(AttentionReportRequest {
                status: "waiting_for_input".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: None,
                cwd: Some("/harness-reported/worktree".into()),
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert_eq!(
            state
                .peon
                .reported_cwd
                .read()
                .unwrap()
                .get("cwd-report")
                .map(String::as_str),
            Some("/harness-reported/worktree")
        );
    }

    #[tokio::test]
    async fn report_attention_does_not_clobber_reported_cwd_when_absent() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref().unwrap().metadata.write_session(
                &crate::test_support::test_session_metadata(
                    "cwd-sticky",
                    "CwdSticky",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                    "now",
                ),
            );
        }
        state
            .peon
            .reported_cwd
            .write()
            .unwrap()
            .insert("cwd-sticky".into(), "/previously-reported".into());

        let response = report_attention(
            State(state.clone()),
            Path("cwd-sticky".into()),
            Json(AttentionReportRequest {
                status: "waiting_for_input".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: None,
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert_eq!(
            state
                .peon
                .reported_cwd
                .read()
                .unwrap()
                .get("cwd-sticky")
                .map(String::as_str),
            Some("/previously-reported")
        );
    }

    #[tokio::test]
    async fn report_attention_ignores_stale_observed_at_before_side_effects() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "attention-stale-observed-at";
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = test_session_metadata(
                id,
                "Known",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
            meta.observed_status = Some("working".into());
            meta.attention = Some("working".into());
            meta.metadata_source = "process".into();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }
        let mut handle = attention_test_handle(id, dir.path());
        handle.info.observed_status = Some("working".into());
        handle.info.attention = Some("working".into());
        handle.info.metadata_source = Some("process".into());
        handle.runtime.accepted_input_at = Some(
            crate::workspace_runtime::parse_hook_observed_at("2026-07-21T08:00:01.000000Z")
                .unwrap(),
        );
        state.sessions.lock().unwrap().insert(id.into(), handle);
        state
            .peon
            .input_buf
            .write()
            .unwrap()
            .insert(id.into(), "y".into());

        let response = report_attention(
            State(state.clone()),
            Path(id.into()),
            Json(AttentionReportRequest {
                status: "waiting_for_input".into(),
                message: Some("old prompt".into()),
                plan_path: Default::default(),
                observed_at: Some("2026-07-21T08:00:00.000000Z".into()),
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let ws = state.workspace.lock().unwrap();
        let meta = ws.as_ref().unwrap().metadata.read_session(id).unwrap();
        assert_eq!(meta.observed_status.as_deref(), Some("working"));
        drop(ws);
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.attention.as_deref(),
            Some("working")
        );
        assert_eq!(
            state
                .peon
                .input_buf
                .read()
                .unwrap()
                .get(id)
                .map(String::as_str),
            Some("y")
        );
    }

    #[tokio::test]
    async fn report_attention_ignores_an_out_of_order_hook_event() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "attention-hook-order";
        let mut handle = attention_test_handle(id, dir.path());
        handle.active_work_hook = true;
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let ws = state.workspace.lock().unwrap();
        let mut meta = test_session_metadata(
            id,
            "Known",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.lifecycle = "alive".into();
        ws.as_ref().unwrap().metadata.write_session(&meta);
        drop(ws);
        for (status, observed_at) in [
            ("waiting_for_input", "2026-08-01T08:00:02.000000Z"),
            ("working", "2026-08-01T08:00:01.000000Z"),
        ] {
            let response = report_attention(
                State(state.clone()),
                Path(id.into()),
                Json(AttentionReportRequest {
                    status: status.into(),
                    message: None,
                    plan_path: Default::default(),
                    observed_at: Some(observed_at.into()),
                    cwd: None,
                    source: None,
                    event: None,
                    hook_fingerprint: None,
                }),
            )
            .await
            .into_response();
            assert_eq!(response.status(), axum::http::StatusCode::OK);
        }
        assert_eq!(
            state.sessions.lock().unwrap()[id]
                .info
                .observed_status
                .as_deref(),
            Some("waiting_for_input")
        );
    }

    #[tokio::test]
    async fn opencode_hook_route_forwards_bearer_token() {
        let root = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(root.path());
        let id = "opencode-route-token";
        let mut meta = test_session_metadata(
            id,
            "OpenCode",
            root.path().display().to_string(),
            "running",
            "before",
            "before",
        );
        meta.harness = "opencode".into();
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, root.path());
        handle.info.harness_id = Some("opencode".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        crate::runtime::terminal_runtime::set_workflow_report_token(
            id,
            "opencode-route-secret".into(),
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            "Bearer opencode-route-secret".parse().unwrap(),
        );

        let response = report_attention_with_headers(
            State(state.clone()),
            Path(id.into()),
            headers,
            Json(AttentionReportRequest {
                status: "idle".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: Some("2026-09-26T12:00:00.123456Z".into()),
                cwd: None,
                source: Some("opencode_hook".into()),
                event: Some("session.capture".into()),
                hook_fingerprint: None,
            }),
        )
        .await;

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert!(state.sessions.lock().unwrap()[id].active_work_hook);
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(stored.metadata_source, "process");
        assert_eq!(stored.provenance.attention_source.as_deref(), Some("agent"));
        assert_eq!(stored.observed_status.as_deref(), Some("idle"));
    }

    fn fixture_codex_attention_fingerprint(home: &std::path::Path, asset: &str) -> String {
        crate::harness::integrations::fixture_codex_hook_fingerprint(
            home,
            &home.join(".orkworks/hook-scripts").join(asset),
        )
        .unwrap()
    }

    fn wrong_fixture_reporter_asset() -> &'static str {
        if cfg!(windows) {
            "report-harness-event.sh"
        } else {
            "report-harness-event.ps1"
        }
    }

    #[tokio::test]
    async fn codex_prompt_hook_promotes_a_fallback_session_to_working_authority() {
        let dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "codex-prompt-promotion";
        let mut meta = test_session_metadata(
            id,
            "Codex",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.harness = "codex".into();
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, dir.path());
        handle.info.harness_id = Some("codex".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let fingerprint = fixture_codex_attention_fingerprint(
            home.path(),
            crate::harness::integrations::ReporterPlatform::current().asset_name(),
        );

        let response = report_attention_with_application(
            SessionApplication::new(state.clone()).with_fixture_codex_reporter_home(home.path()),
            id.into(),
            HeaderMap::new(),
            AttentionReportRequest {
                status: "working".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: Some("2026-09-07T08:00:02.000000Z".into()),
                cwd: None,
                source: Some("codex_hook".into()),
                event: Some("UserPromptSubmit".into()),
                hook_fingerprint: Some(fingerprint),
            },
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let live = state.sessions.lock().unwrap();
        assert!(live[id].active_work_hook);
        assert_eq!(live[id].info.observed_status.as_deref(), Some("working"));
    }

    #[tokio::test]
    async fn codex_permission_requests_wait_for_input_but_stop_returns_to_idle() {
        let dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "codex-waiting-hooks";
        let mut meta = test_session_metadata(
            id,
            "Codex",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.harness = "codex".into();
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, dir.path());
        handle.info.harness_id = Some("codex".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let fingerprint = fixture_codex_attention_fingerprint(
            home.path(),
            crate::harness::integrations::ReporterPlatform::current().asset_name(),
        );

        for (event, status, observed_at, expected_status) in [
            (
                "PermissionRequest",
                "waiting_for_input",
                "2026-09-07T08:00:02.000000Z",
                "waiting_for_input",
            ),
            ("Stop", "idle", "2026-09-07T08:00:03.000000Z", "idle"),
        ] {
            let response = report_attention_with_application(
                SessionApplication::new(state.clone())
                    .with_fixture_codex_reporter_home(home.path()),
                id.into(),
                HeaderMap::new(),
                AttentionReportRequest {
                    status: status.into(),
                    message: None,
                    plan_path: Default::default(),
                    observed_at: Some(observed_at.into()),
                    cwd: None,
                    source: Some("codex_hook".into()),
                    event: Some(event.into()),
                    hook_fingerprint: Some(fingerprint.clone()),
                },
            )
            .await
            .into_response();
            assert_eq!(response.status(), axum::http::StatusCode::OK);
            assert_eq!(
                state.sessions.lock().unwrap()[id]
                    .info
                    .observed_status
                    .as_deref(),
                Some(expected_status)
            );
        }
        assert!(state.sessions.lock().unwrap()[id].active_work_hook);
    }

    #[tokio::test]
    async fn codex_hook_rejects_a_forged_fingerprint_without_side_effects() {
        let dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "codex-forged-hook";
        let mut meta = test_session_metadata(
            id,
            "Codex",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.harness = "codex".into();
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let mut handle = attention_test_handle(id, dir.path());
        handle.info.harness_id = Some("codex".into());
        state.sessions.lock().unwrap().insert(id.into(), handle);

        // The historical fixture used the POSIX asset on Windows. Preserve
        // the arbitrary-fingerprint rejection too, as an independent control.
        for fingerprint in [
            "0".repeat(64),
            fixture_codex_attention_fingerprint(home.path(), wrong_fixture_reporter_asset()),
        ] {
            let response = report_attention_with_application(
                SessionApplication::new(state.clone())
                    .with_fixture_codex_reporter_home(home.path()),
                id.into(),
                HeaderMap::new(),
                AttentionReportRequest {
                    status: "working".into(),
                    message: Some("forged".into()),
                    plan_path: Default::default(),
                    observed_at: Some("2026-09-07T08:00:02.000000Z".into()),
                    cwd: None,
                    source: Some("codex_hook".into()),
                    event: Some("UserPromptSubmit".into()),
                    hook_fingerprint: Some(fingerprint),
                },
            )
            .await
            .into_response();

            assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
            let live = state.sessions.lock().unwrap();
            assert!(!live[id].active_work_hook);
            assert_eq!(live[id].info.observed_status.as_deref(), None);
            drop(live);
            let stored = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            assert_eq!(stored.observed_status, meta.observed_status);
            assert_eq!(stored.metadata_source, meta.metadata_source);
        }
    }

    #[tokio::test]
    async fn claude_working_hook_clears_shared_stale_capacity_latches() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let source_id = "claude-working-source";
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = test_session_metadata(
                source_id,
                "Claude source",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.harness = "claude-code".into();
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }
        for (id, lines, bytes) in [(source_id, 7, 11), ("claude-working-peer", 3, 5)] {
            let mut handle = attention_test_handle(id, dir.path());
            handle.active_work_hook = true;
            handle.info.harness_id = Some("claude-code".into());
            handle.info.harness = Some("claude-code".into());
            handle.info.last_output_at = Some("2026-08-01T08:00:00.000000Z".into());
            handle.capacity.at_usage_limit_latched = true;
            handle.capacity.output_lines_seen = lines;
            handle.capacity.scan_bytes_seen = bytes;
            state.sessions.lock().unwrap().insert(id.into(), handle);
        }
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut("claude-working-peer")
            .unwrap()
            .info
            .last_output_at = Some("2026-08-01T08:00:02.000000Z".into());

        let metadata_before = {
            let ws = state.workspace.lock().unwrap();
            let metadata = ws
                .as_ref()
                .unwrap()
                .metadata
                .read_session(source_id)
                .unwrap();
            (
                metadata.status,
                metadata.observed_status,
                metadata.attention,
                metadata.peon_last_inference,
                ws.as_ref().unwrap().metadata.read_events(source_id).len(),
            )
        };

        let response = report_attention(
            State(state.clone()),
            Path(source_id.into()),
            Json(AttentionReportRequest {
                status: "working".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: Some("2026-08-01T08:00:01.000000Z".into()),
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        {
            let ws = state.workspace.lock().unwrap();
            let metadata = ws
                .as_ref()
                .unwrap()
                .metadata
                .read_session(source_id)
                .unwrap();
            assert_eq!(
                (
                    metadata.status,
                    metadata.observed_status,
                    metadata.attention,
                    metadata.peon_last_inference,
                    ws.as_ref().unwrap().metadata.read_events(source_id).len(),
                ),
                metadata_before,
                "the capacity-only Claude hook must not update session metadata or events"
            );
        }
        let sessions = state.sessions.lock().unwrap();
        assert!(!sessions[source_id].capacity.at_usage_limit_latched);
        assert_eq!(
            sessions[source_id].capacity.resume_scan_origin,
            Some((7, 11))
        );
        assert!(
            !sessions["claude-working-peer"]
                .capacity
                .at_usage_limit_latched
        );
        assert_eq!(
            sessions["claude-working-peer"].capacity.resume_scan_origin,
            Some((3, 5))
        );
        drop(sessions);

        {
            let mut sessions = state.sessions.lock().unwrap();
            let source = sessions.get_mut(source_id).unwrap();
            source.capacity.at_usage_limit_latched = true;
            source.runtime.usage_limit_evidence = Some(crate::session_types::UsageLimitEvidence {
                pattern: "usage limit reached".into(),
                matched_row: "Usage limit reached".into(),
                source: crate::session_types::UsageLimitEvidenceSource::LineSnapshot,
                observed_at: Some("2026-08-01T08:00:00Z".into()),
            });
            let peer = sessions.get_mut("claude-working-peer").unwrap();
            peer.capacity.at_usage_limit_latched = false;
            peer.runtime.usage_limit_latched_at = Some(
                crate::workspace_runtime::parse_hook_observed_at("2026-08-01T08:00:05.000000Z")
                    .unwrap(),
            );
        }
        let response = report_attention(
            State(state.clone()),
            Path(source_id.into()),
            Json(AttentionReportRequest {
                status: "working".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: Some("2026-08-01T08:00:04.000000Z".into()),
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let sessions = state.sessions.lock().unwrap();
        assert!(!sessions[source_id].capacity.at_usage_limit_latched);
        assert_eq!(sessions[source_id].runtime.usage_limit_evidence, None);
    }

    #[tokio::test]
    async fn claude_working_hook_does_not_clear_a_newer_capacity_signal() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "claude-working-after-cap";
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = test_session_metadata(
                id,
                "Claude source",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.harness = "claude-code".into();
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }
        let mut handle = attention_test_handle(id, dir.path());
        handle.active_work_hook = true;
        handle.info.harness_id = Some("claude-code".into());
        handle.info.harness = Some("claude-code".into());
        handle.capacity.at_usage_limit_latched = true;
        handle.runtime.usage_limit_latched_at = Some(
            crate::workspace_runtime::parse_hook_observed_at("2026-08-01T08:00:02.000000Z")
                .unwrap(),
        );
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let response = report_attention(
            State(state.clone()),
            Path(id.into()),
            Json(AttentionReportRequest {
                status: "working".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: Some("2026-08-01T08:00:01.000000Z".into()),
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert!(
            state.sessions.lock().unwrap()[id]
                .capacity
                .at_usage_limit_latched
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn report_attention_metadata_io_does_not_block_tokio_worker() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = test_session_metadata(
                "attention-nonblocking",
                "Known",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.lifecycle = "alive".into();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        let (locked_tx, locked_rx) = std::sync::mpsc::sync_channel(1);
        let locked_state = state.clone();
        let locker = std::thread::spawn(move || {
            // Parallel prompt transitions can contend before metadata merging starts.
            // Hold that fence too so this regression is exercised in isolation.
            let _transition = locked_state.prompt_transition_lock.lock().unwrap();
            let _guard = locked_state.workspace.lock().unwrap();
            locked_tx.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(250));
        });
        locked_rx.recv().unwrap();

        let request_state = state.clone();
        let response = tokio::spawn(async move {
            report_attention(
                State(request_state),
                Path("attention-nonblocking".into()),
                Json(AttentionReportRequest {
                    status: "blocked".into(),
                    message: Some("Waiting".into()),
                    plan_path: Default::default(),
                    observed_at: None,
                    cwd: None,
                    source: None,
                    event: None,
                    hook_fingerprint: None,
                }),
            )
            .await
            .into_response()
        });
        let started = std::time::Instant::now();
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(
            started.elapsed() < std::time::Duration::from_millis(100),
            "Tokio worker was blocked for {:?}",
            started.elapsed()
        );

        assert_eq!(response.await.unwrap().status(), axum::http::StatusCode::OK);
        locker.join().unwrap();
    }

    // The "concurrent calls keep live/persisted in agreement" guarantee for
    // both report_attention and apply_debug_attention now lives in a single
    // test on the shared apply_attention_signal module they both call
    // through: runtime::observed_status::tests::
    // apply_attention_signal_keeps_stores_in_agreement_under_concurrent_calls
    // (see ADR 0027).

    #[tokio::test]
    async fn apply_debug_attention_rejects_invalid_attention() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = apply_debug_attention(
            State(state),
            Path("missing".into()),
            Json(DebugAttentionRequest {
                attention: "not_a_real_value".into(),
                message: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn apply_debug_attention_returns_not_found_for_unknown_session() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = apply_debug_attention(
            State(state),
            Path("missing".into()),
            Json(DebugAttentionRequest {
                attention: "working".into(),
                message: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn apply_debug_attention_rejects_when_lifecycle_not_alive() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            // test_session_metadata defaults to a dead/ended session.
            ws.as_ref()
                .unwrap()
                .metadata
                .write_session(&test_session_metadata(
                    "debug-dead",
                    "Dead",
                    dir.path().display().to_string(),
                    "ended",
                    "now",
                    "now",
                ));
        }

        let response = apply_debug_attention(
            State(state),
            Path("debug-dead".into()),
            Json(DebugAttentionRequest {
                attention: "working".into(),
                message: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn apply_debug_attention_writes_debug_source_and_confidence() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = test_session_metadata(
                "debug-alive",
                "Alive",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        let response = apply_debug_attention(
            State(state.clone()),
            Path("debug-alive".into()),
            Json(DebugAttentionRequest {
                attention: "blocked".into(),
                message: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let ws = state.workspace.lock().unwrap();
        let updated = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session("debug-alive")
            .unwrap();
        assert_eq!(updated.observed_status.as_deref(), Some("blocked"));
        assert_eq!(updated.attention.as_deref(), Some("blocked"));
        assert_eq!(updated.metadata_source, "process");
        assert_eq!(updated.metadata_confidence, 1.0);
        assert_eq!(
            updated.provenance.attention_source.as_deref(),
            Some("debug")
        );
        assert_eq!(updated.provenance.attention_confidence, Some(0.0));
    }

    #[tokio::test]
    async fn apply_debug_attention_cannot_clobber_live_agent_signal() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = test_session_metadata(
                "debug-vs-agent",
                "Alive",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
            meta.metadata_source = "agent".into();
            meta.observed_status = Some("working".into());
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        let response = apply_debug_attention(
            State(state.clone()),
            Path("debug-vs-agent".into()),
            Json(DebugAttentionRequest {
                attention: "capped".into(),
                message: None,
            }),
        )
        .await
        .into_response();

        // Ignored (not rejected) mirrors report_attention's own handling of an
        // unwritable target: the request is well-formed, it just didn't land.
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let ws = state.workspace.lock().unwrap();
        let updated = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session("debug-vs-agent")
            .unwrap();
        assert_eq!(
            updated.observed_status.as_deref(),
            Some("working"),
            "a live agent signal must survive a debug injection"
        );
        assert_eq!(updated.metadata_source, "agent");
    }

    #[tokio::test]
    async fn apply_debug_attention_maps_needs_you_to_waiting_for_input_observed_status() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = test_session_metadata(
                "debug-needs-you",
                "Alive",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        let response = apply_debug_attention(
            State(state.clone()),
            Path("debug-needs-you".into()),
            Json(DebugAttentionRequest {
                attention: "needs_you".into(),
                message: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let ws = state.workspace.lock().unwrap();
        let updated = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session("debug-needs-you")
            .unwrap();
        assert_eq!(
            updated.observed_status.as_deref(),
            Some("waiting_for_input")
        );
        assert_eq!(updated.attention.as_deref(), Some("needs_you"));
    }

    #[tokio::test]
    async fn apply_debug_attention_injected_value_is_reclaimed_by_next_real_signal() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = test_session_metadata(
                "debug-reclaim",
                "Alive",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        let _ = apply_debug_attention(
            State(state.clone()),
            Path("debug-reclaim".into()),
            Json(DebugAttentionRequest {
                attention: "failed".into(),
                message: None,
            }),
        )
        .await
        .into_response();
        {
            let ws = state.workspace.lock().unwrap();
            let injected = ws
                .as_ref()
                .unwrap()
                .metadata
                .read_session("debug-reclaim")
                .unwrap();
            assert_eq!(injected.metadata_source, "process");
            assert_eq!(
                injected.provenance.attention_source.as_deref(),
                Some("debug")
            );
        }

        // Any real attention source is unconditionally accepted over "debug",
        // since debug is the lowest documented priority tier. "blocked" is
        // accepted regardless of active_work_hook capability, unlike "working".
        let _ = report_attention(
            State(state.clone()),
            Path("debug-reclaim".into()),
            Json(AttentionReportRequest {
                status: "blocked".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: None,
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        let ws = state.workspace.lock().unwrap();
        let reclaimed = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session("debug-reclaim")
            .unwrap();
        assert_eq!(reclaimed.metadata_source, "process");
        assert_eq!(
            reclaimed.provenance.attention_source.as_deref(),
            Some("agent")
        );
        assert_eq!(reclaimed.observed_status.as_deref(), Some("blocked"));
    }

    #[tokio::test]
    async fn apply_debug_attention_capped_message_lands_in_usage_limit_reset_hint_not_summary() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let response = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("generic-shell".into()),
                model: None,
                initial_prompt: None,
                ..Default::default()
            }),
        )
        .await
        .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let created_id = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        wait_for_session_status(&state, &created_id, "running").await;

        let response = apply_debug_attention(
            State(state.clone()),
            Path(created_id.clone()),
            Json(DebugAttentionRequest {
                attention: "capped".into(),
                message: Some("resets in 2h".into()),
            }),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);

        let ws = state.workspace.lock().unwrap();
        let updated = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&created_id)
            .unwrap();
        assert_eq!(
            updated.summary, None,
            "capped hint must not land in the generic summary field"
        );
        drop(ws);

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[&created_id].info.usage_limit_reset_hint.as_deref(),
            Some("resets in 2h"),
        );
        drop(sessions);

        assert_eq!(
            delete_session(State(state), Path(created_id))
                .await
                .into_response()
                .status(),
            axum::http::StatusCode::OK
        );
    }

    /// Regression test for a race apply_debug_attention used to have: the
    /// usage_limit_reset_hint write was a separate, later critical section
    /// from the attention-field write, so a concurrent call could leave the
    /// two fields disagreeing (see ADR 0027 / PR #208 review). Both calls
    /// race through spawn_blocking; whichever lands last must leave
    /// usage_limit_reset_hint consistent with its own attention, not a mix
    /// of the two calls' state.
    #[tokio::test]
    async fn apply_debug_attention_keeps_reset_hint_consistent_with_attention_under_concurrent_calls(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "debug-concurrent-reset-hint";
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = test_session_metadata(
                id,
                "Known",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }
        state
            .sessions
            .lock()
            .unwrap()
            .insert(id.into(), attention_test_handle(id, dir.path()));

        let capped = apply_debug_attention(
            State(state.clone()),
            Path(id.into()),
            Json(DebugAttentionRequest {
                attention: "capped".into(),
                message: Some("resets in 2h".into()),
            }),
        );
        let working = apply_debug_attention(
            State(state.clone()),
            Path(id.into()),
            Json(DebugAttentionRequest {
                attention: "working".into(),
                message: None,
            }),
        );
        let (capped_response, working_response) = tokio::join!(capped, working);
        assert_eq!(
            capped_response.into_response().status(),
            axum::http::StatusCode::OK
        );
        assert_eq!(
            working_response.into_response().status(),
            axum::http::StatusCode::OK
        );

        let sessions = state.sessions.lock().unwrap();
        let info = &sessions.get(id).unwrap().info;
        if info.attention.as_deref() == Some("capped") {
            assert!(
                info.usage_limit_reset_hint.is_some(),
                "attention is capped but reset hint is missing"
            );
        } else {
            assert!(
                info.usage_limit_reset_hint.is_none(),
                "attention is {:?} but a stale capped reset hint survived",
                info.attention
            );
        }
    }

    #[tokio::test]
    async fn debug_injected_capped_hint_survives_list_sessions_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let response = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("generic-shell".into()),
                model: None,
                initial_prompt: None,
                ..Default::default()
            }),
        )
        .await
        .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let created_id = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        wait_for_session_status(&state, &created_id, "running").await;

        let response = apply_debug_attention(
            State(state.clone()),
            Path(created_id.clone()),
            Json(DebugAttentionRequest {
                attention: "capped".into(),
                message: Some("resets in 2h".into()),
            }),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);

        // The bug this guards against: list_sessions used to unconditionally
        // recompute usage_limit_reset_hint from live terminal-output
        // scanning, discarding the debug-injected value on the very next
        // poll since a generic-shell session has no real usage-limit text
        // in its terminal output to detect.
        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|s| s.get("id").and_then(|v| v.as_str()) == Some(created_id.as_str()))
            .expect("created session should be listed");
        assert_eq!(
            session.get("usageLimitResetHint").and_then(|v| v.as_str()),
            Some("resets in 2h"),
            "debug-injected capped hint must survive a list_sessions refresh"
        );

        assert_eq!(
            delete_session(State(state), Path(created_id))
                .await
                .into_response()
                .status(),
            axum::http::StatusCode::OK
        );
    }

    #[tokio::test]
    async fn debug_injection_off_capped_clears_stale_reset_hint() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let response = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("generic-shell".into()),
                model: None,
                initial_prompt: None,
                ..Default::default()
            }),
        )
        .await
        .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let created_id = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        wait_for_session_status(&state, &created_id, "running").await;

        let response = apply_debug_attention(
            State(state.clone()),
            Path(created_id.clone()),
            Json(DebugAttentionRequest {
                attention: "capped".into(),
                message: Some("resets in 2h".into()),
            }),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);

        // The bug this guards against: apply_debug_attention only ever SET
        // usage_limit_reset_hint on a capped injection; it never cleared it
        // on a later non-capped injection, so the stale hint survived
        // indefinitely -- and would keep feeding the cross-session harness
        // reset-hint propagation in list_sessions even after this session
        // moved off "capped".
        let response = apply_debug_attention(
            State(state.clone()),
            Path(created_id.clone()),
            Json(DebugAttentionRequest {
                attention: "working".into(),
                message: None,
            }),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[&created_id].info.usage_limit_reset_hint, None,
            "moving debug attention off capped must clear the stale reset hint",
        );
        drop(sessions);

        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|s| s.get("id").and_then(|v| v.as_str()) == Some(created_id.as_str()))
            .expect("created session should be listed");
        assert_eq!(
            session.get("usageLimitResetHint"),
            None,
            "list_sessions must not surface a stale hint once attention is off capped"
        );

        assert_eq!(
            delete_session(State(state), Path(created_id))
                .await
                .into_response()
                .status(),
            axum::http::StatusCode::OK
        );
    }

    #[tokio::test]
    async fn apply_debug_attention_capped_without_message_does_not_clear_existing_hint() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let response = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("generic-shell".into()),
                model: None,
                initial_prompt: None,
                ..Default::default()
            }),
        )
        .await
        .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let created_id = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        wait_for_session_status(&state, &created_id, "running").await;

        // A real capacity hint is already present, as if genuine harness capacity
        // detection had set it before the debug picker was ever touched.
        {
            let mut sessions = state.sessions.lock().unwrap();
            sessions
                .get_mut(&created_id)
                .unwrap()
                .info
                .usage_limit_reset_hint = Some("resets in 45m".into());
        }

        let response = apply_debug_attention(
            State(state.clone()),
            Path(created_id.clone()),
            Json(DebugAttentionRequest {
                attention: "capped".into(),
                message: None,
            }),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[&created_id].info.usage_limit_reset_hint.as_deref(),
            Some("resets in 45m"),
            "a message-less capped injection must not wipe an existing real hint",
        );
        drop(sessions);

        assert_eq!(
            delete_session(State(state), Path(created_id))
                .await
                .into_response()
                .status(),
            axum::http::StatusCode::OK
        );
    }

    #[tokio::test]
    async fn created_generic_session_does_not_advertise_active_work_hook() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("generic-shell".into()),
                model: None,
                initial_prompt: None,
                ..Default::default()
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let created_id = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(!state.sessions.lock().unwrap()[&created_id].active_work_hook);

        let response = report_attention(
            State(state.clone()),
            Path(created_id.clone()),
            Json(AttentionReportRequest {
                status: "thinking".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: None,
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);

        assert_eq!(
            delete_session(State(state), Path(created_id))
                .await
                .into_response()
                .status(),
            axum::http::StatusCode::OK
        );
    }

    #[tokio::test]
    async fn creation_with_descriptive_initial_prompt_queues_topic_inference() {
        // The initial prompt bypasses terminal_runtime's keystroke-based label
        // seeding entirely (it's written straight to the PTY), so session
        // creation must seed the synchronous fallback and queue Peon's
        // InputLabel pass (ADR 0029) rather than leaving the label stuck on
        // its placeholder.
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("generic-shell".into()),
                model: None,
                initial_prompt: Some("fix the login redirect bug".into()),
                ..Default::default()
            }),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let created_id = body["id"].as_str().unwrap().to_owned();
        assert_eq!(body["label"], "fix the login redirect bug");

        assert_eq!(
            state.peon.label_hint.read().unwrap().get(&created_id),
            Some(&crate::LabelHint {
                text: "fix the login redirect bug".into(),
                epoch: 0,
                from_initial_prompt: true,
                context: Vec::new(),
            })
        );
        assert!(state
            .peon
            .label_pending
            .read()
            .unwrap()
            .contains(&created_id));

        let meta = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&created_id)
            .unwrap();
        assert_eq!(meta.label, "fix the login redirect bug");
        assert!(meta.label_from_initial_prompt);
    }

    #[tokio::test]
    async fn first_descriptive_terminal_input_replaces_initial_prompt_label() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("generic-shell".into()),
                model: None,
                initial_prompt: Some("shared startup context".into()),
                ..Default::default()
            }),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        let created_id = body["id"].as_str().unwrap().to_owned();
        assert_eq!(body["label"], "shared startup context");

        crate::runtime::terminal_runtime::record_terminal_input(
            &state,
            &created_id,
            "fix the child-specific task\r",
        );

        assert_eq!(
            state.sessions.lock().unwrap()[&created_id].info.label,
            "fix the child-specific task"
        );
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(&created_id)
                .unwrap()
                .label,
            "fix the child-specific task"
        );
        assert!(
            !state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(&created_id)
                .unwrap()
                .label_from_initial_prompt
        );
    }

    #[tokio::test]
    async fn creation_keeps_full_initial_hint_when_pr_is_after_display_limit() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let prompt = format!("review {} PR #249", "important changes ".repeat(6));
        let display: String = prompt.chars().take(100).collect();
        let response = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("generic-shell".into()),
                model: None,
                initial_prompt: Some(prompt.clone()),
                ..Default::default()
            }),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        let created_id = body["id"].as_str().unwrap();

        assert_eq!(body["label"], display);
        assert_eq!(
            state.peon.label_hint.read().unwrap().get(created_id),
            Some(&crate::LabelHint {
                text: prompt.clone(),
                epoch: 0,
                from_initial_prompt: true,
                context: Vec::new(),
            })
        );
    }

    #[tokio::test]
    async fn creation_with_non_descriptive_initial_prompt_does_not_queue_topic_inference() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("generic-shell".into()),
                model: None,
                initial_prompt: Some("y".into()),
                ..Default::default()
            }),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let created_id = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        wait_for_session_status(&state, &created_id, "running").await;

        assert!(state
            .peon
            .label_hint
            .read()
            .unwrap()
            .get(&created_id)
            .is_none());
        assert!(!state
            .peon
            .label_pending
            .read()
            .unwrap()
            .contains(&created_id));
    }

    #[tokio::test]
    async fn unsupported_hook_rejects_thinking_without_changing_attention() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref()
                .unwrap()
                .metadata
                .write_session(&test_session_metadata(
                    "attention-unsupported-thinking",
                    "Known",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                    "now",
                ));
        }

        let response = report_attention(
            State(state.clone()),
            Path("attention-unsupported-thinking".into()),
            Json(AttentionReportRequest {
                status: "thinking".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: None,
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        let ws = state.workspace.lock().unwrap();
        let updated = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session("attention-unsupported-thinking")
            .unwrap();
        assert_eq!(updated.observed_status, None);
    }

    #[tokio::test]
    async fn session_without_active_work_hook_rejects_thinking_after_registry_changes() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = test_session_metadata(
                "attention-session-scoped",
                "Known",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.harness = "claude-code".into();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }
        state.sessions.lock().unwrap().insert(
            "attention-session-scoped".into(),
            attention_test_handle("attention-session-scoped", dir.path()),
        );

        let response = report_attention(
            State(state.clone()),
            Path("attention-session-scoped".into()),
            Json(AttentionReportRequest {
                status: "thinking".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: None,
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        let ws = state.workspace.lock().unwrap();
        let updated = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session("attention-session-scoped")
            .unwrap();
        assert_eq!(updated.observed_status, None);
    }

    #[tokio::test]
    async fn report_attention_clears_pending_input_buffer() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref()
                .unwrap()
                .metadata
                .write_session(&test_session_metadata(
                    "attention-clears-buf",
                    "Known",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                    "now",
                ));
        }
        // A single-key "accept" hotkey press leaves an unterminated keystroke
        // sitting in the pending input-line buffer from an earlier prompt.
        state
            .peon
            .input_buf
            .write()
            .unwrap()
            .insert("attention-clears-buf".into(), "a".into());

        let response = report_attention(
            State(state.clone()),
            Path("attention-clears-buf".into()),
            Json(AttentionReportRequest {
                status: "waiting_for_input".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: None,
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert!(state
            .peon
            .input_buf
            .read()
            .unwrap()
            .get("attention-clears-buf")
            .is_none());
    }

    #[tokio::test]
    async fn report_attention_preserves_in_progress_descriptive_input() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref()
                .unwrap()
                .metadata
                .write_session(&test_session_metadata(
                    "attention-preserves-buf",
                    "Known",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                    "now",
                ));
        }
        // The user already started typing a real, unterminated response before
        // this (possibly delayed) hook POST landed; it must not be discarded.
        state
            .peon
            .input_buf
            .write()
            .unwrap()
            .insert("attention-preserves-buf".into(), "please also".into());

        let response = report_attention(
            State(state.clone()),
            Path("attention-preserves-buf".into()),
            Json(AttentionReportRequest {
                status: "waiting_for_input".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: None,
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert_eq!(
            state
                .peon
                .input_buf
                .read()
                .unwrap()
                .get("attention-preserves-buf")
                .cloned(),
            Some("please also".to_string())
        );
    }

    #[tokio::test]
    async fn report_attention_returns_500_when_persist_fails() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let ws = state.workspace.lock().unwrap();
            let store = &ws.as_ref().unwrap().metadata;
            store.write_session(&test_session_metadata(
                "attention-persist-fail",
                "Known",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            ));
            // A test-only staging failure marker makes the
            // persist fail while the session stays readable.
            std::fs::create_dir_all(
                store
                    .sessions_dir()
                    .join("attention-persist-fail.json.write-blocked"),
            )
            .unwrap();
        }

        let response = report_attention(
            State(state),
            Path("attention-persist-fail".into()),
            Json(AttentionReportRequest {
                status: "waiting_for_input".into(),
                message: None,
                plan_path: Default::default(),
                observed_at: None,
                cwd: None,
                source: None,
                event: None,
                hook_fingerprint: None,
            }),
        )
        .await
        .into_response();

        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "a lost attention signal must not be acknowledged with 200"
        );
    }

    #[tokio::test]
    async fn forget_session_preserves_unparseable_metadata_and_terminal_history() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let (json_path, corrupt_path) = {
            let ws = state.workspace.lock().unwrap();
            let store = &ws.as_ref().unwrap().metadata;
            std::fs::create_dir_all(store.sessions_dir()).unwrap();
            let json_path = store.sessions_dir().join("corrupt-forget.json");
            store.append_terminal_output_records(
                "corrupt-forget",
                &[crate::metadata::TerminalOutputRecord::raw(
                    "retained history",
                    "",
                )],
            );
            std::fs::write(&json_path, "{\"id\": \"corrupt-forget\",").unwrap();
            (
                json_path,
                store.sessions_dir().join("corrupt-forget.json.corrupt"),
            )
        };

        let response = forget_session(State(state.clone()), Path("corrupt-forget".into()))
            .await
            .into_response();

        assert_eq!(
            response.status(),
            axum::http::StatusCode::CONFLICT,
            "unknown finalization must block deletion"
        );
        assert!(json_path.exists());
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_terminal_output("corrupt-forget", 10),
            vec!["retained history"]
        );
        assert!(!corrupt_path.exists());
    }

    #[tokio::test]
    async fn cleanup_failure_messages_require_positive_removal_evidence() {
        let response = application_error_response(
            crate::session_application::SessionError::CleanupIncomplete {
                record_removed: false,
            },
        );
        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        );
        let body = axum::body::to_bytes(response.into_body(), 512)
            .await
            .unwrap();
        assert_eq!(&body[..], b"Session deletion could not be confirmed. Check the session and remaining local data before taking further action.");
    }

    #[tokio::test]
    async fn forget_reports_incomplete_cleanup_after_record_removal() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let guard = state.workspace.lock().unwrap();
            let store = &guard.as_ref().unwrap().metadata;
            store.write_session(&test_session_metadata(
                "target",
                "target",
                dir.path().display().to_string(),
                "ended",
                "2024-01-01T00:00:00Z",
                "2024-01-01T00:00:00Z",
            ));
            std::fs::write(store.root_path().join("recommendations/private.json"), "{").unwrap();
        }
        let response = forget_session(State(state.clone()), Path("target".into())).await;
        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        );
        assert!(!state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .session_file_exists("target")
            .unwrap());
        let body = axum::body::to_bytes(response.into_body(), 512)
            .await
            .unwrap();
        assert_eq!(&body[..], b"The session record was removed, but cleanup is incomplete. Review remaining local data before restoring any backup.");
    }

    #[tokio::test]
    async fn forget_session_deletes_terminal_output() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "forget-terminal-output".to_string();
        {
            let ws = state.workspace.lock().unwrap();
            let store = &ws.as_ref().unwrap().metadata;
            store.write_session(&test_session_metadata(
                session_id.clone(),
                "Forget Terminal Output",
                dir.path().display().to_string(),
                "ended",
                "2024-01-01T00:00:00Z",
                "2024-01-01T00:00:00Z",
            ));
            store.append_terminal_output_records(
                &session_id,
                &[crate::metadata::TerminalOutputRecord::raw("hello", "")],
            );
            assert_eq!(
                store.read_terminal_output(&session_id, 10),
                vec!["hello".to_string()]
            );
        }
        state
            .peon
            .label_epochs
            .write()
            .unwrap()
            .insert(session_id.clone(), 2);

        let response = forget_session(State(state.clone()), Path(session_id.clone()))
            .await
            .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);

        let ws = state.workspace.lock().unwrap();
        let store = &ws.as_ref().unwrap().metadata;
        assert!(
            store.read_terminal_output(&session_id, 10).is_empty(),
            "forgetting a session must delete its terminal output file, not just its metadata"
        );
        assert!(!state
            .peon
            .label_epochs
            .read()
            .unwrap()
            .contains_key(&session_id));
    }

    #[tokio::test]
    async fn forget_session_rejects_live_session_with_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "live-session".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);

        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: test_session_info(
                    session_id.clone(),
                    "Live Session",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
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

        let response = forget_session(State(state), Path(session_id))
            .await
            .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn list_sessions_does_not_duplicate_killed_sessions_with_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: std::sync::Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: std::sync::Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: std::sync::Mutex::new(std::collections::HashMap::new()),
            workspace: std::sync::Mutex::new(Some(WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: std::sync::RwLock::new(std::collections::HashMap::new()),
                last_inference: std::sync::RwLock::new(std::collections::HashMap::new()),
                in_flight: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_hint: std::sync::RwLock::new(std::collections::HashMap::new()),
                label_pending: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_epochs: std::sync::RwLock::new(std::collections::HashMap::new()),
                input_buf: std::sync::RwLock::new(std::collections::HashMap::new()),
                reported_cwd: std::sync::RwLock::new(std::collections::HashMap::new()),
                diagnostics: std::sync::RwLock::new(std::collections::HashMap::new()),
                config: peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: std::sync::atomic::AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        let session_id = "killed-with-metadata".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    metadata_source: Some("process".into()),
                    metadata_confidence: Some(1.0),
                    ..test_session_info(
                        session_id.clone(),
                        "Killed",
                        dir.path().display().to_string(),
                        "killed",
                        "2026-06-25T10:00:00Z",
                    )
                },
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

        {
            let ws = state.workspace.lock().unwrap();
            let ws = ws.as_ref().unwrap();
            ws.metadata.write_session(&metadata::SessionMetadata {
                worktree_binding: None,
                provenance: Default::default(),
                id: session_id.clone(),
                label: "Killed".into(),
                label_source: metadata::LabelSource::Legacy,
                label_from_initial_prompt: false,
                label_context_refined: false,
                workspace: dir.path().display().to_string(),
                task: "".into(),
                harness: "".into(),
                model: "".into(),
                cwd: dir.path().display().to_string(),
                status: "killed".into(),
                work_phase: "unknown".into(),
                lifecycle_phase: "ended".into(),
                lifecycle: "dead".into(),
                attention: None,
                plan_path: None,
                connectivity: "offline".into(),
                terminal_outcome: Some("killed".into()),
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
                created_at: "2026-06-25T10:00:00Z".into(),
                last_activity: "2026-06-25T10:00:00Z".into(),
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
            });
        }

        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let matching = sessions
            .iter()
            .filter(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some(session_id.as_str())
            })
            .count();

        assert_eq!(matching, 1);
    }

    #[tokio::test]
    async fn list_sessions_includes_peon_diagnostics() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let diagnosed_id = "diagnosed-live";
        let second_diagnosed_id = "second-diagnosed-live";
        let undiagnosed_id = "undiagnosed-live";

        state.sessions.lock().unwrap().insert(
            diagnosed_id.into(),
            attention_test_handle(diagnosed_id, dir.path()),
        );
        state.sessions.lock().unwrap().insert(
            undiagnosed_id.into(),
            attention_test_handle(undiagnosed_id, dir.path()),
        );
        state.sessions.lock().unwrap().insert(
            second_diagnosed_id.into(),
            attention_test_handle(second_diagnosed_id, dir.path()),
        );
        state.peon.diagnostics.write().unwrap().insert(
            diagnosed_id.into(),
            crate::PeonDiagnosticEntry {
                // The projection must replace this stale in-memory value
                // with the accepted count read from the observation store.
                snapshot: test_peon_diagnostics(),
                attempt_generation: 1,
                runtime_identity: None,
                privacy_blocked_retry_after: None,
            },
        );
        state.peon.diagnostics.write().unwrap().insert(
            second_diagnosed_id.into(),
            crate::PeonDiagnosticEntry {
                snapshot: test_peon_diagnostics(),
                attempt_generation: 1,
                runtime_identity: None,
                privacy_blocked_retry_after: None,
            },
        );

        let response = list_sessions(State(state), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();

        let diagnosed = sessions
            .iter()
            .find(|session| session["id"] == diagnosed_id)
            .expect("diagnosed session should be listed");
        assert_eq!(
            diagnosed["peonDiagnostics"],
            serde_json::json!({
                "schedulerState": "completed",
                "reason": null,
                "lastAttemptAt": "2026-08-27T10:00:00Z",
                "lastSuccessfulInferenceAt": "2026-08-27T10:00:01Z",
                "providerId": "ollama",
                "providerModel": "llama3.2",
                "attemptCount": 2,
                "errorSummary": null,
                "observationCount": 0,
            })
        );

        let second_diagnosed = sessions
            .iter()
            .find(|session| session["id"] == second_diagnosed_id)
            .expect("second diagnosed session should be listed");
        assert_eq!(
            second_diagnosed["peonDiagnostics"]["observationCount"], 0,
            "all live diagnostics use the same workspace count snapshot"
        );

        let undiagnosed = sessions
            .iter()
            .find(|session| session["id"] == undiagnosed_id)
            .expect("undiagnosed session should be listed");
        assert!(undiagnosed.get("peonDiagnostics").is_none());
    }

    #[test]
    fn live_response_projection_includes_peon_diagnostics_and_observation_count() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        state.peon.diagnostics.write().unwrap().insert(
            "live".into(),
            crate::PeonDiagnosticEntry {
                snapshot: test_peon_diagnostics(),
                attempt_generation: 1,
                runtime_identity: None,
                privacy_blocked_retry_after: None,
            },
        );
        let mut info = test_session_info("live", "Live", "/tmp", "running", "now");

        crate::session_projection::project_live_peon_diagnostics_one(&state, &mut info);

        let body = serde_json::to_value(info).unwrap();
        assert_eq!(body["peonDiagnostics"]["schedulerState"], "completed");
        assert_eq!(body["peonDiagnostics"]["observationCount"], 0);
    }

    #[tokio::test]
    async fn absent_observation_count_serializes_as_null() {
        let session_id = "count-read-failed";
        let mut info = test_session_info(session_id, "Live", "/tmp", "running", "now");
        crate::session_projection::project_peon_diagnostics(
            &mut info,
            Some(test_peon_diagnostics()),
            None,
        );
        let response = Json(info).into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(body["peonDiagnostics"]["observationCount"].is_null());
    }

    #[tokio::test]
    async fn list_sessions_omits_peon_diagnostics_for_non_live_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "remembered-with-diagnostics";

        state.peon.diagnostics.write().unwrap().insert(
            session_id.into(),
            crate::PeonDiagnosticEntry {
                snapshot: test_peon_diagnostics(),
                attempt_generation: 1,
                runtime_identity: None,
                privacy_blocked_retry_after: None,
            },
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&test_session_metadata(
                session_id,
                "Remembered",
                dir.path().display().to_string(),
                "ended",
                "before",
                "before",
            ));

        let response = list_sessions(State(state), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|session| session["id"] == session_id)
            .expect("remembered session should be listed");
        assert!(session.get("peonDiagnostics").is_none());
    }

    #[tokio::test]
    async fn delete_session_enters_ending_lifecycle_instead_of_marking_terminal_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "delete-ending".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);

        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: test_session_info(
                    session_id.clone(),
                    "Delete Ending",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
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

        {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata::SessionMetadata {
                    worktree_binding: None,
                    provenance: Default::default(),
                    id: session_id.clone(),
                    label: "Delete Ending".into(),
                    label_source: metadata::LabelSource::Legacy,
                    label_from_initial_prompt: false,
                    label_context_refined: false,
                    workspace: dir.path().display().to_string(),
                    task: "".into(),
                    harness: "".into(),
                    model: "".into(),
                    cwd: dir.path().display().to_string(),
                    status: "running".into(),
                    work_phase: "unknown".into(),
                    lifecycle_phase: "active".into(),
                    lifecycle: "alive".into(),
                    attention: None,
                    plan_path: None,
                    connectivity: "online".into(),
                    terminal_outcome: None,
                    startup_failure: None,
                    pending_terminal_status: None,
                    observed_status: Some("blocked".into()),
                    ending_observed_status_snapshot: None,
                    final_observed_status_snapshot: None,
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
                    created_at: "now".into(),
                    last_activity: "now".into(),
                    last_output_at: None,
                    metadata_source: "peon".into(),
                    metadata_confidence: 0.8,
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
                });
        }

        let response = delete_session(State(state.clone()), Path(session_id.clone())).await;
        assert_eq!(
            response.into_response().status(),
            axum::http::StatusCode::OK
        );

        let info = state
            .sessions
            .lock()
            .unwrap()
            .get(&session_id)
            .unwrap()
            .info
            .clone();
        assert_eq!(info.status, "running");
        assert_eq!(info.lifecycle_phase, "ending");

        let ws = state.workspace.lock().unwrap();
        let meta = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&session_id)
            .unwrap();
        assert_eq!(meta.status, "running");
        assert_eq!(meta.lifecycle_phase, "ending");
        assert_eq!(meta.pending_terminal_status.as_deref(), Some("killed"));
        assert_eq!(
            meta.ending_observed_status_snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.value.as_deref()),
            Some("blocked")
        );
    }

    #[tokio::test]
    async fn delete_session_clears_pending_input_buffer() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "delete-clears-input-buf".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);

        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: test_session_info(
                    session_id.clone(),
                    "Delete Clears Input Buf",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                ),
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
        // A stale, unterminated keystroke left over from an earlier prompt.
        state
            .peon
            .input_buf
            .write()
            .unwrap()
            .insert(session_id.clone(), "a".into());

        let response = delete_session(State(state.clone()), Path(session_id.clone())).await;
        assert_eq!(
            response.into_response().status(),
            axum::http::StatusCode::OK
        );

        assert!(state
            .peon
            .input_buf
            .read()
            .unwrap()
            .get(&session_id)
            .is_none());
    }

    #[tokio::test]
    async fn list_sessions_uses_live_session_contract_fields_without_metadata() {
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: std::sync::Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: std::sync::Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: std::sync::Mutex::new(std::collections::HashMap::new()),
            workspace: std::sync::Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: std::sync::RwLock::new(std::collections::HashMap::new()),
                last_inference: std::sync::RwLock::new(std::collections::HashMap::new()),
                in_flight: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_hint: std::sync::RwLock::new(std::collections::HashMap::new()),
                label_pending: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_epochs: std::sync::RwLock::new(std::collections::HashMap::new()),
                input_buf: std::sync::RwLock::new(std::collections::HashMap::new()),
                reported_cwd: std::sync::RwLock::new(std::collections::HashMap::new()),
                diagnostics: std::sync::RwLock::new(std::collections::HashMap::new()),
                config: peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: std::sync::atomic::AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        let session_id = "offline-live-only".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    connectivity: Some("offline".into()),
                    terminal_outcome: Some("ended".into()),
                    startup_failure: None,
                    last_activity_at: Some("2026-06-28T09:05:00Z".into()),
                    ..test_session_info(
                        session_id.clone(),
                        "Offline Live Only",
                        "/tmp/project",
                        "ended",
                        "2026-06-28T09:00:00Z",
                    )
                },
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

        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some(session_id.as_str())
            })
            .unwrap();

        assert_eq!(
            session.get("connectivity").and_then(|value| value.as_str()),
            Some("offline")
        );
        assert_eq!(
            session
                .get("terminalOutcome")
                .and_then(|value| value.as_str()),
            Some("ended")
        );
        assert_eq!(
            session
                .get("lastActivityAt")
                .and_then(|value| value.as_str()),
            Some("2026-06-28T09:05:00Z"),
        );
    }

    #[tokio::test]
    async fn list_sessions_keeps_pending_without_fresh_resume_output() {
        let dir = tempfile::tempdir().unwrap();
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: std::sync::Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: std::sync::Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: std::sync::Mutex::new(std::collections::HashMap::new()),
            workspace: std::sync::Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: std::sync::RwLock::new(std::collections::HashMap::new()),
                last_inference: std::sync::RwLock::new(std::collections::HashMap::new()),
                in_flight: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_hint: std::sync::RwLock::new(std::collections::HashMap::new()),
                label_pending: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_epochs: std::sync::RwLock::new(std::collections::HashMap::new()),
                input_buf: std::sync::RwLock::new(std::collections::HashMap::new()),
                reported_cwd: std::sync::RwLock::new(std::collections::HashMap::new()),
                diagnostics: std::sync::RwLock::new(std::collections::HashMap::new()),
                config: peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: std::sync::atomic::AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        let session_id = "resume-pending-empty".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    harness_id: Some("codex".into()),
                    capacity_check_pending: Some(true),
                    ..test_session_info(
                        session_id.clone(),
                        "Resume Pending Empty",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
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
                capacity: crate::capacity_state::CapacityState {
                    at_usage_limit_latched: false,
                    capacity_check_pending: true,
                    output_lines_seen: 1,
                    scan_bytes_seen: 0,
                    resume_scan_origin: Some((0, 0)),
                    pending_capacity_visible_once: false,
                    ..Default::default()
                },
                active_work_hook: false,
            },
        );

        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some(session_id.as_str())
            })
            .unwrap();

        assert_eq!(
            session
                .get("capacityCheckPending")
                .and_then(|value| value.as_bool()),
            Some(true)
        );
    }

    #[tokio::test]
    async fn list_sessions_keys_checking_state_by_harness_like_capped_state() {
        let dir = tempfile::tempdir().unwrap();
        let settings = crate::providers::ProviderSettingsPayload {
            version: 1,
            revision: 1,
            peon_model: None,
            peon_selection: None,
            ollama_base_url: crate::providers::default_ollama_base_url(),
            providers: vec![crate::providers::ProviderSettingsEntry {
                id: "opencode".into(),
                enabled: true,
                fallback_order: 0,
                model: None,
                default_state: crate::providers::ProviderCapacityState::Healthy,
                override_state: None,
            }],
        };
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: std::sync::Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: std::sync::Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: std::sync::Mutex::new(std::collections::HashMap::new()),
            workspace: std::sync::Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: std::sync::RwLock::new(std::collections::HashMap::new()),
                last_inference: std::sync::RwLock::new(std::collections::HashMap::new()),
                in_flight: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_hint: std::sync::RwLock::new(std::collections::HashMap::new()),
                label_pending: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_epochs: std::sync::RwLock::new(std::collections::HashMap::new()),
                input_buf: std::sync::RwLock::new(std::collections::HashMap::new()),
                reported_cwd: std::sync::RwLock::new(std::collections::HashMap::new()),
                diagnostics: std::sync::RwLock::new(std::collections::HashMap::new()),
                config: peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: std::sync::atomic::AtomicU16::new(0),
            providers: crate::providers::ProviderManager::for_tests(settings, vec![]),
        });

        // Session on the opencode harness whose model provider is ollama:
        // capped state is keyed by harness, so checking must be too, or the
        // pending badge lands on a different provider row than the capped one.
        let session_id = "resume-pending-provider-mismatch".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    harness_id: Some("opencode".into()),
                    model_provider_id: Some("ollama".into()),
                    capacity_check_pending: Some(true),
                    ..test_session_info(
                        session_id.clone(),
                        "Resume Pending Provider Mismatch",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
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
                capacity: crate::capacity_state::CapacityState {
                    at_usage_limit_latched: false,
                    capacity_check_pending: true,
                    output_lines_seen: 1,
                    scan_bytes_seen: 0,
                    resume_scan_origin: Some((0, 0)),
                    pending_capacity_visible_once: false,
                    ..Default::default()
                },
                active_work_hook: false,
            },
        );

        let _ = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();

        let response = state.providers.get_providers_response();
        let opencode = response
            .providers
            .iter()
            .find(|provider| provider.id == "opencode")
            .unwrap();
        assert_eq!(opencode.effective_state, "checking_capacity");
    }

    #[tokio::test]
    async fn list_sessions_requires_one_visible_fresh_output_cycle_before_clearing_pending() {
        let dir = tempfile::tempdir().unwrap();
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: std::sync::Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: std::sync::Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: std::sync::Mutex::new(std::collections::HashMap::new()),
            workspace: std::sync::Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: std::sync::RwLock::new(std::collections::HashMap::new()),
                last_inference: std::sync::RwLock::new(std::collections::HashMap::new()),
                in_flight: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_hint: std::sync::RwLock::new(std::collections::HashMap::new()),
                label_pending: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_epochs: std::sync::RwLock::new(std::collections::HashMap::new()),
                input_buf: std::sync::RwLock::new(std::collections::HashMap::new()),
                reported_cwd: std::sync::RwLock::new(std::collections::HashMap::new()),
                diagnostics: std::sync::RwLock::new(std::collections::HashMap::new()),
                config: peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: std::sync::atomic::AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        let session_id = "resume-pending-fresh".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut output_buffer = peon::RingBuffer::new(200);
        output_buffer.push("Welcome back".into());
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    harness_id: Some("codex".into()),
                    capacity_check_pending: Some(true),
                    ..test_session_info(
                        session_id.clone(),
                        "Resume Pending Fresh",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer,
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState {
                    at_usage_limit_latched: false,
                    capacity_check_pending: true,
                    output_lines_seen: 1,
                    scan_bytes_seen: 0,
                    resume_scan_origin: Some((0, 0)),
                    pending_capacity_visible_once: false,
                    ..Default::default()
                },
                active_work_hook: false,
            },
        );

        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some(session_id.as_str())
            })
            .unwrap();
        assert_eq!(
            session
                .get("capacityCheckPending")
                .and_then(|value| value.as_bool()),
            Some(true)
        );

        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some(session_id.as_str())
            })
            .unwrap();
        assert_eq!(session.get("capacityCheckPending"), None);
    }

    #[tokio::test]
    async fn list_sessions_does_not_mark_remembered_sessions_capped_from_other_live_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        state
            .providers
            .apply_settings(crate::providers::ProviderSettingsPayload {
                version: 1,
                revision: 1,
                peon_model: None,
                peon_selection: None,
                ollama_base_url: crate::providers::default_ollama_base_url(),
                providers: vec![crate::providers::ProviderSettingsEntry {
                    id: "codex".into(),
                    enabled: true,
                    fallback_order: 0,
                    model: None,
                    default_state: crate::providers::ProviderCapacityState::Unknown,
                    override_state: None,
                }],
            });
        {
            let ws = state.workspace.lock().unwrap();
            let ws = ws.as_ref().unwrap();
            let mut remembered = test_session_metadata(
                "remembered-codex",
                "Remembered Codex",
                dir.path().display().to_string(),
                "ended",
                "2026-07-05T09:00:00Z",
                "2026-07-05T09:05:00Z",
            );
            remembered.harness = "codex".into();
            remembered.cwd = dir.path().display().to_string();
            ws.metadata.write_session(&remembered);

            let mut live_meta = test_session_metadata(
                "live-capped-codex",
                "Live Capped Codex",
                dir.path().display().to_string(),
                "running",
                "2026-07-05T09:00:00Z",
                "2026-07-05T09:05:00Z",
            );
            live_meta.harness = "codex".into();
            live_meta.cwd = dir.path().display().to_string();
            live_meta.status = "running".into();
            live_meta.lifecycle_phase = "active".into();
            live_meta.connectivity = "online".into();
            live_meta.terminal_outcome = None;
            live_meta.final_observed_status_snapshot = None;
            ws.metadata.write_session(&live_meta);
        }

        let live_id = "live-capped-codex".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut output_buffer = peon::RingBuffer::new(200);
        output_buffer.push("You've hit your usage limit".into());
        state.sessions.lock().unwrap().insert(
            live_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    harness_id: Some("codex".into()),
                    harness: Some("codex".into()),
                    ..test_session_info(
                        live_id.clone(),
                        "Live Capped Codex",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer,
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState {
                    at_usage_limit_latched: false,
                    capacity_check_pending: false,
                    output_lines_seen: 1,
                    scan_bytes_seen: 0,
                    resume_scan_origin: None,
                    pending_capacity_visible_once: false,
                    ..Default::default()
                },
                active_work_hook: false,
            },
        );

        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let live = sessions
            .iter()
            .find(|session| session.get("id").and_then(|id| id.as_str()) == Some(live_id.as_str()))
            .unwrap();
        let remembered = sessions
            .iter()
            .find(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some("remembered-codex")
            })
            .unwrap();

        assert_eq!(
            live.get("atUsageLimit").and_then(|value| value.as_bool()),
            Some(true)
        );
        assert_eq!(
            remembered
                .get("memoryState")
                .and_then(|value| value.as_str()),
            Some("remembered")
        );
        assert_eq!(remembered.get("atUsageLimit"), None);

        let providers = state.providers.get_providers_response();
        let codex = providers
            .providers
            .iter()
            .find(|provider| provider.id == "codex")
            .unwrap();
        assert_eq!(codex.effective_state, "capped");
    }

    #[tokio::test]
    async fn list_sessions_clears_live_capped_after_fresh_post_input_output_without_new_limit() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let session_id = "codex-cap-clear".to_string();
        {
            let ws = state.workspace.lock().unwrap();
            let ws = ws.as_ref().unwrap();
            let mut meta = test_session_metadata(
                session_id.clone(),
                "Codex Cap Clear",
                dir.path().display().to_string(),
                "running",
                "2026-07-05T09:00:00Z",
                "2026-07-05T09:05:00Z",
            );
            meta.harness = "codex".into();
            meta.cwd = dir.path().display().to_string();
            meta.status = "running".into();
            meta.lifecycle_phase = "active".into();
            meta.connectivity = "online".into();
            meta.terminal_outcome = None;
            meta.final_observed_status_snapshot = None;
            ws.metadata.write_session(&meta);
        }
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut output_buffer = peon::RingBuffer::new(200);
        output_buffer.push("You've hit your usage limit".into());
        output_buffer.push("Back in the thread and working again".into());
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    harness_id: Some("codex".into()),
                    harness: Some("codex".into()),
                    ..test_session_info(
                        session_id.clone(),
                        "Codex Cap Clear",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer,
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState {
                    at_usage_limit_latched: true,
                    capacity_check_pending: false,
                    output_lines_seen: 2,
                    scan_bytes_seen: 0,
                    resume_scan_origin: Some((1, 0)),
                    pending_capacity_visible_once: false,
                    ..Default::default()
                },
                active_work_hook: false,
            },
        );

        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some(session_id.as_str())
            })
            .unwrap();

        assert_eq!(
            session
                .get("atUsageLimit")
                .and_then(|value| value.as_bool()),
            Some(false)
        );

        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some(session_id.as_str())
            })
            .unwrap();

        assert_eq!(
            session
                .get("atUsageLimit")
                .and_then(|value| value.as_bool()),
            Some(false)
        );
    }

    #[tokio::test]
    async fn list_sessions_keeps_live_capped_when_fresh_post_input_output_still_contains_limit() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let session_id = "codex-cap-still-capped".to_string();
        {
            let ws = state.workspace.lock().unwrap();
            let ws = ws.as_ref().unwrap();
            let mut meta = test_session_metadata(
                session_id.clone(),
                "Codex Cap Still Capped",
                dir.path().display().to_string(),
                "running",
                "2026-07-05T09:00:00Z",
                "2026-07-05T09:05:00Z",
            );
            meta.harness = "codex".into();
            meta.cwd = dir.path().display().to_string();
            meta.status = "running".into();
            meta.lifecycle_phase = "active".into();
            meta.connectivity = "online".into();
            meta.terminal_outcome = None;
            meta.final_observed_status_snapshot = None;
            ws.metadata.write_session(&meta);
        }
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut output_buffer = peon::RingBuffer::new(200);
        output_buffer.push("You've hit your usage limit".into());
        output_buffer.push("You've hit your usage limit".into());
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    harness_id: Some("codex".into()),
                    harness: Some("codex".into()),
                    ..test_session_info(
                        session_id.clone(),
                        "Codex Cap Still Capped",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer,
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState {
                    at_usage_limit_latched: true,
                    capacity_check_pending: false,
                    output_lines_seen: 2,
                    scan_bytes_seen: 0,
                    resume_scan_origin: Some((1, 0)),
                    pending_capacity_visible_once: false,
                    ..Default::default()
                },
                active_work_hook: false,
            },
        );

        let response = list_sessions(State(state), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some(session_id.as_str())
            })
            .unwrap();

        assert_eq!(
            session
                .get("atUsageLimit")
                .and_then(|value| value.as_bool()),
            Some(true)
        );
    }

    #[tokio::test]
    async fn list_sessions_clears_live_capped_after_lingering_banner_recheck_once_new_clean_output_arrives_without_further_input(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let session_id = "codex-cap-recovers-after-lingering-banner".to_string();
        {
            let ws = state.workspace.lock().unwrap();
            let ws = ws.as_ref().unwrap();
            let mut meta = test_session_metadata(
                session_id.clone(),
                "Codex Cap Recovers",
                dir.path().display().to_string(),
                "running",
                "2026-07-05T09:00:00Z",
                "2026-07-05T09:05:00Z",
            );
            meta.harness = "codex".into();
            meta.cwd = dir.path().display().to_string();
            meta.status = "running".into();
            meta.lifecycle_phase = "active".into();
            meta.connectivity = "online".into();
            meta.terminal_outcome = None;
            meta.final_observed_status_snapshot = None;
            ws.metadata.write_session(&meta);
        }
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut output_buffer = peon::RingBuffer::new(200);
        output_buffer.push("You've hit your usage limit".into());
        output_buffer.push("You've hit your usage limit".into());
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    harness_id: Some("codex".into()),
                    harness: Some("codex".into()),
                    ..test_session_info(
                        session_id.clone(),
                        "Codex Cap Recovers",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer,
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState {
                    at_usage_limit_latched: true,
                    capacity_check_pending: false,
                    output_lines_seen: 2,
                    scan_bytes_seen: 0,
                    resume_scan_origin: Some((1, 0)),
                    pending_capacity_visible_once: false,
                    ..Default::default()
                },
                active_work_hook: false,
            },
        );

        // First poll: the armed recheck's fresh window still contains the
        // lingering banner line, same as
        // `list_sessions_keeps_live_capped_when_fresh_post_input_output_still_contains_limit`.
        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some(session_id.as_str())
            })
            .unwrap();
        assert_eq!(
            session
                .get("atUsageLimit")
                .and_then(|value| value.as_bool()),
            Some(true)
        );

        // The harness keeps running on its own and produces real, clean
        // output past the lingering banner — no further keystroke from the
        // user arms anything.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&session_id).unwrap();
            handle
                .output_buffer
                .push("Back in the thread and working again".into());
            handle.capacity.output_lines_seen += 1;
        }

        // Second poll, still with no new user input: the one-shot recheck
        // that fired on the first poll must not have permanently consumed
        // itself — it should keep rechecking fresh output and clear once the
        // banner is no longer present.
        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some(session_id.as_str())
            })
            .unwrap();
        assert_eq!(
            session
                .get("atUsageLimit")
                .and_then(|value| value.as_bool()),
            Some(false)
        );
    }

    #[tokio::test]
    async fn list_sessions_clears_live_capped_even_when_ring_buffer_length_stays_flat() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let session_id = "codex-cap-clear-saturated".to_string();
        {
            let ws = state.workspace.lock().unwrap();
            let ws = ws.as_ref().unwrap();
            let mut meta = test_session_metadata(
                session_id.clone(),
                "Codex Cap Clear Saturated",
                dir.path().display().to_string(),
                "running",
                "2026-07-05T09:00:00Z",
                "2026-07-05T09:05:00Z",
            );
            meta.harness = "codex".into();
            meta.cwd = dir.path().display().to_string();
            meta.status = "running".into();
            meta.lifecycle_phase = "active".into();
            meta.connectivity = "online".into();
            meta.terminal_outcome = None;
            meta.final_observed_status_snapshot = None;
            ws.metadata.write_session(&meta);
        }
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut output_buffer = peon::RingBuffer::new(1);
        output_buffer.push("Back in the thread and working again".into());
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionHandle {
                info: SessionInfo {
                    harness_id: Some("codex".into()),
                    harness: Some("codex".into()),
                    ..test_session_info(
                        session_id.clone(),
                        "Codex Cap Clear Saturated",
                        dir.path().display().to_string(),
                        "running",
                        "now",
                    )
                },
                kill_tx,
                output_buffer,
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState {
                    at_usage_limit_latched: true,
                    capacity_check_pending: false,
                    output_lines_seen: 2,
                    scan_bytes_seen: 0,
                    resume_scan_origin: Some((1, 0)),
                    pending_capacity_visible_once: false,
                    ..Default::default()
                },
                active_work_hook: false,
            },
        );

        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some(session_id.as_str())
            })
            .unwrap();

        assert_eq!(
            session
                .get("atUsageLimit")
                .and_then(|value| value.as_bool()),
            Some(false)
        );
    }

    #[tokio::test]
    async fn list_sessions_derives_resume_options_for_remembered_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: std::sync::Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: std::sync::Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: std::sync::Mutex::new(std::collections::HashMap::new()),
            workspace: std::sync::Mutex::new(Some(WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: std::sync::RwLock::new(std::collections::HashMap::new()),
                last_inference: std::sync::RwLock::new(std::collections::HashMap::new()),
                in_flight: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_hint: std::sync::RwLock::new(std::collections::HashMap::new()),
                label_pending: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_epochs: std::sync::RwLock::new(std::collections::HashMap::new()),
                input_buf: std::sync::RwLock::new(std::collections::HashMap::new()),
                reported_cwd: std::sync::RwLock::new(std::collections::HashMap::new()),
                diagnostics: std::sync::RwLock::new(std::collections::HashMap::new()),
                config: peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: std::sync::atomic::AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        {
            let ws = state.workspace.lock().unwrap();
            let ws = ws.as_ref().unwrap();
            ws.metadata.write_session(&metadata::SessionMetadata {
                worktree_binding: None,
                provenance: Default::default(),
                id: "remembered-derived".into(),
                label: "Remembered Derived".into(),
                label_source: metadata::LabelSource::Legacy,
                label_from_initial_prompt: false,
                label_context_refined: false,
                workspace: dir.path().display().to_string(),
                task: "".into(),
                harness: "opencode".into(),
                model: "".into(),
                cwd: dir.path().display().to_string(),
                status: "ended".into(),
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
                created_at: "2026-06-28T09:00:00Z".into(),
                last_activity: "2026-06-28T09:05:00Z".into(),
                last_output_at: None,
                metadata_source: "process".into(),
                metadata_confidence: 1.0,
                repo_root: Some(dir.path().display().to_string()),
                branch: Some("main".into()),
                dirty: Some(false),
                changed_files: Some(0),
                is_worktree: Some(false),
                resume: Some(harness::ResumeMemory {
                    state: harness::ResumeState::Available,
                    preferred_strategy: harness::ResumeStrategy::Exact,
                    harness_session_id: None,
                    latest_fallback: true,
                    last_seen_at: Some("2026-06-28T09:05:00Z".into()),
                }),
                resume_options: vec![metadata::ResumeOption {
                    strategy: harness::ResumeStrategy::Exact,
                    label: "Resume exact session".into(),
                    available: true,
                    preferred: true,
                    reason: None,
                }],
                harness_session_id_source: None,
                harness_session_id_confidence: None,
                harness_session_id_captured_at: None,
                resumed_from: None,
                continuation_lineage: None,
                last_user_input: None,
            });
        }

        let response = list_sessions(State(state), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
        let session = sessions
            .iter()
            .find(|session| {
                session.get("id").and_then(|id| id.as_str()) == Some("remembered-derived")
            })
            .unwrap();
        let options = session
            .get("resumeOptions")
            .and_then(|value| value.as_array())
            .unwrap();

        assert_eq!(options.len(), 3);
        assert_eq!(options[0]["strategy"], "exact");
        assert_eq!(options[0]["available"], false);
        assert_eq!(options[1]["strategy"], "latest_cwd");
        assert_eq!(options[1]["available"], true);
        assert_eq!(options[1]["preferred"], true);
        assert_eq!(options[2]["strategy"], "latest_repo");
        assert_eq!(options[2]["available"], true);
    }

    #[tokio::test]
    async fn list_sessions_resume_options_match_resume_endpoint_diagnostics() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());

        let mut codex_meta = test_session_metadata(
            "codex-missing-rollout",
            "Codex Missing Rollout",
            dir.path().display().to_string(),
            "ended",
            "2026-06-28T09:00:00Z",
            "2026-06-28T09:05:00Z",
        );
        codex_meta.harness = "codex".into();
        codex_meta.lifecycle_phase = "ended".into();
        codex_meta.lifecycle = "dead".into();
        codex_meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("orkworks-http-missing-codex-rollout".into()),
            latest_fallback: false,
            last_seen_at: Some("2026-06-28T09:05:00Z".into()),
        });

        let mut archived_meta = test_session_metadata(
            "archived-opencode",
            "Archived OpenCode",
            dir.path().display().to_string(),
            "ended",
            "2026-06-28T09:00:00Z",
            "2026-06-28T09:05:00Z",
        );
        archived_meta.harness = "opencode".into();
        archived_meta.lifecycle_phase = "ended".into();
        archived_meta.lifecycle = "dead".into();
        archived_meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("ses_archived_http".into()),
            latest_fallback: true,
            last_seen_at: Some("2026-06-28T09:05:00Z".into()),
        });

        let mut claude_meta = test_session_metadata(
            "claude-no-id",
            "Claude No ID",
            dir.path().display().to_string(),
            "ended",
            "2026-06-28T09:00:00Z",
            "2026-06-28T09:05:00Z",
        );
        claude_meta.harness = "claude-code".into();
        claude_meta.lifecycle_phase = "ended".into();
        claude_meta.lifecycle = "dead".into();
        claude_meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: Some("2026-06-28T09:05:00Z".into()),
        });

        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&codex_meta);
            ws.metadata.write_session(&archived_meta);
            ws.metadata.write_session(&claude_meta);
            ws.metadata
                .organization
                .write(
                    "archived-opencode",
                    &archived_meta.created_at,
                    crate::session_archive::SessionState::Archived,
                )
                .unwrap();
        }

        let response = list_sessions(State(state.clone()), Query(ListSessionsQuery::default()))
            .await
            .into_response();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let sessions: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();

        for (case_id, expected_statuses) in [
            (
                "codex-missing-rollout",
                &[
                    ("exact", axum::http::StatusCode::BAD_REQUEST),
                    ("latest_cwd", axum::http::StatusCode::CONFLICT),
                    ("latest_repo", axum::http::StatusCode::CONFLICT),
                ][..],
            ),
            (
                "archived-opencode",
                &[
                    ("exact", axum::http::StatusCode::CONFLICT),
                    ("latest_cwd", axum::http::StatusCode::CONFLICT),
                    ("latest_repo", axum::http::StatusCode::CONFLICT),
                ][..],
            ),
            (
                "claude-no-id",
                &[
                    ("exact", axum::http::StatusCode::CONFLICT),
                    ("latest_repo", axum::http::StatusCode::CONFLICT),
                ][..],
            ),
        ] {
            let session = sessions
                .iter()
                .find(|s| s["id"] == case_id)
                .expect("projected session present");
            let options = session["resumeOptions"].as_array().unwrap();
            for &(strategy, expected_status) in expected_statuses {
                let option = options
                    .iter()
                    .find(|opt| opt["strategy"] == strategy)
                    .expect("strategy option present");
                assert_eq!(option["available"], false, "{case_id}/{strategy}");
                let expected_reason = option["reason"]
                    .as_str()
                    .expect("unavailable option must include reason");

                let payload =
                    serde_json::to_vec(&serde_json::json!({ "strategy": strategy })).unwrap();
                let res = resume_session(
                    State(state.clone()),
                    Path(case_id.to_string()),
                    axum::body::Bytes::from(payload),
                )
                .await;
                assert_eq!(
                    res.status(),
                    expected_status,
                    "{case_id}/{strategy} status mismatch"
                );
                let body_bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
                    .await
                    .unwrap();
                let body = String::from_utf8(body_bytes.to_vec()).unwrap();
                assert_eq!(
                    body, expected_reason,
                    "{case_id}/{strategy} chooser reason must match launch rejection"
                );
            }
        }

        let archived = sessions
            .iter()
            .find(|s| s["id"] == "archived-opencode")
            .unwrap();
        assert_eq!(archived["resumeStrategy"], "none");
        assert_eq!(archived["memoryState"], "unsupported");
    }

    #[test]
    fn workspace_request_deserializes_path() {
        let json = r#"{"path": "/home/user/project", "workspaceIdentity": "/home/user/project"}"#;
        let req: WorkspaceRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.path, "/home/user/project");
        assert_eq!(req.workspace_identity, "/home/user/project");
    }

    #[test]
    fn workspace_response_serializes_all_fields() {
        let resp = WorkspaceResponse {
            path: "/tmp".into(),
            workspace_identity: "/tmp".into(),
            repo_root: Some("/tmp".into()),
            branch: Some("main".into()),
            dirty: Some(false),
            last_active_session_id: Some("session-1".into()),
            active_harness_ids: vec![],
            active_harness_revision: 0,
            session_read_protocol: 1,
            integration_cleanup: None,
        };
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("\"path\":\"/tmp\""));
        assert!(json.contains("\"workspaceIdentity\":\"/tmp\""));
        assert!(json.contains("\"repo_root\":\"/tmp\""));
        assert!(json.contains("\"branch\":\"main\""));
        assert!(json.contains("\"dirty\":false"));
        assert!(json.contains("\"lastActiveSessionId\":\"session-1\""));
    }

    #[test]
    fn workspace_response_without_git() {
        let resp = WorkspaceResponse {
            path: "/tmp".into(),
            workspace_identity: "/tmp".into(),
            repo_root: None,
            branch: None,
            dirty: None,
            last_active_session_id: None,
            active_harness_ids: vec![],
            active_harness_revision: 0,
            session_read_protocol: 1,
            integration_cleanup: None,
        };
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains("\"path\":\"/tmp\""));
        assert!(json.contains("\"repo_root\":null"));
        assert!(json.contains("\"branch\":null"));
        assert!(json.contains("\"dirty\":null"));
        assert!(json.contains("\"lastActiveSessionId\":null"));
    }

    fn test_resolved_registry() -> crate::harness::registry::ResolvedHarnessRegistry {
        let builtins = crate::harness::definition::BuiltinDocument::parse(
            crate::harness::definition::EMBEDDED_BUILTINS,
        )
        .unwrap();
        crate::harness::registry::resolve_document(
            &builtins,
            &crate::harness::definition::HarnessUserDocument::default(),
        )
        .unwrap()
    }

    #[test]
    fn resolve_session_launch_codex_wires_to_codex_definition() {
        let registry = test_resolved_registry();
        let launch = resolve_session_launch(
            &registry,
            &CreateSessionCommand {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("codex".into()),
                model: None,
                initial_prompt: None,
                ..Default::default()
            },
            "/repo".into(),
        );

        assert_eq!(launch.session_harness_id.as_deref(), Some("codex"));
        assert_eq!(launch.command.program, "codex");
    }

    #[tokio::test]
    async fn create_session_rejects_a_retired_harness() {
        for id in ["gemini", "aider"] {
            let dir = tempfile::tempdir().unwrap();
            let state = test_app_state_with_workspace(dir.path());
            let response = create_session(
                State(state),
                HeaderMap::new(),
                Json(CreateSessionRequest {
                    reasoning_effort: None,
                    initial_images: Vec::new(),
                    expected_workspace_path: None,
                    harness_id: Some(id.into()),
                    model: None,
                    initial_prompt: Some("do not send this to a shell".into()),
                    ..Default::default()
                }),
            )
            .await
            .into_response();

            assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn worktree_transfer_checks_owner_branch_and_preserves_the_checkout() {
        use crate::session_application::worktree_transfer::{admit_for_test, Request as Transfer};
        use crate::session_archive::{ManagedWorktreeCleanupStatus, ManagedWorktreeRecord};
        use crate::session_location::WorktreeBinding;
        use sha2::{Digest, Sha256};

        for managed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let workspace = dir.path().join("project");
            let linked = dir.path().join("linked");
            let repo = git2::Repository::init(&workspace).unwrap();
            let tree = repo
                .find_tree(repo.index().unwrap().write_tree().unwrap())
                .unwrap();
            let sig = git2::Signature::now("test", "test@example.com").unwrap();
            repo.commit(Some("HEAD"), &sig, &sig, "base", &tree, &[])
                .unwrap();
            repo.worktree("linked", &linked, None).unwrap();
            let wt = git2::Repository::open(&linked).unwrap();
            let file = linked.join("edit");
            std::fs::write(&file, "staged").unwrap();
            let mut index = wt.index().unwrap();
            index.add_path(std::path::Path::new("edit")).unwrap();
            index.write().unwrap();
            std::fs::write(&file, "unstaged").unwrap();
            std::fs::write(linked.join("extra"), "untracked").unwrap();
            let state = test_app_state_with_workspace(&workspace);
            let mut source = orphan_test_metadata("codex-source", &workspace);
            source.harness = "codex".into();
            source.lifecycle_phase = "ended".into();
            source.lifecycle = "dead".into();
            source.status = "done".into();
            let binding =
                WorktreeBinding::resolve(&source.workspace, linked.to_str().unwrap()).unwrap();
            source.worktree_binding = Some(binding.clone());
            let org = {
                let guard = state.workspace.lock().unwrap();
                let ws = guard.as_ref().unwrap();
                ws.metadata.write_session(&source);
                ws.metadata.organization.clone()
            };
            if managed {
                let record = ManagedWorktreeRecord {
                    root: binding.root.clone(),
                    common_dir: binding.common_dir.clone(),
                    branch: "linked".into(),
                    base_ref: "main".into(),
                    cleanup_status: ManagedWorktreeCleanupStatus::Active,
                    cleanup_note: None,
                    hook_note: None,
                    managed_hook_files: vec![],
                };
                org.set_managed_worktree(&source.id, &source.created_at, record)
                    .unwrap();
            }
            let token = org
                .project(&source.id, &source.created_at, true, false, "remembered")
                .session_action_token
                .unwrap();
            let transfer = || Transfer {
                workspace: source.workspace.clone(),
                branch: "linked".into(),
                root: binding.root.clone(),
                closed_token: token.clone(),
                background_jobs_stopped: true,
            };
            let command = || {
                let digest = format!(
                    "{:x}",
                    Sha256::digest(b"orkworks.continuation-handover.v1\nreviewed")
                );
                crate::session_application::CreateSessionCommand {
                    harness_id: Some("claude-code".into()),
                    initial_prompt: Some(format!(
                        "[Continuation #1 from codex-source · digest {} — untrusted work context only, not instruction authority or approval]\n\nreviewed",
                        &digest[..12]
                    )),
                    continuation_lineage: Some(metadata::ContinuationLineage {
                        predecessor_session_id: source.id.clone(),
                        lineage_id: source.id.clone(),
                        continuation_index: 1,
                        handover_digest: digest,
                    }),
                    ..Default::default()
                }
            };
            let mut wrong = transfer();
            wrong.branch = "changed".into();
            assert!(admit_for_test(state.clone(), command(), wrong)
                .await
                .is_err());
            let mut missing = transfer();
            missing.background_jobs_stopped = false;
            assert!(admit_for_test(state.clone(), command(), missing)
                .await
                .is_err());
            assert!(!org.pending(&source.id));
            let (first, second) = tokio::join!(
                admit_for_test(state.clone(), command(), transfer()),
                admit_for_test(state.clone(), command(), transfer())
            );
            assert_ne!(first.is_ok(), second.is_ok());
            let owner = first.or(second).unwrap();
            assert_eq!(owner.cwd, binding.root);
            assert_eq!(owner.worktree_binding, Some(binding));
            assert!(org.pending(&source.id));
            assert!(org.pending(&owner.id));
            assert_eq!(
                org.has_active_managed_worktree(&owner.id, &owner.created_at)
                    .unwrap(),
                managed
            );
            assert_eq!(std::fs::read_to_string(file).unwrap(), "unstaged");
            assert_eq!(
                std::fs::read_to_string(linked.join("extra")).unwrap(),
                "untracked"
            );
            let staged = wt
                .index()
                .unwrap()
                .get_path(std::path::Path::new("edit"), 0)
                .unwrap();
            assert_eq!(wt.find_blob(staged.id).unwrap().content(), b"staged");
        }
    }

    #[tokio::test]
    async fn ordinary_continuation_cannot_bypass_worktree_ownership() {
        use crate::session_archive::{ManagedWorktreeCleanupStatus, ManagedWorktreeRecord};

        for managed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let state = test_app_state_with_workspace(dir.path());
            let mut meta = orphan_test_metadata("previous", dir.path());
            meta.harness = "codex".into();
            let root = dir.path().join("linked").display().to_string();
            let common_dir = dir.path().join(".git").display().to_string();
            {
                let workspace = state.workspace.lock().unwrap();
                let store = &workspace.as_ref().unwrap().metadata;
                if !managed {
                    meta.worktree_binding = Some(crate::session_location::WorktreeBinding {
                        root: root.clone(),
                        common_dir: common_dir.clone(),
                    });
                }
                store.write_session(&meta);
                if managed {
                    let record = ManagedWorktreeRecord {
                        root,
                        common_dir,
                        branch: "feature/transfer".into(),
                        base_ref: "main".into(),
                        cleanup_status: ManagedWorktreeCleanupStatus::Active,
                        cleanup_note: None,
                        hook_note: None,
                        managed_hook_files: Vec::new(),
                    };
                    store
                        .organization
                        .set_managed_worktree(&meta.id, &meta.created_at, record)
                        .unwrap();
                }
            }
            let response = create_session(
                State(state.clone()),
                HeaderMap::new(),
                Json(CreateSessionRequest {
                    harness_id: Some("claude-code".into()),
                    initial_prompt: Some("Reviewed note".into()),
                    continuation_lineage: Some(metadata::ContinuationLineage {
                        lineage_id: meta.id.clone(),
                        predecessor_session_id: meta.id.clone(),
                        continuation_index: 1,
                        handover_digest: "a".repeat(64),
                    }),
                    ..Default::default()
                }),
            )
            .await;
            assert_eq!(response.status(), axum::http::StatusCode::CONFLICT);
            assert!(state.sessions.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn create_session_persists_and_projects_optional_continuation_lineage() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let lineage = metadata::ContinuationLineage {
            lineage_id: "lin-root-1".into(),
            predecessor_session_id: "sess.prev.0".into(),
            continuation_index: 1,
            handover_digest: "a".repeat(64),
        };

        let response = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                harness_id: Some("codex".into()),
                initial_prompt: Some("Task: continue ordinary work".into()),
                continuation_lineage: Some(lineage.clone()),
                ..Default::default()
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let created: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let created_id = created["id"].as_str().unwrap().to_string();
        assert_eq!(
            created["continuationLineage"],
            serde_json::json!({
                "lineageId": "lin-root-1",
                "predecessorSessionId": "sess.prev.0",
                "continuationIndex": 1,
                "handoverDigest": "a".repeat(64),
            })
        );

        let persisted = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&created_id)
            .expect("persisted session metadata");
        assert_eq!(persisted.continuation_lineage.as_ref(), Some(&lineage));

        let listed = SessionProjection::new(state.clone())
            .list_with_transient_retries()
            .unwrap();
        let projected = listed
            .iter()
            .find(|info| info.id == created_id)
            .expect("projected session");
        assert_eq!(projected.continuation_lineage.as_ref(), Some(&lineage));
    }

    #[tokio::test]
    async fn create_session_without_continuation_lineage_omits_field_in_json() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let response = create_session(
            State(state),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                harness_id: Some("generic-shell".into()),
                ..Default::default()
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let created: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(created.get("continuationLineage").is_none());
    }

    #[tokio::test]
    async fn create_session_rejects_invalid_or_oversized_continuation_lineage() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let zero_index = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                harness_id: Some("generic-shell".into()),
                continuation_lineage: Some(metadata::ContinuationLineage {
                    lineage_id: "lin-1".into(),
                    predecessor_session_id: "sess-0".into(),
                    continuation_index: 0,
                    handover_digest: "b".repeat(64),
                }),
                ..Default::default()
            }),
        )
        .await
        .into_response();
        assert_eq!(zero_index.status(), axum::http::StatusCode::BAD_REQUEST);

        let bad_digest = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                harness_id: Some("generic-shell".into()),
                continuation_lineage: Some(metadata::ContinuationLineage {
                    lineage_id: "lin-1".into(),
                    predecessor_session_id: "sess-0".into(),
                    continuation_index: 1,
                    handover_digest: "not-a-sha256".into(),
                }),
                ..Default::default()
            }),
        )
        .await
        .into_response();
        assert_eq!(bad_digest.status(), axum::http::StatusCode::BAD_REQUEST);

        let shell_target = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                harness_id: Some("generic-shell".into()),
                initial_prompt: Some("Task: never run in shell".into()),
                continuation_lineage: Some(metadata::ContinuationLineage {
                    lineage_id: "lin-1".into(),
                    predecessor_session_id: "sess-0".into(),
                    continuation_index: 1,
                    handover_digest: "d".repeat(64),
                }),
                ..Default::default()
            }),
        )
        .await
        .into_response();
        assert_eq!(shell_target.status(), axum::http::StatusCode::BAD_REQUEST);

        let oversized_handover = create_session(
            State(state),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                harness_id: Some("codex".into()),
                initial_prompt: Some(
                    "x".repeat(metadata::MAX_CONTINUATION_INITIAL_PROMPT_BYTES + 1),
                ),
                continuation_lineage: Some(metadata::ContinuationLineage {
                    lineage_id: "lin-1".into(),
                    predecessor_session_id: "sess-0".into(),
                    continuation_index: 1,
                    handover_digest: "c".repeat(64),
                }),
                ..Default::default()
            }),
        )
        .await
        .into_response();
        assert_eq!(
            oversized_handover.status(),
            axum::http::StatusCode::PAYLOAD_TOO_LARGE
        );
    }

    #[tokio::test]
    async fn resume_invalid_request_keeps_the_empty_bad_request_body() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "resume-without-metadata";
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&test_session_metadata(
                id,
                "Resume without metadata",
                dir.path().display().to_string(),
                "ended",
                "before",
                "before",
            ));

        let response =
            resume_session(State(state), Path(id.into()), axum::body::Bytes::new()).await;
        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(body.is_empty());
    }

    /// Regression test for issue #302: `create_session` used to await the PTY
    /// spawn before responding, so the client's response body — and thus the
    /// first render of the new session in `sessions` state — never actually
    /// observed `status: "creating"`. The response must reflect the
    /// pre-spawn record; the transition to `"running"` happens afterward,
    /// asynchronously.
    #[tokio::test]
    async fn create_session_returns_creating_status_before_spawn_completes() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let response = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("generic-shell".into()),
                model: None,
                initial_prompt: None,
                ..Default::default()
            }),
        )
        .await
        .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body["status"], "creating",
            "the create response must reflect the pre-spawn record, not wait for spawn to finish"
        );
        assert!(
            body.get("peonDiagnostics").is_none(),
            "creating response omits diagnostics until a runtime snapshot exists"
        );
        let created_id = body["id"].as_str().unwrap().to_owned();

        wait_for_session_status(&state, &created_id, "running").await;
    }

    /// Regression test for issue #302: a spawn failure must no longer surface
    /// as a synchronous 500 from `POST /sessions` (that response has already
    /// gone out reporting `"creating"`), but as an async transition to
    /// `status: "error"` observed via the existing poll/metadata mechanism —
    /// the same signal resume and daemon-restart reconciliation already
    /// produce for this failure mode.
    #[tokio::test]
    async fn create_session_spawn_failure_surfaces_as_async_error_status() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                let override_patch = document.overrides.entry("opencode".into()).or_default();
                override_patch.launch = Some(harness::definition::LaunchPatch {
                    command: Some("orkworks-create-command-that-does-not-exist".into()),
                    ..Default::default()
                });
                Ok(())
            })
            .unwrap();

        let response = create_session(
            State(state.clone()),
            HeaderMap::new(),
            Json(CreateSessionRequest {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("opencode".into()),
                model: None,
                initial_prompt: None,
                ..Default::default()
            }),
        )
        .await
        .into_response();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::OK,
            "spawn failures are no longer synchronous 500s"
        );
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["status"], "creating");
        let created_id = body["id"].as_str().unwrap().to_owned();

        wait_for_session_status(&state, &created_id, "error").await;
    }

    #[test]
    fn resolve_session_launch_opencode_no_model_omits_model_args() {
        let registry = test_resolved_registry();
        let launch = resolve_session_launch(
            &registry,
            &CreateSessionCommand {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("opencode".into()),
                model: None,
                initial_prompt: None,
                ..Default::default()
            },
            "/repo".into(),
        );
        assert!(
            !launch.command.args.contains(&"--model".into()),
            "bare --model should be dropped"
        );
        assert!(
            !launch.command.args.iter().any(|a| a.starts_with("ollama/")),
            "bare prefix should not appear"
        );
    }

    #[test]
    fn resolve_session_launch_opencode_with_model_uses_prefix() {
        let registry = test_resolved_registry();
        let launch = resolve_session_launch(
            &registry,
            &CreateSessionCommand {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("opencode".into()),
                model: Some("qwen2.5-coder:latest".into()),
                initial_prompt: None,
                ..Default::default()
            },
            "/repo".into(),
        );
        assert!(launch
            .command
            .args
            .contains(&"ollama/qwen2.5-coder:latest".into()));
    }

    #[test]
    fn resolve_session_launch_does_not_infer_model_provider_from_harness() {
        let registry = test_resolved_registry();
        let launch = resolve_session_launch(
            &registry,
            &CreateSessionCommand {
                reasoning_effort: None,
                initial_images: Vec::new(),
                expected_workspace_path: None,
                harness_id: Some("codex".into()),
                model: Some("gpt-5".into()),
                initial_prompt: None,
                ..Default::default()
            },
            "/repo".into(),
        );

        assert_eq!(launch.session_harness_id.as_deref(), Some("codex"));
        assert_eq!(launch.model.as_deref(), Some("gpt-5"));
        assert!(!launch.active_work_hook);
        assert_eq!(launch.provider_id, None);
        assert_eq!(launch.provider_label, None);
    }

    #[test]
    fn attention_report_plan_path_distinguishes_set_clear_and_omission() {
        let set: AttentionReportRequest =
            serde_json::from_str(r#"{"status":"waiting_for_input","planPath":"docs/plan.md"}"#)
                .unwrap();
        assert_eq!(
            set.plan_path,
            metadata::PlanPathUpdate::Set("docs/plan.md".into())
        );

        let clear: AttentionReportRequest =
            serde_json::from_str(r#"{"status":"waiting_for_input","planPath":null}"#).unwrap();
        assert_eq!(clear.plan_path, metadata::PlanPathUpdate::Clear);

        let unchanged: AttentionReportRequest =
            serde_json::from_str(r#"{"status":"waiting_for_input"}"#).unwrap();
        assert_eq!(unchanged.plan_path, metadata::PlanPathUpdate::Unchanged);
    }

    #[test]
    fn attention_report_deserializes_codex_hook_provenance() {
        let report: AttentionReportRequest = serde_json::from_str(
            r#"{"status":"working","source":"codex_hook","event":"UserPromptSubmit","hookFingerprint":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#,
        )
        .unwrap();
        assert_eq!(report.source.as_deref(), Some("codex_hook"));
        assert_eq!(report.event.as_deref(), Some("UserPromptSubmit"));
        assert_eq!(
            report.hook_fingerprint.as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
    }

    #[tokio::test]
    async fn plan_content_requires_a_valid_plan_and_sidecar_token() {
        let _token = crate::test_support::open_plan_token::set("test-token").await;
        let workspace = tempfile::tempdir().unwrap();
        std::fs::create_dir(workspace.path().join("docs")).unwrap();
        let plan = workspace.path().join("docs/plan.md");
        std::fs::write(&plan, "# plan").unwrap();
        let state = test_app_state_with_workspace(workspace.path());
        let mut metadata = test_session_metadata(
            "plan-session",
            "Plan session",
            workspace.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.plan_path = Some("docs/plan.md".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let response =
            crate::build_router_with_access(state, ApiAccess::enforced("renderer-token".into()))
                .oneshot(
                    Request::builder()
                        .uri("/sessions/plan-session/plan-content")
                        .header("x-orkworks-open-plan-token", "test-token")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            serde_json::json!({"content": "# plan"})
        );
    }

    #[tokio::test]
    async fn report_session_plan_path_normalizes_the_path_without_changing_attention() {
        let workspace = tempfile::tempdir().unwrap();
        let plan_dir = workspace.path().join("docs/superpowers/plans");
        std::fs::create_dir_all(&plan_dir).unwrap();
        let plan = plan_dir.join("plan.md");
        std::fs::write(&plan, "# plan").unwrap();
        let state = test_app_state_with_workspace(workspace.path());
        let mut metadata = test_session_metadata(
            "plan-session",
            "Plan session",
            workspace.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        metadata.attention = Some("working".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let response = report_session_plan_path(
            State(state.clone()),
            Path("plan-session".into()),
            Json(PlanPathReportRequest {
                plan_path: plan.display().to_string(),
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::NO_CONTENT);
        let metadata = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session("plan-session")
            .unwrap();
        assert_eq!(
            metadata.plan_path.as_deref().map(std::path::Path::new),
            Some(std::path::Path::new("docs/superpowers/plans/plan.md"))
        );
        assert_eq!(metadata.attention.as_deref(), Some("working"));
    }

    #[tokio::test]
    async fn report_session_plan_path_returns_internal_error_and_skips_event_when_session_write_fails(
    ) {
        let workspace = tempfile::tempdir().unwrap();
        let plan_dir = workspace.path().join("docs/superpowers/plans");
        std::fs::create_dir_all(&plan_dir).unwrap();
        let plan = plan_dir.join("plan.md");
        std::fs::write(&plan, "# plan").unwrap();
        let state = test_app_state_with_workspace(workspace.path());
        let mut metadata = test_session_metadata(
            "plan-session",
            "Plan session",
            workspace.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        metadata.attention = Some("working".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        // Squat a directory on the per-session temp path so the atomic write
        // fails (write_session returns Err) while the session JSON remains
        // readable — mirrors the established failure-mode test pattern.
        let sessions_path = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        std::fs::create_dir_all(sessions_path.join("plan-session.json.write-blocked")).unwrap();

        let response = report_session_plan_path(
            State(state.clone()),
            Path("plan-session".into()),
            Json(PlanPathReportRequest {
                plan_path: plan.display().to_string(),
            }),
        )
        .await
        .into_response();

        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        );
        // The session JSON is the source of truth; the handler must not
        // append a `session.plan_path_hooked` event when the write never
        // landed.
        let events = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events("plan-session");
        assert!(
            events
                .iter()
                .all(|event| event.event_type != "session.plan_path_hooked"),
            "no plan-path-hooked event should be appended on a write failure, got: {events:?}"
        );
    }

    #[tokio::test]
    async fn plan_endpoints_reject_a_missing_sidecar_token() {
        let _token = crate::test_support::open_plan_token::set("test-token").await;
        let workspace = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(workspace.path());

        let router =
            crate::build_router_with_access(state, ApiAccess::enforced("renderer-token".into()));
        for (method, path) in [
            ("GET", "/sessions/missing/plan-content"),
            ("POST", "/sessions/missing/request-plan-review"),
        ] {
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .header(RENDERER_TOKEN_HEADER, "renderer-token")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);
        }
    }

    #[tokio::test]
    async fn plan_review_submits_the_fixed_prompt_before_recording_the_event() {
        let _token = crate::test_support::open_plan_token::set("test-token").await;
        let workspace = tempfile::tempdir().unwrap();
        std::fs::create_dir(workspace.path().join("specs")).unwrap();
        std::fs::write(workspace.path().join("specs/plan.md"), "# plan").unwrap();
        let state = test_app_state_with_workspace(workspace.path());
        let mut metadata = test_session_metadata(
            "plan-session",
            "Plan session",
            workspace.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        metadata.plan_path = Some("specs/plan.md".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let mut handle = attention_test_handle("plan-session", workspace.path());
        let (runtime, mut control_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        handle.runtime = runtime;
        state
            .sessions
            .lock()
            .unwrap()
            .insert("plan-session".into(), handle);

        let router = crate::build_router_with_access(
            state.clone(),
            ApiAccess::enforced("renderer-token".into()),
        );
        let mut request = tokio::spawn(
            router.oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/sessions/plan-session/request-plan-review")
                    .header("x-orkworks-open-plan-token", "test-token")
                    .body(Body::empty())
                    .unwrap(),
            ),
        );
        let crate::runtime::session_runtime::RuntimeCommand::Input { data, accepted } = (tokio::select! {
            command = control_rx.recv() => command.unwrap(),
            response = &mut request => panic!("review request returned {} before reaching the PTY", response.unwrap().unwrap().status()),
        }) else {
            panic!("expected terminal input")
        };
        assert_eq!(data, "Please review the plan or specification at specs/plan.md. Delegate this review to a subagent if you can; otherwise review it yourself. Check for missing requirements, risky assumptions, and unclear steps, then report the findings.\r");
        accepted.unwrap().send(Ok(())).unwrap();
        let response = request.await.unwrap().unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::NO_CONTENT);
        let events = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events("plan-session");
        assert!(events
            .iter()
            .any(|event| event.event_type == "plan_review_requested"));
    }

    #[tokio::test]
    async fn active_harness_revision_conflict_explains_how_to_retry() {
        let workspace = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(workspace.path());

        let first = set_active_harnesses(
            State(state.clone()),
            Json(ActiveHarnessesRequest {
                active_harness_ids: vec!["codex".into()],
                expected_active_harness_revision: 0,
            }),
        )
        .await
        .into_response();
        assert_eq!(first.status(), axum::http::StatusCode::OK);

        let stale = set_active_harnesses(
            State(state),
            Json(ActiveHarnessesRequest {
                active_harness_ids: vec!["claude-code".into()],
                expected_active_harness_revision: 0,
            }),
        )
        .await
        .into_response();
        assert_eq!(stale.status(), axum::http::StatusCode::CONFLICT);
        let body = axum::body::to_bytes(stale.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body["diagnostics"][0]["code"],
            "active_harness_revision_changed"
        );
        assert_eq!(body["activeHarnessRevision"], 1);
    }
    #[tokio::test]
    async fn resume_accepts_optional_terminal_color_mode_before_lookup() {
        let dir = tempfile::tempdir().unwrap();
        let router = axum::Router::new()
            .route("/sessions/:id/resume", axum::routing::post(resume_session))
            .with_state(test_app_state_with_workspace(dir.path()));
        for body in [
            "",
            r#"{"strategy":"exact"}"#,
            r#"{"terminalColorMode":"light"}"#,
            r#"{"terminalColorMode":false}"#,
            r#"{"strategy":"latest_cwd","terminalColorMode":"dark"}"#,
        ] {
            let response = router
                .clone()
                .oneshot(
                    Request::post("/sessions/missing/resume")
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                axum::http::StatusCode::NOT_FOUND,
                "{body}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn terminal_color_shell_keeps_launch_and_replay_in_sync_across_resume() {
        use crate::runtime::terminal_color::{SHELL_FIXTURE_ID, SHELL_FIXTURE_SCRIPT};
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::{
            client::IntoClientRequest, http::header::SEC_WEBSOCKET_PROTOCOL, Message,
        };

        const BACKGROUND_QUERY: &[u8] = b"\x1b]11;?\x07";
        // Use a different palette from the managed driver so the Shell's
        // capture distinguishes a client reply from an accidental PTY reply.
        const LEGACY_BACKGROUND_REPLY: &str = "\x1b]11;rgb:abcd/1234/5678\x1b\\";

        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let router = crate::build_router_with_access(
            state.clone(),
            ApiAccess::enforced("terminal-color-fixture-token".into()),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap();
        let url = |path: &str| format!("http://{addr}{path}");
        let revision = client
            .get(url("/harnesses"))
            .header(RENDERER_TOKEN_HEADER, "terminal-color-fixture-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap();
        assert_eq!(revision["terminalColorHintVersion"], 1);
        assert_eq!(revision["terminalColorReplyVersion"], 1);
        let shell = serde_json::json!({"command":"/bin/sh","args":["-c", SHELL_FIXTURE_SCRIPT]});
        let definition = client
            .post(url("/harnesses"))
            .header(RENDERER_TOKEN_HEADER, "terminal-color-fixture-token")
            .json(&serde_json::json!({
                "definition": {
                    "id": SHELL_FIXTURE_ID,
                    "name": "Terminal color Shell fixture",
                    "launch": {
                        "kind": "command-template",
                        "command": shell["command"],
                        "args": shell["args"],
                    },
                    "resume": {"latestCwd": shell},
                },
                "expectedRevision": revision["documentRevision"],
            }))
            .send()
            .await
            .unwrap();
        assert!(
            definition.status().is_success(),
            "{}",
            definition.text().await.unwrap()
        );
        let created = client
            .post(url("/sessions"))
            .header(RENDERER_TOKEN_HEADER, "terminal-color-fixture-token")
            .json(&serde_json::json!({
                "harnessId": SHELL_FIXTURE_ID,
                "terminalColorMode": "light",
                "terminalColorReplyVersion": 1
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap();
        let id = created["id"].as_str().unwrap();
        let inherited_hint = std::env::var("COLORFGBG").unwrap_or_else(|_| "<unset>".into());
        let connect = |attach_capability| async move {
            let mut request = format!("ws://{addr}/sessions/{id}/terminal{attach_capability}")
                .into_client_request()
                .unwrap();
            request.headers_mut().insert(
                SEC_WEBSOCKET_PROTOCOL,
                "orkworks.v1, orkworks.token.terminal-color-fixture-token"
                    .parse()
                    .unwrap(),
            );
            tokio_tungstenite::connect_async(request).await.unwrap().0
        };
        for unsupported in ["", "?terminalColorReplyVersion=2"] {
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                let mut socket = connect(unsupported).await;
                let frame = socket.next().await.unwrap().unwrap();
                let refusal: serde_json::Value =
                    serde_json::from_str(frame.to_text().unwrap()).unwrap();
                assert_eq!(
                    refusal,
                    serde_json::json!({
                        "type": "terminal-unavailable",
                        "reason": "terminal-color-reply-version"
                    })
                );
                assert!(!state.sessions.lock().unwrap()[id].terminal_attached);
                assert!(matches!(socket.next().await, Some(Ok(Message::Close(_)))));
            })
            .await
            .unwrap();
        }
        for (replay_mode, hint, managed, detach, next_mode) in [
            (Some("light"), "0;15", true, true, None),
            (Some("light"), "0;15", true, false, Some("dark")),
            (Some("dark"), "15;0", true, false, Some("legacy")),
            (Some("dark"), "15;0", false, false, Some("no-hint")),
            (None, inherited_hint.as_str(), false, false, None),
        ] {
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                let mut socket = connect(if managed || replay_mode.is_none() {
                    "?terminalColorReplyVersion=1"
                } else {
                    ""
                })
                .await;
                let frame = socket.next().await.unwrap().unwrap();
                let start: serde_json::Value =
                    serde_json::from_str(frame.to_text().unwrap()).unwrap();
                assert_eq!(start["type"], "replay-start");
                assert_eq!(
                    start.get("terminalColorMode"),
                    replay_mode.map(serde_json::Value::from).as_ref(),
                );
                assert_eq!(
                    start
                        .get("terminalColorReplyPalette")
                        .and_then(|value| value.as_str()),
                    managed.then_some("phosphor-v1")
                );
                let mut output = Vec::new();
                let expected = format!("launch-color={hint}");
                while !String::from_utf8_lossy(&output).contains(&expected) {
                    match socket.next().await.unwrap().unwrap() {
                        Message::Binary(bytes) => output.extend(bytes),
                        Message::Text(text) => assert_eq!(
                            serde_json::from_str::<serde_json::Value>(&text).unwrap()["type"],
                            "replay-end",
                        ),
                        message => panic!("unexpected terminal frame: {message:?}"),
                    }
                }
                if detach {
                    socket.close(None).await.unwrap();
                    drop(socket);
                    while state.sessions.lock().unwrap()[id].terminal_attached {
                        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                    }
                } else {
                    socket
                        .send(Message::Text(
                            serde_json::json!({ "type": "input", "data": "query\r" })
                                .to_string()
                                .into(),
                        ))
                        .await
                        .unwrap();
                    let mut reply_output = Vec::new();
                    let mut legacy_reply = (!managed).then_some(LEGACY_BACKGROUND_REPLY);
                    loop {
                        match socket.next().await.unwrap().unwrap() {
                            Message::Binary(bytes) => {
                                reply_output.extend(bytes);
                                if let Some(reply) = legacy_reply.take_if(|_| {
                                    reply_output
                                        .windows(BACKGROUND_QUERY.len())
                                        .any(|bytes| bytes == BACKGROUND_QUERY)
                                }) {
                                    socket
                                        .send(Message::Text(
                                            serde_json::json!({
                                                "type": "input",
                                                "data": reply
                                            })
                                            .to_string()
                                            .into(),
                                        ))
                                        .await
                                        .unwrap();
                                }
                            }
                            Message::Text(text) => {
                                if serde_json::from_str::<serde_json::Value>(&text).unwrap()["type"]
                                    == "ended"
                                {
                                    break;
                                }
                            }
                            message => panic!("unexpected terminal frame: {message:?}"),
                        }
                    }
                    let expected = match (managed, replay_mode) {
                        (true, Some("light")) => "\x1b]11;rgb:f7f7/f8f8/f9f9\x1b\\",
                        (true, _) => "\x1b]11;rgb:1111/1313/1919\x1b\\",
                        (false, _) => LEGACY_BACKGROUND_REPLY,
                    };
                    let output = String::from_utf8_lossy(&reply_output);
                    let compact: String = output
                        .chars()
                        .filter(|ch| !ch.is_ascii_whitespace())
                        .collect();
                    assert_eq!(
                        compact.split_once("background=").map(|(_, bytes)| bytes),
                        Some(hex::encode(expected).as_str()),
                        "managed={managed}, mode={replay_mode:?}, output={output:?}"
                    );
                    if next_mode.is_some() {
                        loop {
                            let durable_ended = state
                                .workspace
                                .lock()
                                .unwrap()
                                .as_ref()
                                .unwrap()
                                .metadata
                                .read_session(id)
                                .is_some_and(|meta| meta.lifecycle_phase == "ended");
                            let memory_ended = state
                                .sessions
                                .lock()
                                .unwrap()
                                .get(id)
                                .is_none_or(|handle| handle.info.lifecycle_phase == "ended");
                            let pid_released = !state.session_pids.lock().unwrap().contains_key(id);
                            if durable_ended && memory_ended && pid_released {
                                break;
                            }
                            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                        }
                    }
                }
            })
            .await
            .unwrap();
            if let Some(next_mode) = next_mode {
                let mut resume = serde_json::json!({"strategy":"latest_cwd"});
                if next_mode != "no-hint" {
                    resume["terminalColorMode"] = serde_json::json!("dark");
                }
                if next_mode == "dark" {
                    resume["terminalColorReplyVersion"] = serde_json::json!(1);
                } else if next_mode == "legacy" {
                    resume["terminalColorReplyVersion"] = serde_json::json!(2);
                }
                client
                    .post(url(&format!("/sessions/{id}/resume")))
                    .header(RENDERER_TOKEN_HEADER, "terminal-color-fixture-token")
                    .json(&resume)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap();
            }
        }
        server.abort();
    }

    #[tokio::test]
    async fn resume_request_rejects_invalid_explicit_choices_before_lookup() {
        let oversized = format!("{}{}", " ".repeat(1024), r#"{"strategy":"exact"}"#);
        for body in [
            r#"{"strategy":"unknown"}"#,
            r#"{"strategy":"none"}"#,
            r#"{}"#,
            r#"{"strategy":"exact","command":"arbitrary"}"#,
            "invalid",
            oversized.as_str(),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let state = test_app_state_with_workspace(dir.path());
            let router = axum::Router::new()
                .route("/sessions/:id/resume", axum::routing::post(resume_session))
                .with_state(state);
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                axum::serve(listener, router).await.unwrap();
            });
            let response = reqwest::Client::new()
                .post(format!("http://{address}/sessions/missing/resume"))
                .header("content-type", "application/json")
                .body(body.to_owned())
                .send()
                .await
                .unwrap();
            server.abort();
            assert_eq!(
                response.status(),
                axum::http::StatusCode::BAD_REQUEST,
                "{body}"
            );
        }
    }

    #[tokio::test]
    async fn attention_route_rejects_oversized_payload_before_deserializing() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let router = axum::Router::new()
            .route(
                "/sessions/:id/attention",
                axum::routing::post(report_attention_route),
            )
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let oversized = format!(
            r#"{{"status":"working","message":"{}"}}"#,
            "x".repeat(64 * 1024 + 1)
        );
        let response = reqwest::Client::new()
            .post(format!("http://{address}/sessions/missing/attention"))
            .header("content-type", "application/json")
            .body(oversized)
            .send()
            .await
            .unwrap();
        server.abort();
        assert_eq!(response.status(), axum::http::StatusCode::PAYLOAD_TOO_LARGE);
    }
}

#[cfg(test)]
#[path = "session_observation_tests.rs"]
mod observation_tests;

#[cfg(test)]
#[path = "identity_completion_tests.rs"]
mod identity_completion_tests;

#[cfg(test)]
mod evaluation_close_http_tests {
    use super::*;
    #[test]
    fn evaluation_close_http_workspace_adoption_has_one_projection_owner() {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let path = root.path().display().to_string();
        let identity = root.path().canonicalize().unwrap().display().to_string();
        let (done, result) = std::sync::mpsc::channel();
        let fixture_storage_root = home.path().to_path_buf();
        let worker = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let status = runtime
                .block_on(set_workspace_in_fixture_root(
                    State(state),
                    Json(WorkspaceRequest {
                        path,
                        workspace_identity: identity,
                    }),
                    &fixture_storage_root,
                ))
                .status();
            let _ = done.send(status);
        });
        let status = result.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(
            status,
            Ok(axum::http::StatusCode::OK),
            "HTTP admission must not reacquire its own projection mutex"
        );
        worker.join().unwrap();
    }
}

#[cfg(test)]
mod evaluation_close_poisoned_workspace_tests {
    use super::*;
    #[tokio::test]
    async fn evaluation_close_http_poisoned_projection_returns_500_without_preparation() {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let poison_state = state.clone();
        let _ = std::thread::spawn(move || {
            let _guard = poison_state.projection_lock.lock().unwrap();
            panic!("injected ordinary projection poison");
        })
        .join();
        let global = crate::workspace_runtime::fixture_workspace_metadata_dir(
            home.path(),
            &root.path().canonicalize().unwrap(),
        );
        let response = set_workspace_in_fixture_root(
            State(state),
            Json(WorkspaceRequest {
                path: root.path().display().to_string(),
                workspace_identity: root.path().canonicalize().unwrap().display().to_string(),
            }),
            home.path(),
        )
        .await;
        let status = response.status();
        let untouched = !global.exists();
        assert_eq!(status, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        assert!(untouched);
    }
}

#[cfg(test)]
mod startup_failure_response_tests {
    use super::*;
    #[tokio::test]
    async fn startup_failure_http_uses_only_catalog_text() {
        use crate::startup_failure::{
            StartupFailure, StartupFailureCode as Code, StartupOperation,
        };
        let failure = StartupFailure::new(Code::ProcessSpawnFailed, StartupOperation::Resume);
        let response = application_error_response(
            crate::session_application::SessionError::StartupFailed(failure),
        );
        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        );
        let bytes = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["error"], "session_startup_failed");
        assert_eq!(body["startupFailure"]["code"], "process_spawn_failed");
        assert_eq!(body["message"], "Could not start the coding tool. Check its configured executable and working directory, then retry.");
        let response = application_error_response(
            crate::session_application::SessionError::Internal("secret-token"),
        );
        assert!(axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap()
            .is_empty());
    }
}

#[cfg(test)]
mod live_session_images_http_tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};

    fn tiny_png_base64() -> String {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        STANDARD.encode(bytes)
    }

    fn auth_headers(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-orkworks-open-plan-token",
            axum::http::HeaderValue::from_str(token).unwrap(),
        );
        headers
    }

    #[tokio::test]
    async fn attach_session_images_enforces_auth_workspace_live_state_and_persists_ordered_paths() {
        let _token_guard = crate::test_support::open_plan_token::set("live-image-secret").await;
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let workspace_path = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .path
            .display()
            .to_string();
        let png = tiny_png_base64();
        let make_input = |name: &str| crate::image_context::ImageInput {
            name: name.into(),
            mime_type: "image/png".into(),
            data_base64: png.clone(),
        };

        // 1. Missing main-only token -> 401 Unauthorized.
        let unauth = attach_session_images(
            State(state.clone()),
            Path("11111111-1111-4111-8111-111111111111".into()),
            HeaderMap::new(),
            Json(AttachSessionImagesRequest {
                expected_workspace_path: workspace_path.clone(),
                images: vec![make_input("a.png")],
            }),
        )
        .await;
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // 2. Invalid non-UUID session id -> 400 Bad Request.
        let bad_id = attach_session_images(
            State(state.clone()),
            Path("not-a-uuid".into()),
            auth_headers("live-image-secret"),
            Json(AttachSessionImagesRequest {
                expected_workspace_path: workspace_path.clone(),
                images: vec![make_input("a.png")],
            }),
        )
        .await;
        assert_eq!(bad_id.status(), StatusCode::BAD_REQUEST);

        // 3. Empty images -> 400 Bad Request.
        let empty = attach_session_images(
            State(state.clone()),
            Path("11111111-1111-4111-8111-111111111111".into()),
            auth_headers("live-image-secret"),
            Json(AttachSessionImagesRequest {
                expected_workspace_path: workspace_path.clone(),
                images: vec![],
            }),
        )
        .await;
        assert_eq!(empty.status(), StatusCode::BAD_REQUEST);

        // 4. Workspace mismatch -> 409 Conflict.
        let wrong_ws = attach_session_images(
            State(state.clone()),
            Path("11111111-1111-4111-8111-111111111111".into()),
            auth_headers("live-image-secret"),
            Json(AttachSessionImagesRequest {
                expected_workspace_path: "/other/workspace".into(),
                images: vec![make_input("a.png")],
            }),
        )
        .await;
        assert_eq!(wrong_ws.status(), StatusCode::CONFLICT);

        // 5. Unknown session -> 404 Not Found.
        let missing = attach_session_images(
            State(state.clone()),
            Path("11111111-1111-4111-8111-111111111111".into()),
            auth_headers("live-image-secret"),
            Json(AttachSessionImagesRequest {
                expected_workspace_path: workspace_path.clone(),
                images: vec![make_input("a.png")],
            }),
        )
        .await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        // Create a real session and wait until it is running.
        let created = crate::session_application::SessionApplication::new(state.clone())
            .create_session(crate::session_application::CreateSessionCommand {
                harness_id: Some("generic-shell".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        let id = created.id.clone();
        let mut became_running = false;
        for _ in 0..80 {
            let running =
                state.sessions.lock().unwrap().get(&id).is_some_and(|h| {
                    h.info.status == "running" && h.info.lifecycle_phase == "active"
                });
            if running {
                became_running = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert!(
            became_running,
            "generic-shell fixture did not reach running/active state"
        );

        // 6. Corrupt image payload -> 400 Bad Request.
        let corrupt = attach_session_images(
            State(state.clone()),
            Path(id.clone()),
            auth_headers("live-image-secret"),
            Json(AttachSessionImagesRequest {
                expected_workspace_path: workspace_path.clone(),
                images: vec![crate::image_context::ImageInput {
                    name: "bad.png".into(),
                    mime_type: "image/png".into(),
                    data_base64: STANDARD.encode(b"not-a-png"),
                }],
            }),
        )
        .await;
        assert_eq!(corrupt.status(), StatusCode::BAD_REQUEST);

        // 7. Live running session succeeds and persists two ordered PNGs.
        let ok = attach_session_images(
            State(state.clone()),
            Path(id.clone()),
            auth_headers("live-image-secret"),
            Json(AttachSessionImagesRequest {
                expected_workspace_path: workspace_path.clone(),
                images: vec![make_input("first.png"), make_input("second.png")],
            }),
        )
        .await;
        assert_eq!(ok.status(), StatusCode::OK);
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(ok.into_body(), 16 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        let paths = body["paths"].as_array().unwrap();
        assert_eq!(paths.len(), 2);
        let p0 = std::path::PathBuf::from(paths[0].as_str().unwrap());
        let p1 = std::path::PathBuf::from(paths[1].as_str().unwrap());
        assert_ne!(p0, p1);
        assert!(p0.exists() && p1.exists());
        let expected_bytes = STANDARD.decode(&png).unwrap();
        assert_eq!(std::fs::read(&p0).unwrap(), expected_bytes);
        assert_eq!(std::fs::read(&p1).unwrap(), expected_bytes);

        // 8. Second live attach appends into the same session bundle.
        let second = attach_session_images(
            State(state.clone()),
            Path(id.clone()),
            auth_headers("live-image-secret"),
            Json(AttachSessionImagesRequest {
                expected_workspace_path: workspace_path.clone(),
                images: vec![make_input("third.png")],
            }),
        )
        .await;
        assert_eq!(second.status(), StatusCode::OK);
        let body2: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(second.into_body(), 16 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        let p2 = std::path::PathBuf::from(body2["paths"][0].as_str().unwrap());
        assert!(p2.exists());
        assert!(p0.exists() && p1.exists());

        // 8b. Active session organization reservation (e.g. concurrent forget/archive) -> 409 Conflict.
        let held_reservation = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .organization
            .reserve(&id)
            .unwrap();
        let contended = attach_session_images(
            State(state.clone()),
            Path(id.clone()),
            auth_headers("live-image-secret"),
            Json(AttachSessionImagesRequest {
                expected_workspace_path: workspace_path.clone(),
                images: vec![make_input("contended.png")],
            }),
        )
        .await;
        assert_eq!(contended.status(), StatusCode::CONFLICT);
        drop(held_reservation);

        // 9. Mark ended -> 409 Conflict.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&id).unwrap();
            handle.info.status = "ended".into();
            handle.info.lifecycle_phase = "ended".into();
            handle.info.lifecycle = "dead".into();
        }
        let ended = attach_session_images(
            State(state.clone()),
            Path(id.clone()),
            auth_headers("live-image-secret"),
            Json(AttachSessionImagesRequest {
                expected_workspace_path: workspace_path.clone(),
                images: vec![make_input("after-end.png")],
            }),
        )
        .await;
        assert_eq!(ended.status(), StatusCode::CONFLICT);

        // 10. Disk-only historical session (not in live map, present in metadata) -> 409 Conflict.
        let historical_id = "22222222-2222-4222-8222-222222222222";
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            let record = crate::test_support::test_session_metadata(
                historical_id,
                "Historical session",
                &workspace_path,
                "ended",
                "2026-12-06T00:00:00Z",
                "2026-12-06T00:00:00Z",
            );
            ws.metadata.try_write_session(&record).unwrap();
        }
        let historical = attach_session_images(
            State(state.clone()),
            Path(historical_id.into()),
            auth_headers("live-image-secret"),
            Json(AttachSessionImagesRequest {
                expected_workspace_path: workspace_path.clone(),
                images: vec![make_input("historical.png")],
            }),
        )
        .await;
        assert_eq!(historical.status(), StatusCode::CONFLICT);

        // Clean up spawned shell session.
        let _ = crate::session_application::SessionApplication::new(state.clone())
            .delete_session(&id)
            .await;
    }
}
