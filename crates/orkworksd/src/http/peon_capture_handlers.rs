//! Narrow desktop-main-only one-shot capture controls. No filesystem export.
use crate::{
    peon_evaluation_capture::{access, CaptureId, Error, Status, Unavailable},
    AppState,
};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Request {
    Reserve {},
    Arm {
        capture_id: CaptureId,
    },
    Renew {
        capture_id: CaptureId,
        lease_sequence: u64,
    },
    Status {
        capture_id: CaptureId,
    },
    Preview {
        capture_id: CaptureId,
    },
    ConsumeForExport {
        capture_id: CaptureId,
    },
    Revoke {
        capture_id: CaptureId,
    },
}

fn content_free_error(error: Error) -> Response {
    let code = match error {
        Error::Busy | Error::NotCurrent => StatusCode::CONFLICT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    code.into_response()
}

fn view(id: CaptureId, status: Status) -> Response {
    let (state, reason) = match status {
        Status::Reserved => ("reserved", None),
        Status::Armed => ("armed", None),
        Status::Claimed => ("claimed", None),
        Status::Ready => ("ready", None),
        Status::Unavailable(reason) => (
            "unavailable",
            Some(match reason {
                Unavailable::Expired => "expired",
                Unavailable::DispatchUnavailable => "dispatchUnavailable",
                Unavailable::Sensitive => "sensitive",
                Unavailable::TooLarge => "tooLarge",
                Unavailable::InvalidProof => "invalidProof",
            }),
        ),
    };
    Json(json!({"captureId": id, "state": state, "reason": reason})).into_response()
}

fn packet(bytes: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], bytes).into_response()
}

pub(crate) async fn capture_control(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !super::api_auth::desktop_token_matches(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let request: Request = match crate::harness::definition::parse_strict_json(&body, 2048) {
        Ok(request) => request,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let response = tokio::task::spawn_blocking(move || {
        let result = match request {
            Request::Reserve {} => {
                access::reserve(&state, &session_id).map(|id| view(id, Status::Reserved))
            }
            Request::Arm { capture_id } => access::arm(&state, &session_id, capture_id)
                .map(|()| view(capture_id, Status::Armed)),
            Request::Renew {
                capture_id,
                lease_sequence,
            } => access::renew(&state, &session_id, capture_id, lease_sequence)
                .map(|()| StatusCode::NO_CONTENT.into_response()),
            Request::Status { capture_id } => access::status(&state, &session_id, capture_id)
                .map(|status| view(capture_id, status)),
            Request::Preview { capture_id } => {
                access::preview(&state, &session_id, capture_id).map(packet)
            }
            Request::ConsumeForExport { capture_id } => {
                access::consume_for_export(&state, &session_id, capture_id).map(packet)
            }
            Request::Revoke { capture_id } => access::revoke(&state, &session_id, capture_id)
                .map(|()| StatusCode::NO_CONTENT.into_response()),
        };
        result.unwrap_or_else(content_free_error)
    })
    .await;
    let mut response = response.unwrap_or_else(|_| StatusCode::SERVICE_UNAVAILABLE.into_response());
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}
