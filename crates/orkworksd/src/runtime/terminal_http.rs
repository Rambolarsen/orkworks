use crate::runtime::terminal_runtime::handle_session_terminal;
use crate::session_application::{saved_record::ReadFailure, SessionApplication};
use crate::{metadata, AppState};
use axum::{
    extract::{
        ws::{Message, WebSocketUpgrade},
        Path, Query, State,
    },
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Serialize)]
pub(crate) struct TerminalOutputResponse {
    pub(crate) lines: Vec<metadata::TerminalOutputRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cols: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) rows: Option<u16>,
}

#[derive(Serialize)]
pub(crate) struct SummaryLogEntry {
    pub(crate) timestamp: String,
    pub(crate) summary: String,
    pub(crate) source: String,
    pub(crate) confidence: Option<f64>,
    #[serde(rename = "recommendationId", skip_serializing_if = "Option::is_none")]
    pub(crate) recommendation_id: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct SummaryLogResponse {
    pub(crate) entries: Vec<SummaryLogEntry>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkflowObservationEntry {
    pub(crate) id: String,
    pub(crate) sequence: u64,
    pub(crate) observed_at: String,
    pub(crate) kind: crate::workflow_observations::ObservationKind,
    pub(crate) description: String,
    pub(crate) evidence: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) problem_area: Option<String>,
    pub(crate) reported_impact: crate::workflow_observations::Impact,
    pub(crate) source: crate::workflow_observations::ObservationSource,
    pub(crate) confidence: f64,
}

#[derive(Serialize)]
pub(crate) struct WorkflowObservationsResponse {
    pub(crate) observations: Vec<WorkflowObservationEntry>,
}

pub(crate) async fn get_terminal_output(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let query = tokio::task::spawn_blocking(move || {
        SessionApplication::new(state).get_terminal_output(&id)
    })
    .await
    .unwrap_or_else(|error| {
        tracing::error!(%error, "terminal-output metadata task failed");
        crate::session_application::TerminalOutputQuery {
            lines: Vec::new(),
            size: None,
        }
    });
    Json(TerminalOutputResponse {
        lines: query.lines,
        cols: query.size.map(|(cols, _)| cols),
        rows: query.size.map(|(_, rows)| rows),
    })
}

pub(crate) async fn get_summary_log(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let entries = tokio::task::spawn_blocking(move || {
        let entries = SessionApplication::new(state).get_summary_log(&id)?;
        Ok::<_, ReadFailure>(
            entries
                .into_iter()
                .map(|entry| SummaryLogEntry {
                    timestamp: entry.timestamp,
                    summary: entry.summary,
                    source: entry.source,
                    confidence: entry.confidence,
                    recommendation_id: entry.recommendation_id,
                })
                .collect(),
        )
    })
    .await
    .unwrap_or_else(|error| {
        tracing::error!(%error, "summary-log metadata task failed");
        Ok(Vec::new())
    });
    match entries {
        Ok(entries) => Json(SummaryLogResponse { entries }).into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

pub(crate) async fn get_session_workflow_observations(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let read = tokio::task::spawn_blocking(move || {
        SessionApplication::new(state).get_session_workflow_observations(&id)
    })
    .await
    .unwrap_or_else(|error| {
        tracing::error!(%error, "workflow-observations metadata task failed");
        Err(ReadFailure::Unavailable)
    });
    let Ok(observations) = read else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let observations = observations
        .into_iter()
        .map(|obs| WorkflowObservationEntry {
            id: obs.id,
            sequence: obs.sequence,
            observed_at: obs.observed_at,
            kind: obs.kind,
            description: obs.description,
            evidence: obs.evidence,
            problem_area: obs.problem_area,
            reported_impact: obs.reported_impact,
            source: obs.source,
            confidence: obs.confidence,
        })
        .collect();
    Json(WorkflowObservationsResponse { observations }).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TerminalAttachmentQuery {
    terminal_color_reply_version: Option<String>,
}

pub(crate) async fn session_terminal_handler(
    ws: WebSocketUpgrade,
    Path(id): Path<String>,
    Query(query): Query<TerminalAttachmentQuery>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    // Every branch must select the offered subprotocol: a browser fails the
    // handshake otherwise and never sees the refusal message.
    let ws = ws.protocols([crate::http::api_auth::WEBSOCKET_PROTOCOL]);
    let session_status = {
        let sessions = state.sessions.lock().unwrap();
        sessions.get(&id).map(|h| h.info.status.clone())
    };

    match session_status {
        None => ws.on_upgrade(|mut ws| async move {
            let _ = ws.send(Message::Text("session not found".into())).await;
            let _ = ws.close().await;
        }),
        Some(ref status) if status == "killed" || status == "ended" || status == "error" => {
            let msg = format!("session {status}");
            ws.on_upgrade(move |mut ws| async move {
                let _ = ws.send(Message::Text(msg.into())).await;
                let _ = ws.close().await;
            })
        }
        Some(_) => {
            let supports_managed_color_replies =
                query.terminal_color_reply_version.is_some_and(|version| {
                    version == super::terminal_color::REPLY_PROTOCOL_VERSION.to_string()
                });
            ws.on_upgrade(move |ws| {
                handle_session_terminal(ws, id, state, supports_managed_color_replies)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::{extract::State, response::IntoResponse};

    async fn response_json(response: impl IntoResponse) -> serde_json::Value {
        let response = response.into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    #[tokio::test]
    async fn get_terminal_output_reads_persisted_terminal_history_for_dead_session() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "dead-session".to_string();

        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.append_terminal_output_records(
                &session_id,
                &[metadata::TerminalOutputRecord::raw("first line", "\r\n")],
            );
        }

        let response = get_terminal_output(State(state), Path(session_id))
            .await
            .into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK);

        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            payload["lines"],
            serde_json::json!([{"text": "first line", "delimiter": "\r\n"}])
        );
    }

    #[tokio::test]
    async fn get_terminal_output_includes_recorded_size_when_present() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "sized-session".to_string();

        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.append_terminal_output_records(
                &session_id,
                &[metadata::TerminalOutputRecord::raw("line", "\r\n")],
            );
            ws.metadata.write_terminal_size(&session_id, 120, 40);
        }

        let payload =
            response_json(get_terminal_output(State(state), Path(session_id)).await).await;

        assert_eq!(payload["cols"], serde_json::json!(120));
        assert_eq!(payload["rows"], serde_json::json!(40));
    }

    #[tokio::test]
    async fn get_terminal_output_omits_size_when_not_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "unsized-session".to_string();

        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.append_terminal_output_records(
                &session_id,
                &[metadata::TerminalOutputRecord::raw("line", "\r\n")],
            );
        }

        let payload =
            response_json(get_terminal_output(State(state), Path(session_id)).await).await;

        assert!(payload.get("cols").is_none());
        assert!(payload.get("rows").is_none());
    }

    #[tokio::test]
    async fn get_terminal_output_returns_legacy_strings_for_legacy_history() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "legacy-dead-session".to_string();
        {
            let ws_guard = state.workspace.lock().unwrap();
            let store = &ws_guard.as_ref().unwrap().metadata;
            let path = store.events_dir().join(format!("{session_id}.terminal"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "legacy line\n").unwrap();
        }

        let payload =
            response_json(get_terminal_output(State(state), Path(session_id)).await).await;
        assert_eq!(payload["lines"], serde_json::json!(["legacy line"]));
    }

    #[tokio::test]
    async fn get_summary_log_preserves_legacy_history_across_current_summary_clear_and_reopen() {
        use crate::metadata::agent_patch::AgentPatchEnvelope;
        use serde_json::json;

        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "summary-session";
        let history = concat!(
            r#"{"type":"session.status","timestamp":"2026-10-31T08:00:00Z","status":"working"}"#,
            "\n",
            r#"{"type":"peon.checkpoint","timestamp":"2026-10-31T10:00:00Z","status":"working","summary":"First checkpoint","source":"peon","confidence":0.91}"#,
            "\n",
            "{unreadable line}\n",
            r#"{"type":"peon.checkpoint","timestamp":"2026-10-31T10:00:00Z","status":"working","summary":"Missing provenance"}"#,
            "\n",
            r#"{"type":"recommendation.completed","timestamp":"2026-10-31T10:00:00Z","status":"done","summary":"Completed previous task","source":"agent_hook","confidence":null,"recommendationId":"recommendation-retired-task"}"#,
            "\n",
            r#"{"type":"peon.checkpoint","timestamp":"2026-10-31T09:00:00Z","status":"done","summary":"Late imported checkpoint","source":"agent","confidence":0.8}"#,
            "\n",
        );
        let events_path = {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            let mut metadata = test_session_metadata(
                session_id,
                "Persisted",
                dir.path().display().to_string(),
                "running",
                "2026-10-31T08:00:00Z",
                "2026-10-31T10:00:00Z",
            );
            metadata.lifecycle = "alive".into();
            metadata.lifecycle_phase = "active".into();
            metadata.connectivity = "online".into();
            metadata.terminal_outcome = None;
            metadata.final_observed_status_snapshot = None;
            metadata.cwd = dir.path().display().to_string();
            metadata.summary = Some("Current work".into());
            metadata.provenance.summary_source = Some("agent".into());
            metadata.provenance.summary_confidence = Some(1.0);
            metadata.provenance.summary_observed_at = Some("2026-10-31T10:00:00Z".into());
            store.try_write_session(&metadata).unwrap();
            let path = store.events_dir().join(format!("{session_id}.ndjson"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, history).unwrap();
            path
        };
        let expected = json!({
            "entries": [
                {
                    "timestamp": "2026-10-31T10:00:00Z",
                    "summary": "First checkpoint",
                    "source": "peon",
                    "confidence": 0.91
                },
                {
                    "timestamp": "2026-10-31T10:00:00Z",
                    "summary": "Completed previous task",
                    "source": "agent_hook",
                    "confidence": null,
                    "recommendationId": "recommendation-retired-task"
                },
                {
                    "timestamp": "2026-10-31T09:00:00Z",
                    "summary": "Late imported checkpoint",
                    "source": "agent",
                    "confidence": 0.8
                }
            ]
        });
        let initial =
            response_json(get_summary_log(State(state.clone()), Path(session_id.into())).await)
                .await;
        assert_eq!(initial, expected);
        assert_eq!(std::fs::read(&events_path).unwrap(), history.as_bytes());

        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            let current = store
                .try_read_revisioned_session(session_id)
                .unwrap()
                .unwrap();
            let request: AgentPatchEnvelope = serde_json::from_value(json!({
                "metadataRevision": String::from(current.revision),
                "patch": { "agentMetadata": { "summary": null } }
            }))
            .unwrap();
            let updated = store
                .apply_agent_patch(session_id, &request.metadata_revision, &request.patch)
                .unwrap()
                .metadata;
            assert_eq!(updated.summary, None);
            assert_eq!(updated.provenance.summary_source, None);
            assert_eq!(updated.provenance.summary_confidence, None);
            assert_eq!(updated.provenance.summary_observed_at, None);
        }
        assert_eq!(std::fs::read(&events_path).unwrap(), history.as_bytes());
        drop(state);

        let reopened = test_app_state_with_workspace(dir.path());
        let reloaded =
            response_json(get_summary_log(State(reopened), Path(session_id.into())).await).await;
        assert_eq!(reloaded, expected);
        assert_eq!(std::fs::read(&events_path).unwrap(), history.as_bytes());
    }

    #[tokio::test]
    async fn get_summary_log_returns_empty_entries_for_absent_data() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let missing_file = response_json(
            get_summary_log(State(state.clone()), Path("unknown-session".into())).await,
        )
        .await;
        assert_eq!(missing_file, serde_json::json!({ "entries": [] }));

        {
            let ws_guard = state.workspace.lock().unwrap();
            ws_guard.as_ref().unwrap().metadata.append_event(
                "legacy-only",
                &metadata::Event {
                    event_type: "session.status".into(),
                    timestamp: "t0".into(),
                    status: "working".into(),
                    observed_status: None,
                    confidence: None,
                    summary: None,
                    source: None,
                    recommendation_id: None,
                },
            );
        }
        let no_checkpoints =
            response_json(get_summary_log(State(state.clone()), Path("legacy-only".into())).await)
                .await;
        assert_eq!(no_checkpoints, serde_json::json!({ "entries": [] }));

        *state.workspace.lock().unwrap() = None;
        let missing_workspace =
            response_json(get_summary_log(State(state), Path("any-session".into())).await).await;
        assert_eq!(missing_workspace, serde_json::json!({ "entries": [] }));
    }

