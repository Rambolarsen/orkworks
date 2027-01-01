use crate::http::ErrorResponse;
use crate::providers;
use crate::AppState;
use axum::extract::{rejection::JsonRejection, State};
use axum::response::IntoResponse;
use std::sync::Arc;

pub(crate) async fn get_providers(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    axum::Json(state.providers.get_providers_response())
}

pub(crate) async fn set_provider_settings(
    State(state): State<Arc<AppState>>,
    axum::Json(payload): axum::Json<providers::ProviderSettingsPayload>,
) -> impl IntoResponse {
    let providers = state.providers.clone();
    let status = tokio::task::spawn_blocking(move || providers.apply_settings(payload))
        .await
        .unwrap_or_else(|_| providers::ProviderApplyStatus {
            applied_revision: None,
            applied_at: None,
            last_apply_error: Some("Provider settings apply unavailable".into()),
        });
    if status.last_apply_error.is_none() {
        state.peon.clear_privacy_blocked_backoff();
    }
    axum::Json(status)
}

pub(crate) async fn verify_ollama_settings(
    State(state): State<Arc<AppState>>,
    axum::Json(payload): axum::Json<providers::OllamaVerifyRequest>,
) -> impl IntoResponse {
    let normalized = match providers::normalize_ollama_base_url(&payload.base_url) {
        Ok(value) => value,
        Err(error) => {
            return (
                axum::http::StatusCode::BAD_REQUEST,
                axum::Json(ErrorResponse { error }),
            )
                .into_response();
        }
    };

    let providers = state.providers.clone();
    match tokio::task::spawn_blocking(move || providers.verify_ollama(&normalized)).await {
        Ok(result) => axum::Json(result).into_response(),
        Err(_) => (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(ErrorResponse {
                error: "internal error".into(),
            }),
        )
            .into_response(),
    }
}

pub(crate) async fn discover_provider_models(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(provider_id): axum::extract::Path<String>,
    payload: Result<axum::Json<providers::OllamaVerifyRequest>, JsonRejection>,
) -> axum::response::Response {
    let base_url = match payload {
        Ok(axum::Json(payload)) => Some(payload.base_url),
        Err(_) => None,
    };
    let catalog_harness = state
        .harness_catalog
        .read()
        .expect("harness catalog lock poisoned")
        .get(&provider_id)
        .cloned();
    if let Some(harness) = catalog_harness
        .as_ref()
        .filter(|harness| harness.definition.peon.is_none())
    {
        if let Some(models) = harness.session_model_catalog() {
            let options = if provider_id == "antigravity" {
                let executable = harness.build_launch("/", None).program;
                let fallback_on_join_error = models.clone();
                tokio::task::spawn_blocking(move || {
                    providers::discover_antigravity_session_models(&executable)
                        .unwrap_or_else(|_| providers::antigravity_fallback_model_options(models))
                })
                .await
                .unwrap_or_else(|_| {
                    providers::antigravity_fallback_model_options(fallback_on_join_error)
                })
            } else {
                providers::simple_model_options(models)
            };
            return axum::Json(serde_json::json!({
                "models": options.iter().map(|option| &option.id).collect::<Vec<_>>(),
                "modelOptions": options,
            }))
            .into_response();
        }
    }
    let codex_executable = if provider_id == "codex" {
        catalog_harness.map(|harness| harness.build_launch("/", None).program)
    } else {
        None
    };
    let provider_manager = state.providers.clone();
    match tokio::task::spawn_blocking(move || {
        if let Some(executable) = codex_executable {
            return provider_manager
                .discover_codex_session_models(&executable)
                .map_err(|message| providers::ProviderOperationError {
                    code: providers::ProviderOperationErrorCode::ProviderFailure,
                    message,
                });
        }
        provider_manager.discover_provider_model_options(&provider_id, base_url.as_deref())
    })
    .await
    {
        Ok(Ok(options)) => axum::Json(serde_json::json!({
            "models": options.iter().map(|option| &option.id).collect::<Vec<_>>(),
            "modelOptions": options,
        }))
        .into_response(),
        Ok(Err(error)) => provider_error_response(error),
        Err(_) => provider_error_response(providers::ProviderOperationError {
            code: providers::ProviderOperationErrorCode::ProviderFailure,
            message: "model discovery task failed".into(),
        }),
    }
}

