//! Desktop-main-only management of stored grants and reviewed Peon and
//! Taskmaster grant issuance. Live provider dispatch remains unintegrated.
use crate::{
    http::ErrorResponse,
    privacy_authority::{
        Error, PeonReviewToken, Purpose, RecoveryToken, Revision, Snapshot, Store,
        TaskmasterReviewToken,
    },
    AppState,
};
use axum::{
    body::Bytes,
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

fn update_provider(codex: bool, claude: bool) -> Result<Option<&'static str>, Error> {
    match (codex, claude) {
        (true, true) => Err(Error::Invalid),
        (true, false) => Ok(Some("codex")),
        (false, true) => Ok(Some("claude-code")),
        (false, false) => Ok(None),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PeonReviewRequest {
    #[serde(default, rename = "trustVerifiedCodexUpdates")]
    updates: bool,
    #[serde(default, rename = "trustVerifiedClaudeUpdates")]
    claude_updates: bool,
}

#[derive(Clone, Copy, Deserialize)]
enum TaskmasterReviewPurpose {
    #[serde(rename = "taskmaster_manual")]
    TaskmasterManual,
    #[serde(rename = "taskmaster_background")]
    TaskmasterBackground,
}

impl TaskmasterReviewPurpose {
    fn into_purpose(self) -> Purpose {
        match self {
            Self::TaskmasterManual => Purpose::TaskmasterManual,
            Self::TaskmasterBackground => Purpose::TaskmasterBackground,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TaskmasterReviewRequest {
    #[serde(default, rename = "trustVerifiedCodexUpdates")]
    updates: bool,
    #[serde(default, rename = "trustVerifiedClaudeUpdates")]
    claude_updates: bool,
    purpose: TaskmasterReviewPurpose,
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Request {
    ApprovePeon {
        #[serde(deserialize_with = "expected_revision")]
        expected_revision: Option<Revision>,
        review_token: PeonReviewToken,
    },
    ApproveTaskmasterManual {
        #[serde(deserialize_with = "expected_revision")]
        expected_revision: Option<Revision>,
        review_token: TaskmasterReviewToken,
    },
    ApproveTaskmasterBackground {
        #[serde(deserialize_with = "expected_revision")]
        expected_revision: Option<Revision>,
        review_token: TaskmasterReviewToken,
    },
    RevokeGrant {
        #[serde(deserialize_with = "expected_revision")]
        expected_revision: Option<Revision>,
        grant_revision: Revision,
    },
    RevokeAll {
        #[serde(deserialize_with = "expected_revision")]
        expected_revision: Option<Revision>,
    },
    // Fixed internal desktop preference mutation; no caller-supplied purpose.
    RevokePeon {
        #[serde(deserialize_with = "expected_revision")]
        expected_revision: Option<Revision>,
    },
    RecoverPending {
        pending_id: String,
    },
    RecoverCorrupt {
        recovery_token: RecoveryToken,
    },
}

// Null is the explicit revision of a never-published document. Omission is
// not an instruction to revoke an unreviewed document.
fn expected_revision<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Revision>, D::Error> {
    Option::deserialize(d)
}

pub(crate) async fn get_authority(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    if !super::api_auth::desktop_token_matches(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(store) = state.providers.privacy_authority() else {
        return failure(Error::Unavailable);
    };
    match tokio::task::spawn_blocking(move || inspect(&store)).await {
        Ok(Ok(view)) => view_response(view),
        Ok(Err(error)) => failure(error),
        Err(_) => failure(Error::Unavailable),
    }
}

/// Fixed-purpose inspection only. The desktop main process cannot supply a
/// workspace, route, model, prompt or disclosure limits to this endpoint.
pub(crate) async fn get_peon_disclosure(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    if !super::api_auth::desktop_token_matches(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match tokio::task::spawn_blocking(move || crate::privacy_authority::preview_peon(&state)).await
    {
        Ok(Ok(view)) => view_response(disclosure_fields(&headers, view)),
        Ok(Err(Error::Conflict)) => (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: "Peon route changed. Refresh the disclosure.".into(),
            }),
        )
            .into_response(),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorResponse {
                error: "Peon disclosure is unavailable for the current route.".into(),
            }),
        )
            .into_response(),
    }
}

/// Fixed-purpose read-only Taskmaster disclosure inspection. Callers cannot
/// supply workspace, purpose, route, model, context level, or exclusions.
pub(crate) async fn get_taskmaster_disclosure(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    if !super::api_auth::desktop_token_matches(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match tokio::task::spawn_blocking(move || crate::privacy_authority::preview_taskmaster(&state))
        .await
    {
        Ok(Ok(view)) => view_response(disclosure_fields(&headers, view)),
        Ok(Err(Error::Conflict)) => (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: "Taskmaster route changed. Refresh the disclosure.".into(),
            }),
        )
            .into_response(),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorResponse {
                error: "Taskmaster disclosure is unavailable for the current route.".into(),
            }),
        )
            .into_response(),
    }
}

/// Prepare a single-use Peon reviewed-disclosure challenge. Callers cannot
/// supply workspace, route, model, prompt, or disclosure limits.
pub(crate) async fn post_peon_disclosure_review(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !super::api_auth::desktop_token_matches(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let updates = if body.is_empty() {
        None
    } else {
        match crate::harness::definition::parse_strict_json::<PeonReviewRequest>(&body, 8 * 1024) {
            Ok(req) => match update_provider(req.updates, req.claude_updates) {
                Ok(choice) => choice,
                Err(err) => return failure(err),
            },
            Err(_) => return failure(Error::Invalid),
        }
    };
    match tokio::task::spawn_blocking(move || crate::privacy_authority::review_peon_policy(&state,updates))
        .await
    {
        Ok(Ok(view)) => view_response(disclosure_fields(&headers, view)),
        Ok(Err(Error::Conflict | Error::RecoveryRequired(_))) => (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: "Peon route or authority state changed or requires recovery. Refresh before retrying."
                    .into(),
            }),
        )
            .into_response(),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorResponse {
                error: "Peon disclosure review is unavailable for the current route.".into(),
            }),
        )
            .into_response(),
    }
}

