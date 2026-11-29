//! Electron-authorized, selected-workspace improvement transport.
use super::advice_protocol::View;
use super::{parse_bounded_json, BoundedJsonError};
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::sync::Arc;

pub(crate) const MAX_IMPROVEMENT_BODY_BYTES: usize = 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CancelRequest {
    run_id: String,
}

fn authorize(headers: &HeaderMap) -> Result<(), StatusCode> {
    super::taskmaster_settings_handlers::authorize_taskmaster_request(headers)
}

pub(crate) async fn status(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = authorize(&headers) {
        return status.into_response();
    }
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    let runtime = super::taskmaster_settings_handlers::runtime_for(&state);
    view.json(crate::taskmaster::improvement::runtime::status(
        &state,
        runtime.root_path().to_path_buf(),
    ))
}

pub(crate) async fn start(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(status) = authorize(&headers) {
        return status.into_response();
    }
    if !body.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    let runtime = super::taskmaster_settings_handlers::runtime_for(&state);
    if let Err(response) = view.require_v3() {
        return response;
    }
    view.json(crate::taskmaster::improvement::runtime::schedule(
        state,
        runtime.root_path().to_path_buf(),
    ))
}

pub(crate) async fn cancel(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(status) = authorize(&headers) {
        return status.into_response();
    }
    let request: CancelRequest = match parse_bounded_json(&body, MAX_IMPROVEMENT_BODY_BYTES) {
        Ok(request) => request,
        Err(BoundedJsonError::TooLarge) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(BoundedJsonError::InvalidJson) => return StatusCode::BAD_REQUEST.into_response(),
    };
    if request.run_id.is_empty()
        || request.run_id.len() > 128
        || !request
            .run_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let view = match View::parse(&headers) {
        Ok(view) => view,
        Err(response) => return response,
    };
    if let Err(response) = view.require_v3() {
        return response;
    }
    view.json(crate::taskmaster::improvement::runtime::cancel(
        &state,
        &request.run_id,
    ))
}

#[cfg(test)]
#[path = "improvement_handlers_tests.rs"]
mod tests;
