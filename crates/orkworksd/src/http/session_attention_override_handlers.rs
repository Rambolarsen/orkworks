use crate::{
    session_application::{AttentionOverrideAction, ManualAttention, SessionApplication},
    AppState,
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use std::sync::Arc;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AttentionOverrideRequest {
    workspace_identity: String,
    action: AttentionOverrideAction,
    attention: Option<ManualAttention>,
    attention_updated_at: Option<String>,
}

pub(crate) async fn session_attention_override(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(request): Json<AttentionOverrideRequest>,
) -> Response {
    if let Err(status) = super::session_handlers::authorize_plan_request(&headers) {
        return status.into_response();
    }
    match tokio::task::spawn_blocking(move || {
        SessionApplication::new(state).session_attention_override(
            &id,
            &request.workspace_identity,
            request.action,
            request.attention,
            request.attention_updated_at.as_deref(),
        )
    })
    .await
    {
        Ok(Ok(override_state)) => Json(override_state).into_response(),
        Ok(Err(error)) => super::session_handlers::application_error_response(error),
        Err(_) => axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    #[tokio::test]
    async fn attention_override_route_requires_desktop_authority_and_persists_user_status() {
        let _token = crate::test_support::open_plan_token::set("override-test-token").await;
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let (runtime, _rx) = crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        let mut info = crate::test_support::test_session_info(
            "override-route",
            "Fix login",
            dir.path().display().to_string(),
            "running",
            "now",
        );
        info.lifecycle = "alive".into();
        info.lifecycle_phase = "active".into();
        let stamp = "2026-12-20T09:00:00Z";
        info.attention = Some("needs_you".into());
        info.observed_status = Some("waiting_for_input".into());
        info.provenance.attention_source = Some("peon".into());
        info.provenance.attention_updated_at = Some(stamp.into());
        info.detected_question = Some("Continue?".into());
        state.sessions.lock().unwrap().insert(
            "override-route".into(),
            crate::SessionHandle {
                info,
                runtime,
                kill_tx: tokio::sync::watch::channel(false).0,
                active_work_hook: false,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: Default::default(),
            },
        );
        let mut meta = crate::test_support::test_session_metadata(
            "override-route",
            "Fix login",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.attention = Some("needs_you".into());
        meta.observed_status = Some("waiting_for_input".into());
        meta.provenance.attention_updated_at = Some(stamp.into());
        meta.detected_question = Some("Continue?".into());
        meta.needs_user_input = Some(true);
        meta.suggested_options = Some(vec!["Yes".into()]);
        meta.provenance.attention_source = Some("peon".into());
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        let app = crate::build_router(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/sessions/override-route/attention-override",
            listener.local_addr().unwrap()
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();
        let workspace_id = dir.path().canonicalize().unwrap().display().to_string();
        let body = serde_json::json!({
            "workspaceIdentity": workspace_id,
            "action": "set",
            "attention": "needs_you"
        })
        .to_string();

        // Unauthorized request is rejected with 401.
        let unauthorized = client
            .post(&url)
            .header("content-type", "application/json")
            .body(body.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        // Authorized request with invalid attention ("capped") is rejected with 422.
        let invalid = client
            .post(&url)
            .header("content-type", "application/json")
            .header("x-orkworks-open-plan-token", "override-test-token")
            .body(
                serde_json::json!({
                    "workspaceIdentity": workspace_id,
                    "action": "set",
                    "attention": "capped"
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let dismiss = |timestamp: &str| {
            client.post(&url)
            .header("x-orkworks-open-plan-token", "override-test-token")
            .json(&serde_json::json!({"workspaceIdentity":workspace_id, "action":"dismiss_peon", "attentionUpdatedAt":timestamp}))
        };
        assert_eq!(
            dismiss("2026-12-20T08:00:00Z")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::CONFLICT
        );
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut("override-route")
            .unwrap()
            .info
            .attention_reason = Some(crate::session_types::AttentionReason::Approval);
        assert_eq!(
            dismiss(stamp).send().await.unwrap().status(),
            StatusCode::CONFLICT
        );
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut("override-route")
            .unwrap()
            .info
            .attention_reason = None;
        // A later owner can have committed before its live projection catches up.
        let write_stored = |record: &crate::metadata::SessionMetadata| {
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(record);
        };
        let mut newer = meta.clone();
        newer.provenance.attention_updated_at = Some("2026-12-20T09:01:00Z".into());
        write_stored(&newer);
        assert_eq!(
            dismiss(stamp).send().await.unwrap().status(),
            StatusCode::CONFLICT
        );
        newer.provenance.attention_updated_at = Some(stamp.into());
        newer.provenance.attention_source = Some("agent".into());
        write_stored(&newer);
        assert_eq!(
            dismiss(stamp).send().await.unwrap().status(),
            StatusCode::CONFLICT
        );
        write_stored(&meta);
        let cleared = dismiss(stamp).send().await.unwrap();
        assert_eq!(cleared.status(), StatusCode::OK);
        assert_eq!(
            cleared.json::<serde_json::Value>().await.unwrap(),
            serde_json::json!({"attention":null,"automatic":true})
        );
        {
            let sessions = state.sessions.lock().unwrap();
            let info = &sessions["override-route"].info;
            assert!(info.attention.is_none() && info.detected_question.is_none());
        }
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session("override-route")
            .unwrap();
        assert!(saved.observed_status.is_none() && saved.detected_question.is_none());
        assert!(saved.needs_user_input.is_none() && saved.suggested_options.is_none());
        assert_eq!(saved.last_activity, meta.last_activity);
        assert_eq!(
            dismiss(stamp).send().await.unwrap().status(),
            StatusCode::CONFLICT
        );

        // Authorized valid request succeeds and persists user provenance.
        let ok = client
            .post(&url)
            .header("content-type", "application/json")
            .header("x-orkworks-open-plan-token", "override-test-token")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        let payload: serde_json::Value = ok.json().await.unwrap();
        assert_eq!(
            payload,
            serde_json::json!({"attention": "needs_you", "automatic": false})
        );

        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session("override-route")
            .unwrap();
        assert_eq!(stored.attention.as_deref(), Some("needs_you"));
        assert_eq!(stored.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(stored.attention_source(), "user");
        assert_eq!(stored.attention_origin(), "user");

        let manual_stamp = stored.provenance.attention_updated_at.as_deref().unwrap();
        assert_eq!(
            dismiss(manual_stamp).send().await.unwrap().status(),
            StatusCode::CONFLICT
        );

        // Restore automatic via HTTP route.
        let restore = client
            .post(&url)
            .header("content-type", "application/json")
            .header("x-orkworks-open-plan-token", "override-test-token")
            .body(
                serde_json::json!({
                    "workspaceIdentity": workspace_id,
                    "action": "automatic"
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        server.abort();
        assert_eq!(restore.status(), StatusCode::OK);
        let restored: serde_json::Value = restore.json().await.unwrap();
        assert_eq!(
            restored,
            serde_json::json!({"attention": null, "automatic": true})
        );
    }
}