/// Prepare a single-use Taskmaster reviewed-disclosure challenge for one
/// Taskmaster purpose (`taskmaster_manual` or `taskmaster_background`). Callers
/// cannot supply workspace, route, model, context level, exclusions, or limits.
pub(crate) async fn post_taskmaster_disclosure_review(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !super::api_auth::desktop_token_matches(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let request: TaskmasterReviewRequest =
        match crate::harness::definition::parse_strict_json(&body, 8 * 1024) {
            Ok(request) => request,
            Err(_) => return failure(Error::Invalid),
        };
    let purpose = request.purpose.into_purpose();
    match tokio::task::spawn_blocking(move || {
        crate::privacy_authority::review_taskmaster_policy(&state,purpose,update_provider(request.updates,request.claude_updates)?)
    })
    .await
    {
        Ok(Ok(view)) => view_response(disclosure_fields(&headers, view)),
        Ok(Err(Error::Conflict | Error::RecoveryRequired(_))) => (
            StatusCode::CONFLICT,
            Json(ErrorResponse {
                error: "Taskmaster route or authority state changed or requires recovery. Refresh before retrying."
                    .into(),
            }),
        )
            .into_response(),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorResponse {
                error: "Taskmaster disclosure review is unavailable for the current route.".into(),
            }),
        )
            .into_response(),
    }
}