fn provider_error_response(error: providers::ProviderOperationError) -> axum::response::Response {
    let status = match error.code {
        providers::ProviderOperationErrorCode::Malformed
        | providers::ProviderOperationErrorCode::UnknownProvider => {
            axum::http::StatusCode::BAD_REQUEST
        }
        providers::ProviderOperationErrorCode::Unauthorized => axum::http::StatusCode::UNAUTHORIZED,
        providers::ProviderOperationErrorCode::Timeout => axum::http::StatusCode::GATEWAY_TIMEOUT,
        providers::ProviderOperationErrorCode::StaleGeneration
        | providers::ProviderOperationErrorCode::VerificationRequired => {
            axum::http::StatusCode::CONFLICT
        }
        providers::ProviderOperationErrorCode::UnsupportedCapability => {
            axum::http::StatusCode::UNPROCESSABLE_ENTITY
        }
        providers::ProviderOperationErrorCode::PrivacyRevocationRequired => {
            axum::http::StatusCode::SERVICE_UNAVAILABLE
        }
        providers::ProviderOperationErrorCode::ProviderFailure
        | providers::ProviderOperationErrorCode::ModelFailure => {
            axum::http::StatusCode::BAD_GATEWAY
        }
    };
    (
        status,
        axum::Json(providers::ProviderOperationErrorResponse { error }),
    )
        .into_response()
}

/// Stale-generation rejections tell the desktop client which generation the
/// sidecar is actually on so it can resync its local counter and retry
/// instead of staying permanently locked out.
fn stale_generation_response(
    error: providers::ProviderOperationError,
    current_generation: u64,
) -> axum::response::Response {
    let body = serde_json::json!({
        "error": error,
        "currentGeneration": current_generation,
    });
    (axum::http::StatusCode::CONFLICT, axum::Json(body)).into_response()
}

fn provider_operation_error_response(
    error: providers::ProviderOperationError,
    current_generation: u64,
) -> axum::response::Response {
    if error.code == providers::ProviderOperationErrorCode::StaleGeneration {
        stale_generation_response(error, current_generation)
    } else {
        provider_error_response(error)
    }
}

pub(crate) async fn verify_peon_provider(
    State(state): State<Arc<AppState>>,
    payload: Result<axum::Json<providers::PeonProviderVerifyRequest>, JsonRejection>,
) -> axum::response::Response {
    let payload = match payload {
        Ok(axum::Json(payload)) => payload,
        Err(rejection) => {
            return provider_error_response(providers::ProviderOperationError {
                code: providers::ProviderOperationErrorCode::Malformed,
                message: rejection.body_text(),
            });
        }
    };
    let provider_manager = state.providers.clone();
    match tokio::task::spawn_blocking(move || provider_manager.verify_provider(payload)).await {
        Ok(Ok(response)) => axum::Json(response).into_response(),
        Ok(Err(error)) => {
            provider_operation_error_response(error, state.providers.latest_generation())
        }
        Err(_) => provider_error_response(providers::ProviderOperationError {
            code: providers::ProviderOperationErrorCode::ProviderFailure,
            message: "provider verification task failed".into(),
        }),
    }
}