    #[tokio::test]
    async fn get_session_workflow_observations_returns_only_that_sessions_records() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "obs-session".to_string();

        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&test_session_metadata(
                &session_id,
                "Persisted",
                dir.path().display().to_string(),
                "ended",
                "t0",
                "t0",
            ));
            ws.workflow_observations
                .record_observation(
                    &session_id,
                    crate::workflow_observations::ObservationOrigin::Agent,
                    "key-1",
                    crate::workflow_observations::ObservationCandidate {
                        kind: crate::workflow_observations::ObservationKind::Obstacle,
                        description: "Hit a snag".into(),
                        evidence: "concrete evidence".into(),
                        problem_area: None,
                        reported_impact: crate::workflow_observations::Impact::Medium,
                        confidence: None,
                    },
                )
                .unwrap();
            ws.workflow_observations
                .record_observation(
                    "other-session",
                    crate::workflow_observations::ObservationOrigin::Agent,
                    "key-2",
                    crate::workflow_observations::ObservationCandidate {
                        kind: crate::workflow_observations::ObservationKind::Workaround,
                        description: "Unrelated".into(),
                        evidence: "other evidence".into(),
                        problem_area: None,
                        reported_impact: crate::workflow_observations::Impact::Low,
                        confidence: None,
                    },
                )
                .unwrap();
        }

        let payload = response_json(
            get_session_workflow_observations(State(state), Path(session_id.clone())).await,
        )
        .await;

        let observations = payload["observations"].as_array().unwrap();
        assert_eq!(observations.len(), 1);
        assert_eq!(observations[0]["description"], "Hit a snag");
        assert_eq!(observations[0]["kind"], "obstacle");
        assert_eq!(observations[0]["reportedImpact"], "medium");
        assert_eq!(observations[0]["source"], "agent");
        assert!(observations[0].get("problemArea").is_none());
    }

    #[tokio::test]
    async fn get_session_workflow_observations_returns_empty_for_unknown_session() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());

        let payload = response_json(
            get_session_workflow_observations(State(state), Path("unknown-session".into())).await,
        )
        .await;

        assert_eq!(payload, serde_json::json!({ "observations": [] }));
    }

    #[tokio::test]
    async fn get_summary_log_returns_empty_entries_for_orphan_event_log() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let session_id = "orphan-summary".to_string();
        {
            let ws_guard = state.workspace.lock().unwrap();
            ws_guard.as_ref().unwrap().metadata.append_event(
                &session_id,
                &metadata::Event {
                    event_type: "peon.inference".into(),
                    timestamp: "t1".into(),
                    status: "done".into(),
                    observed_status: Some("done".into()),
                    confidence: Some(0.9),
                    summary: Some("Orphaned checkpoint".into()),
                    source: Some("peon".into()),
                    recommendation_id: None,
                },
            );
        }

        let payload = response_json(get_summary_log(State(state), Path(session_id)).await).await;

        assert_eq!(payload, serde_json::json!({ "entries": [] }));
    }
}
