use super::advice_protocol::View;
use crate::http::ErrorResponse;
use crate::runtime::terminal_runtime::{record_report_attempt, workflow_report_session_for_token};
use crate::session_application::{
    RecommendationAcceptError, RecommendationCompleteError, RecommendationDismissError,
    RecommendationPacketError, RecommendationQueryError, SessionApplication,
};
use crate::taskmaster::completion::CompletionMutationRequest;
use crate::taskmaster::provider_catalog;
use crate::taskmaster::store::StoreError;
use crate::taskmaster::Recommendation;
use crate::taskmaster::{RecommendationStatus, RecommendationType};
use crate::AppState;
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{header::AUTHORIZATION, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecommendationListResponse {
    recommendations: Vec<Recommendation>,
    diagnostics: Vec<crate::workflow_observations::ObservationDiagnostic>,
}

#[derive(Deserialize, Default)]
pub(crate) struct DismissRequest {
    reason: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct AcceptRequest {
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(flatten)]
    packet_mutation: Option<CompletionMutationRequest>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompleteRequest {
    #[serde(default)]
    summary: Option<String>,
    #[serde(flatten)]
    packet_mutation: Option<CompletionMutationRequest>,
}

const MAX_COMPLETION_SUMMARY_CHARS: usize = 2_000;
pub(crate) const MAX_COMPLETE_BODY_BYTES: usize = 16 * 1024;
pub(crate) const MAX_COMPLETION_PACKET_BODY_BYTES: usize = 1024 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ManualAnalysisResponse {
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    recommendation: Option<Recommendation>,
    recovery_allowed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<&'static str>,
}

fn manual_analysis_response(
    view: View,
    status: &'static str,
    recommendation: Option<Recommendation>,
    message: Option<&'static str>,
) -> Response {
    view.json(ManualAnalysisResponse {
        status,
        recommendation,
        recovery_allowed: false,
        message,
    })
}

fn manual_analysis_recovery_allowed(
    recommendation: &Recommendation,
    live_session_ids: &std::collections::HashSet<String>,
) -> bool {
    recommendation.status == crate::taskmaster::RecommendationStatus::Executing
        && !recommendation
            .target_session_id
            .as_ref()
            .is_some_and(|id| live_session_ids.contains(id))
        && !crate::session_application::recommendation_delivery_in_flight_id(&recommendation.id)
}

fn active_recommendation_response(
    view: View,
    recommendation: Recommendation,
    live_session_ids: &std::collections::HashSet<String>,
) -> Response {
    let recovery_allowed = manual_analysis_recovery_allowed(&recommendation, live_session_ids);
    view.json(ManualAnalysisResponse {
        status: "active_recommendation",
        recommendation: Some(recommendation),
        recovery_allowed,
        message: Some("Finish the active Brain recommendation before requesting another analysis."),
    })
}

fn active_rollup_member_ids(recommendations: &[Recommendation]) -> BTreeSet<String> {
    recommendations
        .iter()
        .filter(|recommendation| {
            !recommendation.rollup_member_ids.is_empty()
                && matches!(
                    recommendation.status,
                    crate::taskmaster::RecommendationStatus::Proposed
                        | crate::taskmaster::RecommendationStatus::Executing
                )
        })
        .flat_map(|recommendation| recommendation.rollup_member_ids.iter().cloned())
        .collect()
}

fn actionable_recommendations(recommendations: Vec<Recommendation>) -> Vec<Recommendation> {
    let active_member_ids = active_rollup_member_ids(&recommendations);
    recommendations
        .into_iter()
        .filter(|recommendation| {
            if !recommendation.rollup_member_ids.is_empty() {
                return matches!(
                    recommendation.status,
                    crate::taskmaster::RecommendationStatus::Proposed
                        | crate::taskmaster::RecommendationStatus::Executing
                );
            }
            recommendation.status == crate::taskmaster::RecommendationStatus::Proposed
                && !active_member_ids.contains(&recommendation.id)
        })
        .collect()
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|token| !token.is_empty())
}

fn store_error(error: StoreError) -> Response {
    if matches!(&error, StoreError::GraphInvariant(reason) if reason == "protocol_upgrade_required")
    {
        return super::advice_protocol::upgrade_required();
    }
    if matches!(
        error,
        StoreError::InvalidTransition | StoreError::StalePacket { .. }
    ) {
        return StatusCode::CONFLICT.into_response();
    }
    if matches!(error, StoreError::GraphInvariant(_)) {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorResponse {
            error: error.to_string(),
        }),
    )
        .into_response()
}

fn verify_record_view(view: View, state: &Arc<AppState>, id: &str) -> Result<(), Response> {
    let workspace = state
        .workspace
        .lock()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())?;
    let workspace = workspace
        .as_ref()
        .ok_or_else(|| StatusCode::CONFLICT.into_response())?;
    if let Some(item) = workspace
        .recommendation_store
        .get(id)
        .map_err(store_error)?
    {
        view.require_record(&item)?;
    }
    Ok(())
}