pub(crate) async fn test_and_apply_peon_provider(
    State(state): State<Arc<AppState>>,
    payload: Result<axum::Json<providers::PeonTestAndApplyRequest>, JsonRejection>,
) -> axum::response::Response {
    let payload = match payload {
        Ok(axum::Json(payload)) => payload,
        Err(rejection) => {
            return provider_error_response(providers::ProviderOperationError {
                code: providers::ProviderOperationErrorCode::Malformed,
                message: rejection.body_text(),
            });
        }
    };
    let provider_manager = state.providers.clone();
    match tokio::task::spawn_blocking(move || provider_manager.test_and_apply(payload)).await {
        Ok(Ok(response)) => {
            state.peon.clear_privacy_blocked_backoff();
            axum::Json(response).into_response()
        }
        Ok(Err(error)) => {
            provider_operation_error_response(error, state.providers.latest_generation())
        }
        Err(_) => provider_error_response(providers::ProviderOperationError {
            code: providers::ProviderOperationErrorCode::ProviderFailure,
            message: "provider Apply task failed".into(),
        }),
    }
}

pub(crate) async fn get_applied_peon_provider(
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    axum::Json(state.providers.get_applied())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use axum::response::IntoResponse;

    #[tokio::test]
    async fn verify_ollama_returns_bad_request_for_invalid_url() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = verify_ollama_settings(
            State(state),
            axum::Json(providers::OllamaVerifyRequest {
                base_url: "http://127.0.0.1:11434/api".into(),
            }),
        )
        .await
        .into_response();

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn stale_verify_response_includes_current_generation() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let request = |generation: u64| {
            axum::Json(providers::PeonProviderVerifyRequest {
                provider: "opencode".into(),
                generation,
                ollama_base_url: None,
            })
        };
        let _ = verify_peon_provider(State(state.clone()), Ok(request(5)))
            .await
            .into_response();
        let stale = verify_peon_provider(State(state.clone()), Ok(request(4)))
            .await
            .into_response();

        assert_eq!(stale.status(), axum::http::StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(stale.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["error"]["code"], serde_json::json!("stale_generation"));
        assert_eq!(body["currentGeneration"], serde_json::json!(5));
    }

    #[test]
    fn staged_provider_errors_have_structured_code_and_message() {
        let response = provider_error_response(providers::ProviderOperationError {
            code: providers::ProviderOperationErrorCode::Timeout,
            message: "provider request timed out".into(),
        });

        assert_eq!(response.status(), axum::http::StatusCode::GATEWAY_TIMEOUT);
        assert_eq!(
            response
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .unwrap(),
            "application/json"
        );
    }

    #[tokio::test]
    async fn discover_provider_models_serves_antigravity_static_session_catalog() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let missing_bin = dir.path().join("missing-agy-binary");
        {
            let mut catalog = state.harness_catalog.write().unwrap();
            let mut user_doc = crate::harness::definition::HarnessUserDocument::default();
            user_doc.overrides.insert(
                "antigravity".into(),
                crate::harness::definition::HarnessPatch {
                    launch: Some(crate::harness::definition::LaunchPatch {
                        command: Some(missing_bin.to_string_lossy().into_owned()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            );
            let builtins = crate::harness::definition::BuiltinDocument::parse(
                crate::harness::definition::EMBEDDED_BUILTINS,
            )
            .unwrap();
            *catalog =
                Arc::new(crate::harness::registry::resolve_document(&builtins, &user_doc).unwrap());
        }
        let response = discover_provider_models(
            State(state),
            axum::extract::Path("antigravity".into()),
            Err(JsonRejection::MissingJsonContentType(Default::default())),
        )
        .await;

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let models = body["models"].as_array().expect("models array");
        let options = body["modelOptions"].as_array().expect("modelOptions array");
        assert!(!models.is_empty());
        assert_eq!(models.len(), options.len());
        assert_eq!(models[0], options[0]["id"]);
        assert!(models.iter().any(|model| model == "gemini-4-neon-high"));
        assert!(models.iter().any(|model| model == "gemini-helium-high"));
        assert!(options.iter().any(|option| {
            option["id"] == "gemini-pro-orchestrator-neon"
                && option["displayName"] == "Orchestrator (Neon)"
        }));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn discover_provider_models_uses_live_antigravity_executable_override() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let fake_agy = dir.path().join("custom-agy");
        std::fs::write(
            &fake_agy,
            "#!/bin/sh\n\
if [ \"$1\" = \"models\" ]; then\n\
  printf 'gemini-helium-high            Gemini Helium (High)\\n'\n\
  printf 'gemini-pro-orchestrator-neon  Orchestrator (Neon)\\n'\n\
  printf 'gemini-pro-orchestrator       Orchestrator (Carbon)\\n'\n\
  exit 0\n\
fi\n\
exit 1\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&fake_agy).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake_agy, perms).unwrap();

        let state = test_app_state_with_workspace(dir.path());
        {
            let mut catalog = state.harness_catalog.write().unwrap();
            let mut user_doc = crate::harness::definition::HarnessUserDocument::default();
            user_doc.overrides.insert(
                "antigravity".into(),
                crate::harness::definition::HarnessPatch {
                    launch: Some(crate::harness::definition::LaunchPatch {
                        command: Some(fake_agy.to_string_lossy().into_owned()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            );
            let builtins = crate::harness::definition::BuiltinDocument::parse(
                crate::harness::definition::EMBEDDED_BUILTINS,
            )
            .unwrap();
            *catalog =
                Arc::new(crate::harness::registry::resolve_document(&builtins, &user_doc).unwrap());
        }

        let response = discover_provider_models(
            State(state),
            axum::extract::Path("antigravity".into()),
            Err(JsonRejection::MissingJsonContentType(Default::default())),
        )
        .await;

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body["models"],
            serde_json::json!([
                "gemini-helium-high",
                "gemini-pro-orchestrator-neon",
                "gemini-pro-orchestrator"
            ])
        );
        assert_eq!(
            body["modelOptions"][0]["displayName"],
            "Gemini Helium (High)"
        );
        assert_eq!(
            body["modelOptions"][1]["displayName"],
            "Orchestrator (Neon)"
        );
        assert_eq!(
            body["modelOptions"][2]["displayName"],
            "Orchestrator (Carbon)"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn discover_provider_models_respects_antigravity_models_null_override() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("should-not-run");
        let fake_agy = dir.path().join("probe-agy");
        std::fs::write(
            &fake_agy,
            format!("#!/bin/sh\ntouch '{}'\nexit 0\n", marker.display()),
        )
        .unwrap();
        let mut perms = std::fs::metadata(&fake_agy).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake_agy, perms).unwrap();

        let state = test_app_state_with_workspace(dir.path());
        {
            let mut catalog = state.harness_catalog.write().unwrap();
            let mut user_doc = crate::harness::definition::HarnessUserDocument::default();
            user_doc.overrides.insert(
                "antigravity".into(),
                crate::harness::definition::HarnessPatch {
                    launch: Some(crate::harness::definition::LaunchPatch {
                        command: Some(fake_agy.to_string_lossy().into_owned()),
                        ..Default::default()
                    }),
                    models: Some(None),
                    ..Default::default()
                },
            );
            let builtins = crate::harness::definition::BuiltinDocument::parse(
                crate::harness::definition::EMBEDDED_BUILTINS,
            )
            .unwrap();
            *catalog =
                Arc::new(crate::harness::registry::resolve_document(&builtins, &user_doc).unwrap());
        }

        let response = discover_provider_models(
            State(state),
            axum::extract::Path("antigravity".into()),
            Err(JsonRejection::MissingJsonContentType(Default::default())),
        )
        .await;

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        assert!(
            !marker.exists(),
            "models: null override must not execute live Antigravity discovery"
        );
    }

    #[tokio::test]
    async fn discover_provider_models_rejects_unknown_non_harness_provider() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let response = discover_provider_models(
            State(state),
            axum::extract::Path("nonexistent-provider".into()),
            Err(JsonRejection::MissingJsonContentType(Default::default())),
        )
        .await;

        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
    }
}
