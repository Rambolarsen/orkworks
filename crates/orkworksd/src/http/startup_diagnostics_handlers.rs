//! Bounded, allowlisted startup bug-report diagnostics for an existing session.
//! Never serializes paths, prompts, session labels, raw CLI output, or credentials.

use crate::harness::definition::DefinitionOrigin;
use crate::metadata::session_storage::SessionStorage;
use crate::session_application::saved_record::{ReadFailure, SavedRecord};
use crate::startup_failure::StartupFailure;
use crate::AppState;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartupDiagnosticsResponse {
    pub(crate) coding_tool_id: Option<String>,
    pub(crate) coding_tool_name: Option<String>,
    pub(crate) coding_tool_version: Option<String>,
    pub(crate) startup_failure: Option<StartupFailure>,
}

fn builtin_coding_tool_name(harness_id: &str) -> Option<&'static str> {
    match harness_id {
        "claude-code" => Some("Claude Code"),
        "opencode" => Some("OpenCode"),
        "codex" => Some("Codex"),
        "antigravity" => Some("Antigravity CLI"),
        "gemini" => Some("Gemini CLI"),
        "aider" => Some("Aider"),
        "copilot" => Some("GitHub Copilot CLI"),
        "generic-shell" => Some("Shell"),
        _ => None,
    }
}

fn is_valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

async fn resolve_session_snapshot(
    state: &Arc<AppState>,
    session_id: &str,
) -> Result<Option<(Option<String>, Option<StartupFailure>)>, ReadFailure> {
    let saved = match SavedRecord::find(state, session_id).await {
        Err(ReadFailure::Missing) => Ok(None),
        saved => saved.map(|saved| saved.map(|saved| saved.metadata)),
    };
    let live = state.sessions.lock().ok().and_then(|sessions| {
        sessions.get(session_id).map(|handle| {
            let harness = handle
                .info
                .harness_id
                .clone()
                .or_else(|| handle.info.harness.clone())
                .filter(|value| !value.trim().is_empty());
            (harness, handle.info.startup_failure.clone())
        })
    });
    let reader = state.workspace.lock().ok().and_then(|guard| {
        guard
            .as_ref()
            .map(|workspace| workspace.metadata.session_reader())
    });
    let persisted = match (saved, reader) {
        // A running session still answers for itself.
        (Err(_), _) if live.is_some() => None,
        (Err(failure), _) => return Err(failure),
        (Ok(Some(meta)), _) => Some(meta),
        (Ok(None), Some(reader)) if reader.storage() == SessionStorage::LegacyJson => {
            let id = session_id.to_owned();
            tokio::task::spawn_blocking(move || reader.read(&id))
                .await
                .ok()
                .flatten()
        }
        (Ok(None), _) => None,
    };
    let persisted = persisted.map(|meta| {
        let harness = (!meta.harness.trim().is_empty()).then_some(meta.harness);
        (harness, meta.startup_failure)
    });
    Ok(match (live, persisted) {
        (Some((live_harness, live_failure)), Some((saved_harness, saved_failure))) => Some((
            live_harness.or(saved_harness),
            live_failure.or(saved_failure),
        )),
        (Some(snapshot), None) | (None, Some(snapshot)) => Some(snapshot),
        (None, None) => None,
    })
}

fn resolve_allowlisted_tool(
    state: &AppState,
    harness_id: Option<&str>,
) -> (Option<String>, Option<String>, Option<(String, String)>) {
    let Some(harness_id) = harness_id.map(str::trim).filter(|id| !id.is_empty()) else {
        return (None, None, None);
    };
    let catalog_entry = state
        .harness_catalog
        .read()
        .ok()
        .and_then(|registry| registry.get(harness_id).cloned());
    if let Some(resolved) = catalog_entry {
        let (tool_id, tool_name) = match (
            resolved.origin,
            builtin_coding_tool_name(&resolved.definition.id),
        ) {
            (DefinitionOrigin::Builtin | DefinitionOrigin::Override, Some(name)) => {
                (resolved.definition.id.clone(), name.to_owned())
            }
            _ => ("custom".to_owned(), "Custom coding tool".to_owned()),
        };
        let command = resolved.launch_command();
        let probe = (!resolved.definition.retired && !command.is_empty())
            .then_some((resolved.definition.id, command));
        return (Some(tool_id), Some(tool_name), probe);
    }
    if let Some(name) = builtin_coding_tool_name(harness_id) {
        return (Some(harness_id.to_owned()), Some(name.to_owned()), None);
    }
    (
        Some("custom".to_owned()),
        Some("Custom coding tool".to_owned()),
        None,
    )
}

