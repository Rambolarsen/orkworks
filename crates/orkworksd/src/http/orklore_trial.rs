//! The desktop owns the response. Closing it drops the lease, including on cancellation.
use crate::{taskmaster::orklore_trial::Counts, AppState};
use axum::{
    body::Body,
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use std::sync::Arc;

pub(crate) async fn start(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if !super::api_auth::desktop_token_matches(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(lease) = state
        .workspace
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref()?.recommendation_store.trial.start())
    else {
        return StatusCode::CONFLICT.into_response();
    };

    let stream = futures_util::stream::unfold(
        (lease, true, state),
        |(mut lease, first, state)| async move {
            let counts = if first {
                Counts::default()
            } else {
                lease.next().await?
            };
            if !lease.matches(
                &state
                    .workspace
                    .lock()
                    .ok()?
                    .as_ref()?
                    .recommendation_store
                    .trial,
            ) {
                return None;
            }
            let mut bytes = serde_json::to_vec(&counts).ok()?;
            bytes.push(b'\n');
            Some((
                Ok::<_, std::convert::Infallible>(bytes),
                (lease, false, state),
            ))
        },
    );
    (
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(stream),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use futures_util::StreamExt;
    use tower::ServiceExt;

    #[tokio::test]
    async fn only_desktop_can_hold_one_trial_and_disconnect_releases_it() {
        let _token = crate::test_support::open_plan_token::set("test-trial").await;
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let router = crate::build_router_with_access(
            state.clone(),
            crate::http::api_auth::ApiAccess::enforced("renderer".into()),
        );
        let request = |desktop| {
            let mut req = Request::post("/orklore/session-trial")
                .header("x-orkworks-renderer-token", "renderer");
            if desktop {
                req = req.header("x-orkworks-open-plan-token", "test-trial");
            }
            router.clone().oneshot(req.body(Body::empty()).unwrap())
        };
        assert_eq!(
            request(false).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
        let response = request(true).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let mut stream = response.into_body().into_data_stream();
        assert_eq!(stream.next().await.unwrap().unwrap(), "{\"completed\":0,\"passed\":0,\"failed\":0,\"notRun\":0,\"missing\":0,\"reviewed\":0,\"findings\":0}\n");
        assert_eq!(request(true).await.unwrap().status(), StatusCode::CONFLICT);
        drop(stream);
        let response = request(true).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let other = tempfile::tempdir().unwrap();
        crate::test_support::swap_workspace(&state, other.path());
        assert!(response
            .into_body()
            .into_data_stream()
            .next()
            .await
            .is_none());
    }
}