pub(crate) async fn report_completion_packet(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(token) = bearer_token(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(session_id) = workflow_report_session_for_token(token) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    let check_state = state.clone();
    let check_id = id.clone();
    match tokio::task::spawn_blocking(move || verify_record_view(view, &check_state, &check_id))
        .await
    {
        Ok(Ok(())) => {}
        Ok(Err(response)) => return response,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
    if !record_report_attempt(&session_id) {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    let packet = match super::parse_bounded_json::<crate::taskmaster::completion::CompletionPacket>(
        &body,
        MAX_COMPLETION_PACKET_BODY_BYTES,
    ) {
        Ok(packet) => packet,
        Err(super::BoundedJsonError::TooLarge) => {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        }
        Err(super::BoundedJsonError::InvalidJson) => {
            return StatusCode::BAD_REQUEST.into_response();
        }
    };
    let result = match tokio::task::spawn_blocking(move || {
        view.application(state)
            .report_completion_packet(&id, &session_id, packet)
    })
    .await
    {
        Ok(result) => result,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    match result {
        Ok(Some(recommendation)) => view.mutation(&recommendation),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(RecommendationPacketError::Conflict) => StatusCode::CONFLICT.into_response(),
        Err(RecommendationPacketError::Store(error)) => store_error(error),
    }
}

pub(crate) async fn analyze_taskmaster(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = super::taskmaster_settings_handlers::authorize_taskmaster_request(&headers)
    {
        return status.into_response();
    }
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    let live_session_ids = state
        .sessions
        .lock()
        .expect("session map lock poisoned")
        .iter()
        .filter(|(_, handle)| handle.info.has_live_runtime())
        .map(|(id, _)| id.clone())
        .collect::<std::collections::HashSet<_>>();
    let workspace_path = {
        let workspace = state.workspace.lock().expect("workspace lock poisoned");
        let Some(workspace) = workspace.as_ref() else {
            return manual_analysis_response(
                view,
                "unavailable",
                None,
                Some("Open a workspace before requesting Brain analysis."),
            );
        };
        workspace.path.clone()
    };
    {
        let workspace = state.workspace.lock().expect("workspace lock poisoned");
        let Some(workspace) = workspace
            .as_ref()
            .filter(|workspace| workspace.path == workspace_path)
        else {
            return manual_analysis_response(
                view,
                "unavailable",
                None,
                Some("The selected workspace changed before Brain analysis could start."),
            );
        };
        let protected_deliveries =
            crate::session_application::recommendation_deliveries_in_flight_for_workspace(
                &workspace.path,
            );
        if let Err(error) = workspace.recommendation_store.recover_orphaned_executions(
            &live_session_ids,
            &protected_deliveries,
            chrono::Utc::now().to_rfc3339(),
        ) {
            return store_error(error);
        }
    }
    let (recommendations, _) =
        match SessionApplication::new(state.clone()).list_recommendations_for_action() {
            Ok(result) => result,
            Err(RecommendationQueryError::Conflict) => return StatusCode::CONFLICT.into_response(),
            Err(RecommendationQueryError::Store(error)) => return store_error(error),
        };
    if !state
        .workspace
        .lock()
        .expect("workspace lock poisoned")
        .as_ref()
        .is_some_and(|workspace| workspace.path == workspace_path)
    {
        return manual_analysis_response(
            view,
            "unavailable",
            None,
            Some("The selected workspace changed before Brain analysis could start."),
        );
    }

    if let Some(recommendation) =
        crate::taskmaster::active_workflow_recommendation(&recommendations)
    {
        return active_recommendation_response(view, recommendation.clone(), &live_session_ids);
    }

    let runtime = super::taskmaster_settings_handlers::runtime_for(&state);
    let status = runtime.status(Some(&workspace_path));
    if status.analysis_status == "ledger_unavailable" {
        return manual_analysis_response(
            view,
            "unavailable",
            None,
            Some("Taskmaster's usage ledger is unavailable; analysis was not started."),
        );
    }
    let Some(selection) = status.effective_settings.selection.as_ref() else {
        return manual_analysis_response(
            view,
            "unavailable",
            None,
            Some("Configure an available Taskmaster model before requesting Brain analysis."),
        );
    };
    if let Err(reason) = runtime.brain_knowledge_availability() {
        // Manual admission must retry deferred stale-status recovery too. The
        // shared analysis lease prevents interrupting another live instance.
        // Contention (another live instance holds the lease) skips recovery
        // by contract; an acquisition or recovery error must not silently
        // strand the deferred attempt, which would block every future run
        // behind "already has an active attempt".
        match runtime.try_analysis_lease() {
            Ok(Some(lease)) => {
                if let Err(error) = runtime.recover_workspace_run(&workspace_path, &lease) {
                    tracing::warn!(
                        path = %workspace_path.display(),
                        %error,
                        "failed to recover the deferred Taskmaster analysis status"
                    );
                }
            }
            Ok(None) => {}
            Err(error) => tracing::warn!(
                path = %workspace_path.display(),
                %error,
                "could not acquire the Taskmaster analysis lease for deferred run recovery"
            ),
        }
        return manual_analysis_response(view, "unavailable", None, Some(reason));
    }
    let trust = super::inference_trust_handlers::trust_store(&state).ok();
    let available = provider_catalog::inspect(&state.harness_store, trust.as_ref())
        .ok()
        .is_some_and(|providers| {
            provider_catalog::evaluation_availability(&providers, selection)
                == provider_catalog::Availability::Ready
        });
    if !available {
        return manual_analysis_response(
            view,
            "unavailable",
            None,
            Some("Configure an available Taskmaster model before requesting Brain analysis."),
        );
    }
    match crate::taskmaster::evaluator::schedule_manual_evaluation(state, workspace_path) {
        crate::taskmaster::evaluator::ScheduleResult::Scheduled => manual_analysis_response(view,
            "scheduled",
            None,
            Some("Brain analysis requested. Recommendations will refresh automatically."),
        ),
        crate::taskmaster::evaluator::ScheduleResult::AlreadyRunning => manual_analysis_response(view,
            "already_running",
            None,
            Some("A Taskmaster analysis is already running."),
        ),
        crate::taskmaster::evaluator::ScheduleResult::Unavailable => manual_analysis_response(view,
            "unavailable",
            None,
            Some(
                "Taskmaster analysis could not be scheduled. Check Taskmaster settings and try again.",
            ),
        ),
    }
}

pub(crate) async fn assess_workflow(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(status) = super::taskmaster_settings_handlers::authorize_taskmaster_request(&headers)
    {
        return status.into_response();
    }
    if !body.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    match tokio::task::spawn_blocking(move || {
        let runtime = super::taskmaster_settings_handlers::runtime_for(&state);
        crate::taskmaster::assessment::schedule(state, runtime.root_path().to_path_buf())
    })
    .await
    {
        Ok(response) => view.json(response),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuditResponse {
    recommendation: Option<Recommendation>,
}

pub(crate) async fn run_recommendation_audit(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    let result = match tokio::task::spawn_blocking(move || {
        SessionApplication::new(state).run_recommendation_audit()
    })
    .await
    {
        Ok(result) => result,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    match result {
        Ok(recommendation) => view.json(AuditResponse { recommendation }),
        Err(error) => store_error(error),
    }
}

pub(crate) async fn list_recommendations(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    let result = match tokio::task::spawn_blocking(move || {
        SessionApplication::new(state).list_recommendations()
    })
    .await
    {
        Ok(result) => result,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let (recommendations, diagnostics) = match result {
        Ok(result) => result,
        Err(RecommendationQueryError::Conflict) => return StatusCode::CONFLICT.into_response(),
        Err(RecommendationQueryError::Store(error)) => return store_error(error),
    };
    view.json(RecommendationListResponse {
        recommendations: actionable_recommendations(recommendations),
        diagnostics,
    })
}

const HISTORY_WINDOW_LIMIT: usize = 50;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum InboxView {
    ToReview,
    InProgress,
    NeedsAttention,
    History,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct InboxTotals {
    to_review: usize,
    in_progress: usize,
    needs_attention: usize,
    history: usize,
}
impl InboxTotals {
    fn increment(&mut self, view: InboxView) {
        match view {
            InboxView::ToReview => self.to_review += 1,
            InboxView::InProgress => self.in_progress += 1,
            InboxView::NeedsAttention => self.needs_attention += 1,
            InboxView::History => self.history += 1,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HistoryWindow {
    limit: usize,
    has_older: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecommendationInboxResponse {
    workspace_id: String,
    view: InboxView,
    totals: InboxTotals,
    recommendations: Vec<Recommendation>,
    diagnostics: Vec<crate::workflow_observations::ObservationDiagnostic>,
    history_window: Option<HistoryWindow>,
}

fn project_inbox(
    workspace_id: String,
    view: InboxView,
    recommendations: Vec<Recommendation>,
    diagnostics: Vec<crate::workflow_observations::ObservationDiagnostic>,
) -> RecommendationInboxResponse {
    let active_member_ids = active_rollup_member_ids(&recommendations);
    let mut totals = InboxTotals::default();
    let mut selected = Vec::new();
    for recommendation in recommendations {
        let classified = match recommendation.status {
            RecommendationStatus::Proposed if !active_member_ids.contains(&recommendation.id) => {
                InboxView::ToReview
            }
            RecommendationStatus::Accepted | RecommendationStatus::Executing => {
                InboxView::InProgress
            }
            RecommendationStatus::Failed => InboxView::NeedsAttention,
            RecommendationStatus::Completed
            | RecommendationStatus::Dismissed
            | RecommendationStatus::Superseded
            | RecommendationStatus::Expired => InboxView::History,
            RecommendationStatus::Proposed | RecommendationStatus::RolledUp => continue,
        };
        totals.increment(classified);
        if classified == view {
            selected.push(recommendation);
        }
    }
    let history_window = (view == InboxView::History).then(|| {
        selected.sort_by_cached_key(|item| {
            (
                std::cmp::Reverse(chrono::DateTime::parse_from_rfc3339(&item.updated_at).ok()),
                item.id.clone(),
            )
        });
        let has_older = selected.len() > HISTORY_WINDOW_LIMIT;
        selected.truncate(HISTORY_WINDOW_LIMIT);
        HistoryWindow {
            limit: HISTORY_WINDOW_LIMIT,
            has_older,
        }
    });
    // Normalize only the new read projection: invalid reported timestamps
    // sort last and never become apparently valid dates in the renderer.
    for item in &mut selected {
        if chrono::DateTime::parse_from_rfc3339(&item.updated_at).is_err() {
            item.updated_at.clear();
        }
    }
    RecommendationInboxResponse {
        workspace_id,
        view,
        totals,
        recommendations: selected,
        diagnostics,
        history_window,
    }
}

pub(crate) async fn recommendation_inbox(
    State(state): State<Arc<AppState>>,
    Path(view_selector): Path<InboxView>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = super::taskmaster_settings_handlers::authorize_taskmaster_request(&headers)
    {
        return status.into_response();
    }
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    if let Err(response) = view.require_v3() {
        return response;
    }
    let result = tokio::task::spawn_blocking(move || {
        SessionApplication::new(state).list_recommendations_with_workspace()
    })
    .await;
    match result {
        Ok(Ok((workspace_id, recommendations, diagnostics))) => {
            if recommendations
                .iter()
                .any(|item| item.workspace_id != workspace_id)
            {
                return StatusCode::CONFLICT.into_response();
            }
            view.json(project_inbox(
                workspace_id,
                view_selector,
                recommendations,
                diagnostics,
            ))
        }
        Ok(Err(RecommendationQueryError::Conflict)) => StatusCode::CONFLICT.into_response(),
        Ok(Err(RecommendationQueryError::Store(error))) => store_error(error),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

pub(crate) async fn get_recommendation(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    let result = match tokio::task::spawn_blocking(move || {
        if let Err(response) = verify_record_view(view, &state, &id) {
            return Err(response);
        }
        Ok(view.application(state).get_recommendation(&id))
    })
    .await
    {
        Ok(Ok(result)) => result,
        Ok(Err(response)) => return response,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    match result {
        Ok(Some(recommendation)) => view.json(recommendation),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(RecommendationQueryError::Conflict) => StatusCode::CONFLICT.into_response(),
        Err(RecommendationQueryError::Store(error)) => store_error(error),
    }
}

pub(crate) async fn dismiss_recommendation(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Option<Json<DismissRequest>>,
) -> Response {
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    if body
        .and_then(|Json(request)| request.reason)
        .is_some_and(|reason| reason.chars().count() > 500)
    {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    let result = match tokio::task::spawn_blocking(move || {
        if let Err(response) = verify_record_view(view, &state, &id) {
            return Err(response);
        }
        Ok(view.application(state).dismiss_recommendation(&id))
    })
    .await
    {
        Ok(Ok(result)) => result,
        Ok(Err(response)) => return response,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    match result {
        Ok(Some(recommendation)) => view.mutation(&recommendation),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(RecommendationDismissError::Conflict) => StatusCode::CONFLICT.into_response(),
        Err(RecommendationDismissError::Store(error)) => store_error(error),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CleanupAcceptResponse {
    recommendation: Recommendation,
    skipped: Vec<crate::session_application::SkippedEntry>,
}

pub(crate) async fn accept_recommendation(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(request): Json<AcceptRequest>,
) -> Response {
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    if request
        .packet_mutation
        .as_ref()
        .is_some_and(|mutation| mutation.validate().is_err())
    {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    let query_state = state.clone();
    let query_id = id.clone();
    let recommendation = match tokio::task::spawn_blocking(move || {
        if let Err(response) = verify_record_view(view, &query_state, &query_id) {
            return Err(response);
        }
        Ok(view.application(query_state).get_recommendation(&query_id))
    })
    .await
    {
        Ok(Ok(Ok(Some(recommendation)))) => recommendation,
        Ok(Ok(Ok(None))) => return StatusCode::NOT_FOUND.into_response(),
        Ok(Ok(Err(RecommendationQueryError::Conflict))) => {
            return StatusCode::CONFLICT.into_response();
        }
        Ok(Ok(Err(RecommendationQueryError::Store(error)))) => return store_error(error),
        Ok(Err(response)) => return response,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let application = view.application(state);
    match recommendation.recommendation_type {
        RecommendationType::Cleanup if request.session_id.is_none() => {
            let result = match tokio::task::spawn_blocking(move || {
                application.accept_cleanup_recommendation(&id)
            })
            .await
            {
                Ok(result) => result,
                Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            };
            match result {
                Ok(Some((card, skipped))) => view.json(CleanupAcceptResponse {
                    recommendation: card,
                    skipped,
                }),
                Ok(None) => StatusCode::NOT_FOUND.into_response(),
                Err(error) => store_error(error),
            }
        }
        RecommendationType::Cleanup => StatusCode::BAD_REQUEST.into_response(),
        _ if request.session_id.is_none() => StatusCode::BAD_REQUEST.into_response(),
        _ => {
            match application
                .accept_recommendation_with_packet(
                    &id,
                    &request.session_id.as_ref().unwrap().as_str(),
                    request.prompt,
                    request.packet_mutation,
                )
                .await
            {
                Ok(Some(recommendation)) => view.mutation(&recommendation),
                Ok(None) => StatusCode::NOT_FOUND.into_response(),
                Err(RecommendationAcceptError::Conflict) => StatusCode::CONFLICT.into_response(),
                Err(RecommendationAcceptError::SessionNotFound) => {
                    StatusCode::NOT_FOUND.into_response()
                }
                Err(RecommendationAcceptError::Store(error)) => store_error(error),
            }
        }
    }
}

pub(crate) async fn complete_recommendation(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(token) = bearer_token(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(session_id) = workflow_report_session_for_token(token) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    let check_state = state.clone();
    let check_id = id.clone();
    match tokio::task::spawn_blocking(move || verify_record_view(view, &check_state, &check_id))
        .await
    {
        Ok(Ok(())) => {}
        Ok(Err(response)) => return response,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
    if !record_report_attempt(&session_id) {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    let (summary, packet_mutation) = if body.is_empty() {
        (None, None)
    } else {
        let request =
            match super::parse_bounded_json::<CompleteRequest>(&body, MAX_COMPLETE_BODY_BYTES) {
                Ok(request) => request,
                Err(super::BoundedJsonError::TooLarge) => {
                    return StatusCode::PAYLOAD_TOO_LARGE.into_response();
                }
                Err(super::BoundedJsonError::InvalidJson) => {
                    return StatusCode::BAD_REQUEST.into_response();
                }
            };
        (request.summary, request.packet_mutation)
    };
    if packet_mutation
        .as_ref()
        .is_some_and(|mutation| mutation.validate().is_err())
    {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    if summary
        .as_deref()
        .is_some_and(|value| value.chars().count() > MAX_COMPLETION_SUMMARY_CHARS)
    {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }

    let result = match tokio::task::spawn_blocking(move || {
        view.application(state).complete_recommendation_with_packet(
            &id,
            &session_id,
            summary,
            packet_mutation,
        )
    })
    .await
    {
        Ok(result) => result,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    match result {
        Ok(Some(recommendation)) => view.mutation(&recommendation),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(RecommendationCompleteError::Conflict) => StatusCode::CONFLICT.into_response(),
        Err(RecommendationCompleteError::Store(error)) => store_error(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn dismiss_recommendation(
        state: State<Arc<AppState>>,
        id: Path<String>,
        body: Option<Json<DismissRequest>>,
    ) -> Response {
        super::dismiss_recommendation(state, id, HeaderMap::new(), body).await
    }
    async fn accept_recommendation(
        state: State<Arc<AppState>>,
        id: Path<String>,
        request: Json<AcceptRequest>,
    ) -> Response {
        super::accept_recommendation(state, id, HeaderMap::new(), request).await
    }

    async fn list_recommendations(state: State<Arc<AppState>>) -> Response {
        super::list_recommendations(state, HeaderMap::new()).await
    }
    async fn get_recommendation(state: State<Arc<AppState>>, id: Path<String>) -> Response {
        super::get_recommendation(state, id, HeaderMap::new()).await
    }
    async fn run_recommendation_audit(state: State<Arc<AppState>>) -> Response {
        super::run_recommendation_audit(state, HeaderMap::new()).await
    }

    use crate::runtime::terminal_runtime::{
        clear_workflow_report_token, set_workflow_report_token, WORKFLOW_REPORT_RATE_LIMIT,
    };
    use crate::taskmaster::{
        RecommendationConfidence, RecommendationStatus, RecommendationType, TargetSurface,
        WorkflowImprovement, WorkflowObservationEvidence,
    };
    use crate::test_support::test_app_state_with_workspace;
    use crate::workflow_observations::{Impact, ObservationKind, ObservationSource};
    use axum::body::Bytes;
    use axum::http::header::AUTHORIZATION;

    #[tokio::test]
    async fn assess_workflow_requires_auth_empty_body_and_selected_workspace() {
        let _token = crate::test_support::open_plan_token::set("taskmaster-test-token").await;
        let directory = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(directory.path());
        let mut unauthorized = HeaderMap::new();
        unauthorized.insert("x-orkworks-open-plan-token", "wrong".parse().unwrap());
        assert_eq!(
            assess_workflow(State(state.clone()), unauthorized, Bytes::new())
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            assess_workflow(
                State(state.clone()),
                assessment_authorized_headers(),
                Bytes::from_static(b"{}"),
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );

        state.workspace.lock().unwrap().take();
        let response =
            assess_workflow(State(state), assessment_authorized_headers(), Bytes::new()).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["status"], "unavailable");
        assert_eq!(value["message"], "No workspace is selected");
        assert!(value.get("recommendation").is_none());
    }

    fn assessment_authorized_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-orkworks-open-plan-token",
            "taskmaster-test-token".parse().unwrap(),
        );
        headers
    }

    #[derive(Clone, Default)]
    struct LogCapture {
        output: Arc<std::sync::Mutex<Vec<u8>>>,
    }

    impl std::io::Write for LogCapture {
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

    fn captured(capture: &LogCapture) -> String {
        String::from_utf8_lossy(&capture.output.lock().unwrap().clone()).into_owned()
    }

    /// Configures the runtime with a model selection so `analyze_taskmaster`
    /// reaches the knowledge-availability recovery branch, and queues a
    /// deferred run whose attempt the analyzed workspace then carries.
    fn queue_deferred_run(state: &Arc<AppState>, workspace: &std::path::Path) {
        let runtime = crate::http::taskmaster_settings_handlers::runtime_for(state);
        let mut settings = crate::taskmaster::runtime::TaskmasterSettings::default();
        settings.enabled = false;
        settings.selection = Some(
            serde_json::from_value(serde_json::json!({
                "provider":"ollama", "model":"test-model"
            }))
            .unwrap(),
        );
        runtime.replace_settings(settings).unwrap();
        runtime
            .queue_run(
                workspace,
                crate::taskmaster::runtime::TaskmasterRunTrigger::Background,
                "ollama",
                "test-model",
            )
            .unwrap();
    }

    #[tokio::test]
    async fn analyze_logs_a_failed_deferred_recovery_lease_acquisition() {
        let _token = crate::test_support::open_plan_token::set("taskmaster-test-token").await;
        let directory = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(directory.path());
        queue_deferred_run(&state, directory.path());

        // Occupy the lease path with a directory, so acquiring it fails with
        // an error rather than reporting ordinary contention.
        let taskmaster_root = directory.path().join(".orkworks-test").join("taskmaster");
        std::fs::create_dir_all(&taskmaster_root).unwrap();
        std::fs::create_dir(taskmaster_root.join(".analysis.lock")).unwrap();

        let capture = LogCapture::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(capture.clone())
            .finish();
        let _default = tracing::subscriber::set_default(subscriber);

        let response = analyze_taskmaster(State(state), assessment_authorized_headers()).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["status"], "unavailable");
        assert!(body["message"]
            .as_str()
            .unwrap()
            .contains("verified reference knowledge"));

        // The failed acquisition is diagnosable, not silently swallowed: a
        // stranded deferred attempt would block every future run behind
        // "already has an active attempt".
        let logs = captured(&capture);
        assert!(
            logs.contains(
                "could not acquire the Taskmaster analysis lease for deferred run recovery"
            ),
            "expected the lease-acquisition failure to be logged, got: {logs}"
        );
    }

    fn recommendation_fixture(
        id: &str,
        status: RecommendationStatus,
        session_id: &str,
    ) -> Recommendation {
        Recommendation {
            assessment: None,
            id: id.into(),
            workspace_id: "workspace-1".into(),
            chain_id: id.into(),
            chain_depth: 0,
            recommendation_type: RecommendationType::ImproveWorkflow,
            status,
            priority: Impact::Medium,
            title: format!("Recommendation {id}"),
            summary: "A bounded workflow improvement".into(),
            reason: vec!["The evidence supports this change.".into()],
            evidence: vec![WorkflowObservationEvidence {
                observation_id: format!("observation-{id}"),
                sequence: 1,
                session_id: session_id.into(),
                kind: ObservationKind::Obstacle,
                description: format!("Evidence for {id}"),
                evidence: "The workflow failed at this point.".into(),
                problem_area: Some("model detection".into()),
                reported_impact: Impact::Medium,
                source: ObservationSource::Agent,
                confidence: 0.8,
                observed_at: "2026-09-13T10:00:00Z".into(),
            }],
            repository_evidence: Vec::new(),
            knowledge_evidence: Vec::new(),
            source_session_ids: vec![session_id.into()],
            target_session_id: None,
            suggested_harness_id: None,
            suggested_model: None,
            suggested_working_directory: None,
            suggested_prompt: None,
            confidence: RecommendationConfidence::Medium,
            requires_approval: false,
            dedupe_key: format!("improve_workflow:v1:test:{id}"),
            created_at: "2026-09-13T10:00:00Z".into(),
            updated_at: "2026-09-13T10:00:00Z".into(),
            expires_at: None,
            workflow_improvement: WorkflowImprovement {
                proposed_improvement: "Improve the workflow".into(),
                target_surface: TargetSurface::Tooling,
                observation_ids: vec![format!("observation-{id}")],
                recurrence_count: 1,
                affected_session_ids: vec![session_id.into()],
                impact: Impact::Medium,
                expected_benefit: "Fewer repeated failures".into(),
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

    fn persist_rollup_fixture(state: &std::sync::Arc<crate::AppState>) -> (String, String) {
        let member_id = "rollup-member".to_string();
        let parent_id = crate::taskmaster::rollup::stable_rollup_id(&[member_id.clone()]);
        let mut parent =
            recommendation_fixture(&parent_id, RecommendationStatus::Proposed, "session-parent");
        parent.rollup_member_ids = vec![member_id.clone()];
        parent.rollup_member_dedupe_keys = vec![format!("improve_workflow:v1:test:{member_id}")];
        parent.rollup_generation = Some(7);
        let mut member =
            recommendation_fixture(&member_id, RecommendationStatus::RolledUp, "session-member");
        member.rolled_up_by = Some(parent_id.clone());

        let workspace = state.workspace.lock().unwrap();
        let store = &workspace.as_ref().unwrap().recommendation_store;
        store.put(&parent).unwrap();
        store.put(&member).unwrap();
        store
            .put(&recommendation_fixture(
                "standalone",
                RecommendationStatus::Proposed,
                "session-standalone",
            ))
            .unwrap();
        store
            .put(&recommendation_fixture(
                "dismissed",
                RecommendationStatus::Dismissed,
                "session-dismissed",
            ))
            .unwrap();
        (parent_id, member_id)
    }

    fn accepted_recommendation(
        state: &std::sync::Arc<crate::AppState>,
        target_session_id: &str,
        token_session_id: &str,
        token: &str,
    ) -> String {
        {
            let workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().unwrap();
            for key in ["complete-one", "complete-two"] {
                workspace
                    .workflow_observations
                    .record_observation(
                        target_session_id,
                        crate::workflow_observations::ObservationOrigin::Peon,
                        key,
                        crate::workflow_observations::ObservationCandidate {
                            kind: crate::workflow_observations::ObservationKind::Obstacle,
                            description: "The setup blocks progress".into(),
                            evidence: "The same command failed twice".into(),
                            problem_area: None,
                            reported_impact: crate::workflow_observations::Impact::Medium,
                            confidence: Some(0.8),
                        },
                    )
                    .unwrap();
            }
        }
        crate::session_application::SessionApplication::new(state.clone())
            .refresh_workflow_recommendations();
        let recommendation_id = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .list()
            .unwrap()
            .pop()
            .unwrap()
            .id;
        let workspace = state.workspace.lock().unwrap();
        let store = &workspace.as_ref().unwrap().recommendation_store;
        store
            .begin_execution(
                &recommendation_id,
                target_session_id.into(),
                "2026-09-07T10:00:00Z".into(),
            )
            .unwrap();
        store
            .complete_execution(&recommendation_id, "2026-09-07T10:00:01Z".into())
            .unwrap();
        set_workflow_report_token(token_session_id, token.into());
        recommendation_id
    }

    fn authorization(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, format!("Bearer {token}").parse().unwrap());
        headers
    }

    fn accepted_unverified(state: &Arc<AppState>, session: &str, token: &str) -> String {
        let id = accepted_recommendation(state, session, session, token);
        let workspace = state.workspace.lock().unwrap();
        let store = &workspace.as_ref().unwrap().recommendation_store;
        let mut item = store.get(&id).unwrap().unwrap();
        item.title = "MODEL_TEXT".into();
        item.summary = "MODEL_TEXT".into();
        item.assessment = Some(crate::taskmaster::AssessmentProvenance {
            improvement_reference: Some(crate::taskmaster::ImprovementReference {
                version: 3,
                intent: crate::taskmaster::ImprovementIntent::Implementation,
            }),
            sql_sources: None,
            readiness_reference: None,
            access_redacted: false,
            id: "improvement-11111111-1111-4111-8111-111111111111".into(),
            input_fingerprint: "a".repeat(64),
            context_level: crate::taskmaster::runtime::ContextLevel::SourceCode,
            excluded_paths: vec![],
        });
        store.put(&item).unwrap();
        id
    }

    #[tokio::test]
    async fn unverified_completion_returns_only_a_receipt_even_after_origin_is_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session = "unverified-receipt-session";
        let token = "unverified-receipt-token";
        let id = accepted_unverified(&state, session, token);
        let response = complete_recommendation(
            State(state.clone()),
            Path(id.clone()),
            authorization(token),
            Bytes::new(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::UPGRADE_REQUIRED);
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .recommendation_store
                .get(&id)
                .unwrap()
                .unwrap()
                .status,
            RecommendationStatus::Accepted
        );
        let mut headers = authorization(token);
        headers.insert("x-orkworks-advice-protocol", "3".parse().unwrap());
        let response =
            complete_recommendation(State(state), Path(id.clone()), headers, Bytes::new()).await;
        clear_workflow_report_token(session);
        assert_eq!(response.status(), StatusCode::OK);
        let body: serde_json::Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            body,
            serde_json::json!({"protocolVersion":3,"id":id,"status":"completed","targetSessionId":session})
        );
        assert!(!body.to_string().contains("MODEL_TEXT"));
    }

    #[tokio::test]
    async fn unverified_completion_refuses_packet_fields_before_a_transition() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session = "unverified-packet-session";
        let token = "unverified-packet-token";
        let id = accepted_unverified(&state, session, token);
        let mut headers = authorization(token);
        headers.insert("x-orkworks-advice-protocol", "3".parse().unwrap());
        let body = serde_json::json!({"packetRevision":1,"evidenceFingerprint":"a".repeat(64),"idempotencyKey":"unverified-packet-completion"});
        let response = complete_recommendation(
            State(state.clone()),
            Path(id.clone()),
            headers,
            Bytes::from(body.to_string()),
        )
        .await;
        clear_workflow_report_token(session);
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .recommendation_store
                .get(&id)
                .unwrap()
                .unwrap()
                .status,
            RecommendationStatus::Accepted
        );
    }

    #[tokio::test]
    async fn complete_requires_a_valid_reporting_token() {
        let dir = tempfile::tempdir().unwrap();
        let state = State(test_app_state_with_workspace(dir.path()));

        assert_eq!(
            complete_recommendation(
                state.clone(),
                Path("missing".into()),
                HeaderMap::new(),
                Bytes::new(),
            )
            .await
            .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            complete_recommendation(
                state,
                Path("missing".into()),
                authorization("wrong-token"),
                Bytes::new(),
            )
            .await
            .status(),
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn completion_packet_report_requires_a_valid_token_and_payload() {
        // Report capabilities are process-global; each test owns distinct IDs and tokens.
        const SESSION_ID: &str = "packet-validation-source";
        const TOKEN: &str = "packet-validation-token";

        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        assert_eq!(
            report_completion_packet(
                State(state.clone()),
                Path("missing".into()),
                HeaderMap::new(),
                Bytes::new(),
            )
            .await
            .status(),
            StatusCode::UNAUTHORIZED
        );

        set_workflow_report_token(SESSION_ID, TOKEN.into());
        let response = report_completion_packet(
            State(state),
            Path("missing".into()),
            authorization(TOKEN),
            Bytes::from_static(br#"{"notACompletionPacket":true}"#),
        )
        .await;
        clear_workflow_report_token(SESSION_ID);
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn completion_packet_report_binds_packet_to_the_source_session() {
        const SESSION_ID: &str = "packet-binding-source";
        const TOKEN: &str = "packet-binding-token";
        const FOREIGN_SESSION_ID: &str = "packet-binding-foreign-source";
        const FOREIGN_TOKEN: &str = "packet-binding-foreign-token";

        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let recommendation =
            recommendation_fixture("packet-report", RecommendationStatus::Proposed, SESSION_ID);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .put(&recommendation)
            .unwrap();

        set_workflow_report_token(FOREIGN_SESSION_ID, FOREIGN_TOKEN.into());
        let mut packet = crate::taskmaster::completion_tests::test_packet();
        packet.source_session_id = SESSION_ID.into();
        packet.provenance.source_session_id = SESSION_ID.into();
        packet.evidence_fingerprint = packet.computed_evidence_fingerprint();
        let response = report_completion_packet(
            State(state.clone()),
            Path("packet-report".into()),
            authorization(FOREIGN_TOKEN),
            Bytes::from(serde_json::to_vec(&packet).unwrap()),
        )
        .await;
        clear_workflow_report_token(FOREIGN_SESSION_ID);
        assert_eq!(response.status(), StatusCode::CONFLICT);

        set_workflow_report_token(SESSION_ID, TOKEN.into());
        let response = report_completion_packet(
            State(state.clone()),
            Path("packet-report".into()),
            authorization(TOKEN),
            Bytes::from(serde_json::to_vec(&packet).unwrap()),
        )
        .await;
        clear_workflow_report_token(SESSION_ID);
        assert_eq!(response.status(), StatusCode::OK);
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .get("packet-report")
            .unwrap()
            .unwrap()
            .completion_packet
            .is_some());
    }

    #[tokio::test]
    async fn complete_rejects_an_oversized_summary_before_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        set_workflow_report_token("summary-limit-session", "summary-limit-token".into());

        let response = complete_recommendation(
            State(state),
            Path("missing".into()),
            authorization("summary-limit-token"),
            Bytes::from(format!(
                "{{\"summary\":\"{}\"}}",
                "x".repeat(MAX_COMPLETION_SUMMARY_CHARS + 1)
            )),
        )
        .await;
        clear_workflow_report_token("summary-limit-session");
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn complete_rejects_malformed_body_before_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let recommendation_id = accepted_recommendation(
            &state,
            "malformed-body-session",
            "malformed-body-session",
            "malformed-body-token",
        );

        let response = complete_recommendation(
            State(state.clone()),
            Path(recommendation_id.clone()),
            authorization("malformed-body-token"),
            Bytes::from_static(br#"{"unknown":true}"#),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .recommendation_store
                .get(&recommendation_id)
                .unwrap()
                .unwrap()
                .status,
            crate::taskmaster::RecommendationStatus::Accepted
        );
        clear_workflow_report_token("malformed-body-session");
    }

    #[tokio::test]
    async fn complete_uses_the_token_session_and_rejects_a_different_target() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let recommendation_id = accepted_recommendation(
            &state,
            "target-session",
            "different-session",
            "complete-token",
        );

        let response = complete_recommendation(
            State(state),
            Path(recommendation_id),
            authorization("complete-token"),
            Bytes::new(),
        )
        .await;
        clear_workflow_report_token("different-session");
        assert_eq!(response.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn complete_returns_completed_recommendation_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let recommendation_id = accepted_recommendation(
            &state,
            "complete-session",
            "complete-session",
            "complete-token-unique",
        );

        let first = complete_recommendation(
            State(state.clone()),
            Path(recommendation_id.clone()),
            authorization("complete-token-unique"),
            Bytes::from_static(br#"{"summary":"Verified by the agent."}"#),
        )
        .await;
        assert_eq!(first.status(), StatusCode::OK);

        let second = complete_recommendation(
            State(state.clone()),
            Path(recommendation_id.clone()),
            authorization("complete-token-unique"),
            Bytes::new(),
        )
        .await;
        assert_eq!(second.status(), StatusCode::OK);

        let events = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_events("complete-session");
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_type == "taskmaster_fix_completed")
                .count(),
            1
        );
        clear_workflow_report_token("complete-session");
    }

    #[tokio::test]
    async fn complete_applies_the_authenticated_report_rate_limit() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let recommendation_id = accepted_recommendation(
            &state,
            "rate-limited-session",
            "rate-limited-session",
            "rate-limit-token",
        );

        for _ in 0..WORKFLOW_REPORT_RATE_LIMIT {
            let response = complete_recommendation(
                State(state.clone()),
                Path(recommendation_id.clone()),
                authorization("rate-limit-token"),
                Bytes::new(),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
        }

        let rejected = complete_recommendation(
            State(state),
            Path(recommendation_id),
            authorization("rate-limit-token"),
            Bytes::new(),
        )
        .await;
        clear_workflow_report_token("rate-limited-session");
        assert_eq!(rejected.status(), StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn list_returns_empty_recommendations_for_a_new_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let response = list_recommendations(State(test_app_state_with_workspace(dir.path()))).await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    fn seed_audit_candidate(state: &std::sync::Arc<crate::AppState>, id: &str) -> String {
        let mut card = recommendation_fixture(id, RecommendationStatus::Proposed, "audit-session");
        let recent = (chrono::Utc::now() - chrono::Duration::days(2))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        card.evidence[0].observed_at = recent;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .put(&card)
            .unwrap();
        card.id
    }

    #[tokio::test]
    async fn run_audit_returns_the_built_cleanup_card() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let flagged = seed_audit_candidate(&state, "audit-under");

        let response = run_recommendation_audit(State(state)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(body["recommendation"].is_object());
        assert_eq!(body["recommendation"]["type"], "cleanup");
        let entries = body["recommendation"]["audit"]["entries"]
            .as_array()
            .unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["id"], flagged);
        assert_eq!(
            entries[0]["criteria"],
            serde_json::json!(["under_eligible"])
        );
    }

    #[tokio::test]
    async fn run_audit_returns_null_when_every_proposed_card_is_healthy() {
        let dir = tempfile::tempdir().unwrap();
        let response =
            run_recommendation_audit(State(test_app_state_with_workspace(dir.path()))).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(body["recommendation"].is_null());
    }

    #[tokio::test]
    async fn run_audit_returns_null_without_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        *state.workspace.lock().unwrap() = None;

        let response = run_recommendation_audit(State(state)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(body["recommendation"].is_null());
    }

    /// Seeds one proposed cleanup card citing the given flagged proposed
    /// improve_workflow ids through its audit entries, all persisted through
    /// the store so the accept path exercises the real graph.
    fn seed_cleanup_batch(state: &std::sync::Arc<crate::AppState>, flagged_ids: &[&str]) -> String {
        let now = chrono::Utc::now().to_rfc3339();
        let entries = flagged_ids
            .iter()
            .map(|id| crate::taskmaster::AuditCleanupEntry {
                id: (*id).into(),
                title: format!("Flagged {id}"),
                criteria: vec![crate::taskmaster::AuditCriterion::UnderEligible],
            })
            .collect();
        let mut card = recommendation_fixture(
            "cleanup-batch-card",
            RecommendationStatus::Proposed,
            "audit-session",
        );
        card.recommendation_type = RecommendationType::Cleanup;
        card.id = "cleanup-batch-card".into();
        card.title = "Recommendation cleanup".into();
        card.requires_approval = true;
        card.chain_id = "cleanup:v1".into();
        card.dedupe_key = "cleanup:v1".into();
        card.evidence = Vec::new();
        card.audit = Some(crate::taskmaster::AuditCleanup {
            entries,
            scanned: flagged_ids.len(),
            healthy: 0,
            stale_after_days: crate::taskmaster::audit::STALE_AFTER_DAYS,
        });
        card.created_at = now.clone();
        card.updated_at = now;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .put(&card)
            .unwrap();
        card.id
    }

    fn seed_flagged(state: &std::sync::Arc<crate::AppState>, id: &str) {
        let mut card = recommendation_fixture(id, RecommendationStatus::Proposed, "audit-session");
        card.evidence[0].observed_at = (chrono::Utc::now() - chrono::Duration::days(2))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .put(&card)
            .unwrap();
    }

    #[tokio::test]
    async fn cleanup_accept_executes_the_bulk_dismissal() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        seed_flagged(&state, "flagged-a");
        let card_id = seed_cleanup_batch(&state, &["flagged-a"]);

        let response = accept_recommendation(
            State(state.clone()),
            Path(card_id.clone()),
            Json(AcceptRequest {
                session_id: None,
                prompt: None,
                packet_mutation: None,
            }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["recommendation"]["id"], "cleanup-batch-card");
        assert_eq!(body["recommendation"]["status"], "completed");
        assert_eq!(body["skipped"], serde_json::json!([]));

        let store = state.workspace.lock().unwrap();
        let store = &store.as_ref().unwrap().recommendation_store;
        let flagged = store.get("flagged-a").unwrap().unwrap();
        assert_eq!(flagged.status, RecommendationStatus::Dismissed);
        assert_eq!(
            flagged
                .workflow_improvement
                .dismissal_watermark
                .as_ref()
                .unwrap()
                .reason
                .as_deref(),
            Some("audit:under_eligible@cleanup-batch-card")
        );
    }

    #[tokio::test]
    async fn cleanup_accept_with_session_id_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let card_id = seed_cleanup_batch(&state, &[]);

        let response = accept_recommendation(
            State(state.clone()),
            Path(card_id.clone()),
            Json(AcceptRequest {
                session_id: Some("no-session".into()),
                prompt: None,
                packet_mutation: None,
            }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        let store = state.workspace.lock().unwrap();
        let card = store
            .as_ref()
            .unwrap()
            .recommendation_store
            .get(&card_id)
            .unwrap()
            .unwrap();
        assert_eq!(card.status, RecommendationStatus::Proposed);
    }

    #[tokio::test]
    async fn improve_workflow_accept_without_session_id_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        seed_flagged(&state, "sessionless-target");

        let response = accept_recommendation(
            State(state.clone()),
            Path("sessionless-target".to_string()),
            Json(AcceptRequest {
                session_id: None,
                prompt: None,
                packet_mutation: None,
            }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        let store = state.workspace.lock().unwrap();
        let card = store
            .as_ref()
            .unwrap()
            .recommendation_store
            .get("sessionless-target")
            .unwrap()
            .unwrap();
        assert_eq!(card.status, RecommendationStatus::Proposed);
    }

    #[tokio::test]
    async fn list_returns_active_parents_and_unparented_proposals_only() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let (parent_id, member_id) = persist_rollup_fixture(&state);

        let response = list_recommendations(State(state)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let ids = body["recommendations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert!(ids.contains(&parent_id.as_str()));
        assert!(ids.contains(&"standalone"));
        assert!(!ids.contains(&member_id.as_str()));
        assert!(!ids.contains(&"dismissed"));
    }

    #[tokio::test]
    async fn lifecycle_inbox_route_returns_guarded_counts_and_recent_history() {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;

        let _token = crate::test_support::open_plan_token::set("taskmaster-test-token").await;
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let workspace_id = dir.path().display().to_string();
        {
            let guard = state.workspace.lock().unwrap();
            let store = &guard.as_ref().unwrap().recommendation_store;
            for (id, status) in [
                ("proposal", RecommendationStatus::Proposed),
                ("accepted", RecommendationStatus::Accepted),
                ("executing", RecommendationStatus::Executing),
                ("failed", RecommendationStatus::Failed),
                ("completed", RecommendationStatus::Completed),
                ("superseded", RecommendationStatus::Superseded),
                ("expired", RecommendationStatus::Expired),
            ] {
                let mut item = recommendation_fixture(id, status, "session");
                item.workspace_id = workspace_id.clone();
                item.target_session_id = Some("session".into());
                store.put(&item).unwrap();
            }
            for i in 0..52 {
                let mut item = recommendation_fixture(
                    &format!("dismissed-{i:02}"),
                    RecommendationStatus::Dismissed,
                    "session",
                );
                item.workspace_id = workspace_id.clone();
                item.updated_at = format!("2026-12-02T10:{i:02}:00Z");
                store.put(&item).unwrap();
            }
        }
        let router = crate::build_router_with_access(
            state.clone(),
            crate::http::api_auth::ApiAccess::enforced("renderer-token".into()),
        );
        let request = |view: &str, token: bool, protocol: bool| {
            let mut request =
                Request::builder().uri(format!("/taskmaster/recommendation-inbox/{view}"));
            request = if token {
                request.header("x-orkworks-open-plan-token", "taskmaster-test-token")
            } else {
                request.header("x-orkworks-renderer-token", "renderer-token")
            };
            if protocol {
                request = request.header("x-orkworks-advice-protocol", "3");
            }
            request.body(Body::empty()).unwrap()
        };
        assert_eq!(
            router
                .clone()
                .oneshot(request("history", false, true))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            router
                .clone()
                .oneshot(request("history", true, false))
                .await
                .unwrap()
                .status(),
            StatusCode::UPGRADE_REQUIRED
        );
        assert_eq!(
            router
                .clone()
                .oneshot(request("unknown", true, true))
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        for (view, expected) in [
            ("to-review", 1),
            ("in-progress", 2),
            ("needs-attention", 1),
            ("history", 50),
        ] {
            let response = router
                .clone()
                .oneshot(request(view, true, true))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body: serde_json::Value = serde_json::from_slice(
                &axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(body["workspaceId"], workspace_id);
            assert_eq!(body["protocolVersion"], 3);
            assert_eq!(body["view"], view);
            assert_eq!(
                body["totals"],
                serde_json::json!({"toReview":1,"inProgress":2,"needsAttention":1,"history":55})
            );
            assert_eq!(body["recommendations"].as_array().unwrap().len(), expected);
            if view == "history" {
                assert_eq!(
                    body["historyWindow"],
                    serde_json::json!({"limit":50,"hasOlder":true})
                );
                assert_eq!(body["recommendations"][0]["id"], "dismissed-51");
                assert_eq!(body["recommendations"][49]["id"], "dismissed-02");
            } else {
                assert!(body["historyWindow"].is_null());
            }
        }
        state.workspace.lock().unwrap().take();
        let response = router
            .oneshot(request("history", true, true))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
    }

    #[test]
    fn lifecycle_projection_excludes_rollup_members_and_orders_history_by_time() {
        let mut parent =
            recommendation_fixture("parent", RecommendationStatus::Executing, "parent-session");
        parent.rollup_member_ids = vec!["member".into()];
        let mut member =
            recommendation_fixture("member", RecommendationStatus::RolledUp, "member-session");
        member.rolled_up_by = Some("parent".into());
        let historical = |id: &str, timestamp: &str| {
            let mut record = recommendation_fixture(id, RecommendationStatus::Completed, "session");
            record.updated_at = timestamp.into();
            record
        };
        let records = vec![
            parent,
            member,
            historical("b", "2026-12-02T11:00:00+01:00"),
            historical("a", "2026-12-02T10:00:00Z"),
            historical("invalid", "not a timestamp"),
            historical("latest", "2026-12-02T10:01:00Z"),
        ];
        let response = super::project_inbox(
            "workspace-1".into(),
            super::InboxView::History,
            records.clone(),
            vec![],
        );
        assert_eq!(response.totals.in_progress, 1);
        assert_eq!(response.totals.history, 4);
        assert_eq!(
            response
                .recommendations
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            vec!["latest", "a", "b", "invalid"]
        );
        assert_eq!(response.recommendations.last().unwrap().updated_at, "");
        assert!(!response.history_window.unwrap().has_older);
        let progress = super::project_inbox(
            "workspace-1".into(),
            super::InboxView::InProgress,
            records,
            vec![],
        );
        assert_eq!(progress.recommendations.len(), 1);
        assert_eq!(progress.recommendations[0].id, "parent");
    }

    #[tokio::test]
    async fn lifecycle_inbox_does_not_enumerate_unavailable_improvement_history() {
        let _token = crate::test_support::open_plan_token::set("taskmaster-test-token").await;
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session = "history-hidden-session";
        let id = accepted_unverified(&state, session, "history-hidden-token");
        clear_workflow_report_token(session);
        {
            let lock = state.workspace.lock().unwrap();
            let store = &lock.as_ref().unwrap().recommendation_store;
            store
                .complete_accepted(&id, "2026-12-02T10:00:00Z".into())
                .unwrap()
                .unwrap();
        }
        let mut headers = assessment_authorized_headers();
        headers.insert("x-orkworks-advice-protocol", "3".parse().unwrap());
        let response = super::recommendation_inbox(
            State(state.clone()),
            Path(super::InboxView::History),
            headers,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["totals"]["history"], 0);
        assert_eq!(value["recommendations"], serde_json::json!([]));
        assert!(!String::from_utf8_lossy(&body).contains("MODEL_TEXT"));
        let lock = state.workspace.lock().unwrap();
        let saved = lock
            .as_ref()
            .unwrap()
            .recommendation_store
            .get(&id)
            .unwrap()
            .unwrap();
        assert_eq!(saved.status, RecommendationStatus::Completed);
        assert_eq!(
            saved.title, "MODEL_TEXT",
            "read projection must not rewrite stored history"
        );
    }

    #[test]
    fn list_projection_keeps_executing_rollup_parents_actionable_for_audit() {
        let mut parent = recommendation_fixture(
            "executing-parent",
            RecommendationStatus::Executing,
            "session-parent",
        );
        parent.rollup_member_ids = vec!["executing-member".into()];
        parent.rollup_member_dedupe_keys = vec!["dedupe-executing-member".into()];
        let mut member = recommendation_fixture(
            "executing-member",
            RecommendationStatus::RolledUp,
            "session-member",
        );
        member.rolled_up_by = Some(parent.id.clone());

        let projected = actionable_recommendations(vec![member, parent]);
        assert_eq!(projected.len(), 1);
        assert_eq!(projected[0].id, "executing-parent");
    }

    #[test]
    fn live_executing_recommendations_are_not_recoverable() {
        let mut recommendation = recommendation_fixture(
            "executing-live-target",
            RecommendationStatus::Executing,
            "session-live",
        );
        recommendation.target_session_id = Some("session-live".into());
        let live = std::collections::HashSet::from(["session-live".to_string()]);
        let no_live_target = std::collections::HashSet::new();

        assert!(!manual_analysis_recovery_allowed(&recommendation, &live));
        assert!(manual_analysis_recovery_allowed(
            &recommendation,
            &no_live_target
        ));
    }

    #[tokio::test]
    async fn detail_exposes_rollup_relationship_and_problem_area_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let (parent_id, member_id) = persist_rollup_fixture(&state);

        let parent = get_recommendation(State(state.clone()), Path(parent_id.clone())).await;
        assert_eq!(parent.status(), StatusCode::OK);
        let body = axum::body::to_bytes(parent.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["rollupMemberIds"], serde_json::json!([member_id]));
        assert_eq!(
            body["rollupMemberDedupeKeys"],
            serde_json::json!(["improve_workflow:v1:test:rollup-member"])
        );
        assert_eq!(body["rollupGeneration"], 7);
        assert!(body["rolledUpBy"].is_null());
        assert_eq!(body["evidence"][0]["problemArea"], "model detection");

        let member = get_recommendation(State(state), Path("rollup-member".into())).await;
        assert_eq!(member.status(), StatusCode::OK);
        let body = axum::body::to_bytes(member.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["status"], "rolled_up");
        assert_eq!(body["rolledUpBy"], parent_id);
    }

    #[tokio::test]
    async fn actions_against_rolled_up_members_conflict_without_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let (_, member_id) = persist_rollup_fixture(&state);
        let before = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .get(&member_id)
            .unwrap()
            .unwrap();

        let dismissed =
            dismiss_recommendation(State(state.clone()), Path(member_id.clone()), None).await;
        assert_eq!(dismissed.status(), StatusCode::CONFLICT);

        let accepted = accept_recommendation(
            State(state.clone()),
            Path(member_id.clone()),
            Json(AcceptRequest {
                session_id: Some("unrelated-session".into()),
                prompt: Some("attempted mutation".into()),
                packet_mutation: None,
            }),
        )
        .await;
        assert_eq!(accepted.status(), StatusCode::CONFLICT);

        let after = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .get(&member_id)
            .unwrap()
            .unwrap();
        assert_eq!(after, before);
    }

    #[tokio::test]
    async fn get_and_dismiss_return_not_found_for_unknown_recommendations() {
        let dir = tempfile::tempdir().unwrap();
        let state = State(test_app_state_with_workspace(dir.path()));
        assert_eq!(
            get_recommendation(state.clone(), Path("missing".into()))
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            dismiss_recommendation(state, Path("missing".into()), None)
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn analyze_requires_the_electron_open_workspace_capability() {
        let dir = tempfile::tempdir().unwrap();
        let state = State(test_app_state_with_workspace(dir.path()));
        let response = analyze_taskmaster(state, HeaderMap::new()).await;
        assert_ne!(response.status(), StatusCode::OK);
        assert!(matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::SERVICE_UNAVAILABLE
        ));
    }

    #[tokio::test]
    async fn analyze_keeps_the_active_brain_recommendation_gate() {
        let _token = crate::test_support::open_plan_token::set("taskmaster-test-token").await;
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let mut active = recommendation_fixture(
            "active-brain-recommendation",
            RecommendationStatus::Proposed,
            "source-session",
        );
        active.dedupe_key = "proactive:v1:documentation:fact".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .put(&active)
            .unwrap();

        let response = analyze_taskmaster(State(state), assessment_authorized_headers()).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["status"], "active_recommendation");
        assert_eq!(value["recommendation"]["id"], active.id);
        assert_eq!(value["recommendation"]["status"], "proposed");
    }

    #[tokio::test]
    async fn accept_returns_not_found_for_unknown_recommendation() {
        let dir = tempfile::tempdir().unwrap();
        let state = State(test_app_state_with_workspace(dir.path()));
        let response = accept_recommendation(
            state,
            Path("missing".into()),
            Json(AcceptRequest {
                session_id: Some("no-session".into()),
                prompt: None,
                packet_mutation: None,
            }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn accept_returns_not_found_when_target_session_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().unwrap();
            for key in ["one", "two"] {
                workspace
                    .workflow_observations
                    .record_observation(
                        "http-accept-session",
                        crate::workflow_observations::ObservationOrigin::Peon,
                        key,
                        crate::workflow_observations::ObservationCandidate {
                            kind: crate::workflow_observations::ObservationKind::Obstacle,
                            description: "The setup blocks progress".into(),
                            evidence: "The same command failed twice".into(),
                            problem_area: None,
                            reported_impact: crate::workflow_observations::Impact::Medium,
                            confidence: Some(0.8),
                        },
                    )
                    .unwrap();
            }
        }
        crate::session_application::SessionApplication::new(state.clone())
            .refresh_workflow_recommendations();
        let recommendation_id = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .list()
            .unwrap()
            .pop()
            .unwrap()
            .id;

        let response = accept_recommendation(
            State(state),
            Path(recommendation_id),
            Json(AcceptRequest {
                session_id: Some("no-such-session".into()),
                prompt: None,
                packet_mutation: None,
            }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn accept_returns_conflict_for_already_accepted_recommendation() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        {
            let workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().unwrap();
            for key in ["one", "two"] {
                workspace
                    .workflow_observations
                    .record_observation(
                        "http-accept-conflict-session",
                        crate::workflow_observations::ObservationOrigin::Peon,
                        key,
                        crate::workflow_observations::ObservationCandidate {
                            kind: crate::workflow_observations::ObservationKind::Obstacle,
                            description: "The setup blocks progress".into(),
                            evidence: "The same command failed twice".into(),
                            problem_area: None,
                            reported_impact: crate::workflow_observations::Impact::Medium,
                            confidence: Some(0.8),
                        },
                    )
                    .unwrap();
            }
        }
        crate::session_application::SessionApplication::new(state.clone())
            .refresh_workflow_recommendations();
        let recommendation_id = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .list()
            .unwrap()
            .pop()
            .unwrap()
            .id;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .begin_execution(
                &recommendation_id,
                "already-accepted-target".into(),
                "2026-09-06T00:00:00Z".into(),
            )
            .unwrap();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .recommendation_store
            .complete_execution(&recommendation_id, "2026-09-06T00:00:01Z".into())
            .unwrap();

        let response = accept_recommendation(
            State(state),
            Path(recommendation_id),
            Json(AcceptRequest {
                session_id: Some("some-other-session".into()),
                prompt: None,
                packet_mutation: None,
            }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn completion_packet_and_complete_handlers_reject_oversized_bodies() {
        const SESSION_ID: &str = "oversized-completion-session";
        const TOKEN: &str = "oversized-completion-token";

        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        set_workflow_report_token(SESSION_ID, TOKEN.into());

        let oversized_complete = format!(r#"{{"summary":"{}"}}"#, "x".repeat(16 * 1024 + 1));
        let complete_response = complete_recommendation(
            State(state.clone()),
            Path("missing".into()),
            authorization(TOKEN),
            Bytes::from(oversized_complete),
        )
        .await;

        let oversized_packet = " ".repeat(1024 * 1024 + 1);
        let packet_response = report_completion_packet(
            State(state),
            Path("missing".into()),
            authorization(TOKEN),
            Bytes::from(oversized_packet),
        )
        .await;
        clear_workflow_report_token(SESSION_ID);

        assert_eq!(complete_response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(packet_response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }
}