pub(crate) async fn post_authority(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !super::api_auth::desktop_token_matches(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let request: Request = match crate::harness::definition::parse_strict_json(&body, 8 * 1024) {
        Ok(request) => request,
        Err(_) => return failure(Error::Invalid),
    };
    let Some(store) = state.providers.privacy_authority() else {
        return failure(Error::Unavailable);
    };
    let wake_peon = matches!(request, Request::ApprovePeon { .. });
    let wake_state = state.clone();
    match tokio::task::spawn_blocking(move || mutate(&state, &store, request)).await {
        Ok(Ok(view)) => {
            if wake_peon {
                wake_state.peon.clear_privacy_blocked_backoff();
            }
            view_response(view)
        }
        Ok(Err(error)) => failure(error),
        Err(_) => failure(Error::Unavailable),
    }
}

fn inspect(store: &Store) -> Result<Value, Error> {
    match store.inspect() {
        Ok(snapshot) => Ok(view(store, snapshot)),
        Err(Error::RecoveryRequired(id)) => Ok(json!({
            "dispatchIntegration": "active",
            "state": "recovery-required",
            "pendingId": id.to_string(),
        })),
        Err(Error::Invalid) => Ok(json!({
            "dispatchIntegration": "active",
            "state": "corrupt",
            "recoveryToken": store.inspect_corruption()?,
        })),
        Err(error) => Err(error),
    }
}

fn mutate(state: &AppState, store: &Store, request: Request) -> Result<Value, Error> {
    let snapshot = match request {
        Request::ApprovePeon {
            expected_revision,
            review_token,
        } => crate::privacy_authority::approve_peon_review(state, expected_revision, review_token),
        Request::ApproveTaskmasterManual {
            expected_revision,
            review_token,
        } => crate::privacy_authority::approve_taskmaster_review(
            state,
            Purpose::TaskmasterManual,
            expected_revision,
            review_token,
        ),
        Request::ApproveTaskmasterBackground {
            expected_revision,
            review_token,
        } => crate::privacy_authority::approve_taskmaster_review(
            state,
            Purpose::TaskmasterBackground,
            expected_revision,
            review_token,
        ),
        Request::RevokeGrant {
            expected_revision,
            grant_revision,
        } => store.revoke_grant(expected_revision, grant_revision),
        Request::RevokeAll { expected_revision } => store.revoke_all(expected_revision),
        Request::RevokePeon { expected_revision } => {
            store.revoke_purpose(expected_revision, Purpose::Peon)
        }
        Request::RecoverPending { pending_id } => {
            let id = Uuid::parse_str(&pending_id).map_err(|_| Error::Invalid)?;
            if id.to_string() != pending_id || id.get_version_num() != 4 {
                return Err(Error::Invalid);
            }
            store.recover_empty(id)
        }
        Request::RecoverCorrupt { recovery_token } => store.recover_corrupt(recovery_token),
    }?;
    Ok(view(store, snapshot))
}

fn view(store: &Store, snapshot: Snapshot) -> Value {
    let grants: Vec<_> = snapshot
        .grants
        .into_iter()
        .map(|grant| {
            let version = grant.verified_release_version();
            let binding = grant.binding;
            let mut view = json!({
                "grantRevision": grant.revision,
                "workspace": binding.workspace.canonical_path(),
                "purpose": binding.purpose,
                "provider": binding.provider,
                "model": binding.model,
                "endpoint": binding.endpoint,
                "execution": binding.execution,
                "context": binding.context,
                "exclusions": binding.exclusions,
                "disclosureVersion": binding.disclosure_version,
            });
            if let Some(version) = version {
                view[if binding.provider == "claude-code" {
                    "verifiedClaudeVersion"
                } else {
                    "verifiedCodexVersion"
                }] = version.into();
            }
            view
        })
        .collect();
    json!({
        "dispatchIntegration": "active",
        "state": "stored",
        "revision": snapshot.revision,
        "locallyDenied": store.locally_denied(),
        "grants": grants,
    })
}

// Older desktops validate Taskmaster previews and reviews against a closed set of keys.
fn disclosure_fields(headers: &HeaderMap, mut view: Value) -> Value {
    if !headers
        .get("x-orkworks-claude-policy")
        .is_some_and(|v| v == "1")
    {
        if let Some(fields) = view.as_object_mut() {
            for key in [
                "authorization",
                "manualAuthorization",
                "backgroundAuthorization",
            ] {
                if fields.get(key).and_then(Value::as_str) == Some("verification_failed") {
                    fields.insert(key.into(), json!("unavailable"));
                }
            }
            for key in [
                "canTrustClaudeUpdates",
                "claudePolicy",
                "manualClaudePolicy",
                "backgroundClaudePolicy",
            ] {
                fields.remove(key);
            }
        }
    }
    if !headers
        .get("x-orkworks-codex-policy")
        .is_some_and(|v| v == "1")
    {
        if let Some(fields) = view.as_object_mut() {
            for key in ["codexPolicy", "manualCodexPolicy", "backgroundCodexPolicy"] {
                fields.remove(key);
            }
        }
    }
    view
}

#[test]
fn claude_review_offer_requires_client_support() {
    let mut headers = HeaderMap::new();
    let view = json!({"reviewToken":"test","canTrustClaudeUpdates":true});
    assert_eq!(
        disclosure_fields(&headers, view.clone()),
        json!({"reviewToken":"test"})
    );
    headers.insert("x-orkworks-claude-policy", "1".parse().unwrap());
    assert_eq!(disclosure_fields(&headers, view.clone()), view);
}

#[test]
fn saved_policy_is_opt_in_for_private_preview_clients() {
    let mut headers = HeaderMap::new();
    let view = serde_json::json!({"manualAuthorization":"authorized", "manualCodexPolicy":"verified", "backgroundCodexPolicy":"exact"});
    assert_eq!(
        disclosure_fields(&headers, view.clone()),
        serde_json::json!({"manualAuthorization":"authorized"})
    );
    headers.insert("x-orkworks-codex-policy", "1".parse().unwrap());
    assert_eq!(disclosure_fields(&headers, view.clone()), view);
}

fn view_response(view: Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(view)).into_response()
}

fn failure(error: Error) -> Response {
    let (status, message) = match error {
        Error::Conflict | Error::RecoveryRequired(_) => (
            StatusCode::CONFLICT,
            "Authority state changed or requires recovery. Inspect it again before retrying.",
        ),
        Error::Invalid | Error::Limit => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Invalid authority management request.",
        ),
        Error::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Authority state or durable publication is unavailable.",
        ),
    };
    (
        status,
        Json(ErrorResponse {
            error: message.into(),
        }),
    )
        .into_response()
}

#[test]
fn claude_preview_negotiation_and_conflicting_requests() {
    assert!(update_provider(true, true).is_err());
    assert_eq!(update_provider(false, true).unwrap(), Some("claude-code"));
    let view = json!({"manualAuthorization":"verification_failed","backgroundClaudePolicy":"verified","backgroundAuthorization":"authorized"});
    let mut headers = HeaderMap::new();
    assert_eq!(
        disclosure_fields(&headers, view.clone()),
        json!({"manualAuthorization":"unavailable","backgroundAuthorization":"authorized"})
    );
    headers.insert("x-orkworks-claude-policy", "1".parse().unwrap());
    assert_eq!(disclosure_fields(&headers, view.clone()), view);
}