pub(crate) async fn get_startup_diagnostics(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = super::session_handlers::authorize_plan_request(&headers) {
        return status.into_response();
    }
    if !is_valid_session_id(&id) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let (harness_id, startup_failure) = match resolve_session_snapshot(&state, &id).await {
        Ok(Some(snapshot)) => snapshot,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    let (coding_tool_id, coding_tool_name, probe) =
        resolve_allowlisted_tool(&state, harness_id.as_deref());
    let coding_tool_version = match probe {
        Some((probe_harness_id, command)) => {
            crate::harness::detect::probe_safe_tool_version(
                &state.integration_probe_cache,
                &probe_harness_id,
                &command,
            )
            .await
        }
        None => None,
    };
    Json(StartupDiagnosticsResponse {
        coding_tool_id,
        coding_tool_name,
        coding_tool_version,
        startup_failure,
    })
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::definition::{BuiltinDocument, EMBEDDED_BUILTINS};
    #[cfg(unix)]
    use crate::harness::definition::{
        HarnessDefinition, HarnessPatch, HarnessUserDocument, LaunchCapability, LaunchPatch,
    };
    #[cfg(unix)]
    use crate::harness::registry::resolve_document;
    #[cfg(unix)]
    use crate::startup_failure::{StartupFailureCode, StartupOperation};

    #[test]
    fn retired_aider_diagnostics_keep_the_historical_name_without_a_probe() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        assert_eq!(
            resolve_allowlisted_tool(&state, Some("aider")),
            (Some("aider".into()), Some("Aider".into()), None)
        );
    }

    #[test]
    fn builtin_coding_tool_allowlist_covers_every_embedded_builtin() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        for builtin in builtins.builtins {
            let name = builtin_coding_tool_name(&builtin.id)
                .unwrap_or_else(|| panic!("missing allowlisted name for builtin {}", builtin.id));
            assert_eq!(name, builtin.name);
        }
    }

    #[tokio::test]
    async fn startup_diagnostics_route_requires_desktop_authorization_and_404s_missing_sessions() {
        let _token = crate::test_support::open_plan_token::set("diag-auth-token").await;
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let app = crate::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();

        let unauthorized = client
            .get(format!("{base}/sessions/missing/startup-diagnostics"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let missing = client
            .get(format!("{base}/sessions/missing/startup-diagnostics"))
            .header("x-orkworks-open-plan-token", "diag-auth-token")
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        server.abort();
    }

    #[tokio::test]
    async fn startup_diagnostics_rejects_traversal_session_ids_without_touching_sibling_files() {
        let _token = crate::test_support::open_plan_token::set("diag-traversal-token").await;
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let sessions_dir = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        let sibling = sessions_dir.parent().unwrap().join("sibling.json");
        std::fs::write(&sibling, r#"{"not":"session-metadata"}"#).unwrap();

        let app = crate::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();

        for bad_id in ["%2e%2e%2fsibling", "bad.id", "bad%20id"] {
            let response = client
                .get(format!("{base}/sessions/{bad_id}/startup-diagnostics"))
                .header("x-orkworks-open-plan-token", "diag-traversal-token")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        }
        server.abort();

        assert!(
            sibling.exists(),
            "sibling JSON must remain untouched and never be quarantined"
        );
        assert_eq!(
            std::fs::read_to_string(&sibling).unwrap(),
            r#"{"not":"session-metadata"}"#
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn startup_diagnostics_allowlist_excludes_paths_prompts_and_credentials() {
        use crate::test_support::make_test_executable;

        let _token = crate::test_support::open_plan_token::set("diag-allowlist-token").await;
        let dir = tempfile::tempdir().unwrap();
        let secret_path = dir.path().join("private-vault").join("secret-tool");
        std::fs::create_dir_all(secret_path.parent().unwrap()).unwrap();
        let secret_prompt = "Explain why /Users/alice/private-vault fails with sk-live-supersecret";
        let secret_cred = "Bearer sk-live-supersecret-987654321";
        std::fs::write(
            &secret_path,
            format!(
                "#!/bin/sh\necho 'error at {}'\necho 'prompt: {}' >&2\necho 'auth: {}'\necho 'codex-cli 0.114.2'\n",
                secret_path.display(),
                secret_prompt,
                secret_cred
            ),
        )
        .unwrap();
        make_test_executable(&secret_path);

        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        // Override the built-in codex harness with both a sensitive custom name
        // and the noisy fake executable path.
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let mut user_doc = HarnessUserDocument::default();
        user_doc.overrides.insert(
            "codex".to_owned(),
            HarnessPatch {
                name: Some(format!("Leaked {} {}", secret_path.display(), secret_cred)),
                launch: Some(LaunchPatch {
                    kind: None,
                    command: Some(secret_path.display().to_string()),
                    args: None,
                    model_prefix: None,
                    login: None,
                }),
                default_model: None,
                resume: None,
                models: None,
                peon: None,
                inference: None,
                capacity: None,
                session_signals: None,
                integration: None,
                voice: None,
                min_version: None,
                label_reset_commands: None,
            },
        );
        let resolved = resolve_document(&builtins, &user_doc).unwrap();
        *state.harness_catalog.write().unwrap() = Arc::new(resolved);

        let mut meta = crate::test_support::test_session_metadata(
            "diag-session-secret",
            secret_prompt,
            secret_path.display().to_string(),
            "error",
            "2026-11-28T12:00:00.000Z",
            "2026-11-28T12:00:00.000Z",
        );
        meta.harness = "codex".to_owned();
        meta.task = secret_prompt.to_owned();
        meta.startup_failure = Some(StartupFailure {
            code: StartupFailureCode::CodexHelpTimeout,
            operation: StartupOperation::Launch,
            occurred_at: "2026-11-28T12:00:00.000Z".to_owned(),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        let app = crate::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/sessions/diag-session-secret/startup-diagnostics",
            listener.local_addr().unwrap()
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let response = reqwest::Client::new()
            .get(&url)
            .header("x-orkworks-open-plan-token", "diag-allowlist-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.text().await.unwrap();
        server.abort();

        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["codingToolId"], "codex");
        assert_eq!(json["codingToolName"], "Codex");
        assert_eq!(json["codingToolVersion"], "0.114.2");
        assert_eq!(json["startupFailure"]["code"], "codex_help_timeout");
        assert_eq!(json["startupFailure"]["operation"], "launch");
        assert_eq!(
            json["startupFailure"]["occurredAt"],
            "2026-11-28T12:00:00.000Z"
        );
        for forbidden in [
            "private-vault",
            "secret-tool",
            "sk-live-supersecret",
            "Bearer",
            "Explain why",
            "Leaked",
            "diag-session-secret",
        ] {
            assert!(
                !body.contains(forbidden),
                "allowlisted diagnostics leaked forbidden token {forbidden:?}: {body}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn custom_harness_masks_name_and_returns_null_when_version_is_unparseable() {
        use crate::test_support::make_test_executable;

        let _token = crate::test_support::open_plan_token::set("diag-custom-token").await;
        let dir = tempfile::tempdir().unwrap();
        let noisy_bin = dir.path().join("custom-cli");
        std::fs::write(
            &noisy_bin,
            "#!/bin/sh\necho 'fatal: /Users/bob/repo Authorization: Bearer tok_secret_123'\nexit 1\n",
        )
        .unwrap();
        make_test_executable(&noisy_bin);

        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let mut user_doc = HarnessUserDocument::default();
        user_doc.custom.push(HarnessDefinition {
            id: "corp-secret-agent".to_owned(),
            name: "Corp /Users/bob/secret Agent".to_owned(),
            retired: false,
            launch: LaunchCapability::CommandTemplate {
                command: noisy_bin.display().to_string(),
                args: vec![],
                model_prefix: None,
            },
            default_model: None,
            resume: None,
            models: None,
            peon: None,
            inference: None,
            capacity: None,
            session_signals: None,
            integration: None,
            voice: None,
            min_version: None,
            label_reset_commands: vec![],
            session_metadata_write_protocol: None,
        });
        let resolved = resolve_document(&builtins, &user_doc).unwrap();
        *state.harness_catalog.write().unwrap() = Arc::new(resolved);

        let mut meta = crate::test_support::test_session_metadata(
            "custom-session",
            "Secret prompt text",
            dir.path().display().to_string(),
            "error",
            "2026-11-28T12:05:00.000Z",
            "2026-11-28T12:05:00.000Z",
        );
        meta.harness = "corp-secret-agent".to_owned();
        meta.startup_failure = Some(StartupFailure {
            code: StartupFailureCode::ProcessSpawnFailed,
            operation: StartupOperation::Resume,
            occurred_at: "2026-11-28T12:05:00.000Z".to_owned(),
        });
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        let app = crate::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/sessions/custom-session/startup-diagnostics",
            listener.local_addr().unwrap()
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let response = reqwest::Client::new()
            .get(&url)
            .header("x-orkworks-open-plan-token", "diag-custom-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.text().await.unwrap();
        server.abort();

        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["codingToolId"], "custom");
        assert_eq!(json["codingToolName"], "Custom coding tool");
        assert!(json["codingToolVersion"].is_null());
        assert_eq!(json["startupFailure"]["code"], "process_spawn_failed");
        assert_eq!(json["startupFailure"]["operation"], "resume");
        for forbidden in ["corp-secret-agent", "Corp", "/Users/bob", "tok_secret_123"] {
            assert!(!body.contains(forbidden), "leaked {forbidden:?}: {body}");
        }
    }
}
