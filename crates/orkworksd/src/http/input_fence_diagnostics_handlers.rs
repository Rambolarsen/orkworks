//! Authenticated read-only diagnostics for `AppState::projection_lock` wait and
//! hold timings (`#1222`).

use std::sync::Arc;

use axum::{
    extract::State,
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};

use crate::AppState;

pub(crate) async fn get_input_fence_diagnostics(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = super::session_handlers::authorize_plan_request(&headers) {
        return status.into_response();
    }
    Json(state.input_fence_metrics.snapshot()).into_response()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};
    use std::time::Duration;

    use axum::http::StatusCode;
    use serde_json::Value;

    use crate::http::api_auth::ApiAccess;
    use crate::input_fence_metrics::{FenceHolder, SLOW_THRESHOLD_US};

    #[tokio::test]
    async fn input_fence_diagnostics_requires_desktop_authorization() {
        let _token = crate::test_support::open_plan_token::set("fence-diag-desktop-token").await;
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let app = crate::build_router_with_access(
            state,
            ApiAccess::enforced("fence-diag-renderer-token".into()),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();

        let no_auth = client
            .get(format!("{base}/diagnostics/input-fence"))
            .send()
            .await
            .unwrap();
        assert_eq!(no_auth.status(), StatusCode::UNAUTHORIZED);

        let renderer_only = client
            .get(format!("{base}/diagnostics/input-fence"))
            .header("x-orkworks-renderer-token", "fence-diag-renderer-token")
            .send()
            .await
            .unwrap();
        assert_eq!(renderer_only.status(), StatusCode::UNAUTHORIZED);

        let wrong_desktop = client
            .get(format!("{base}/diagnostics/input-fence"))
            .header("x-orkworks-open-plan-token", "wrong-token")
            .send()
            .await
            .unwrap();
        assert_eq!(wrong_desktop.status(), StatusCode::UNAUTHORIZED);

        let authorized = client
            .get(format!("{base}/diagnostics/input-fence"))
            .header("x-orkworks-open-plan-token", "fence-diag-desktop-token")
            .send()
            .await
            .unwrap();
        assert_eq!(authorized.status(), StatusCode::OK);
        let body: Value = authorized.json().await.unwrap();
        assert_eq!(body["slowThresholdUs"], SLOW_THRESHOLD_US);
        assert_eq!(body["terminalInput"]["acquisitions"], 0);
        assert!(body["holders"].as_array().unwrap().len() == FenceHolder::COUNT);

        server.abort();
    }

    #[tokio::test]
    async fn input_fence_diagnostics_attributes_real_projection_and_terminal_input_waits() {
        let _token = crate::test_support::open_plan_token::set("fence-diag-attr-token").await;
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());

        // Exercise a real session projection refresh first.
        let listed = crate::session_projection::SessionProjection::new(state.clone())
            .list()
            .unwrap();
        assert!(listed.is_empty());

        // Simulate a slow `ProjectionSnapshot` hold while terminal input waits on the real fence.
        let entered = Arc::new(Barrier::new(2));
        let holder_state = state.clone();
        let holder_entered = entered.clone();
        let slow_holder = std::thread::spawn(move || {
            let _guard = holder_state.lock_projection_fence(FenceHolder::ProjectionSnapshot);
            holder_entered.wait();
            std::thread::sleep(Duration::from_millis(90));
        });

        entered.wait();
        let dummy_identity = crate::runtime::session_runtime::RuntimeIdentity {
            runtime_instance_id: "test-runtime".into(),
            run_generation: 1,
        };
        let _ = crate::runtime::terminal_runtime::with_current_runtime_input(
            &state,
            "nonexistent-session",
            &dummy_identity,
            || (),
        );
        slow_holder.join().unwrap();

        let app = crate::build_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();

        let response = client
            .get(format!("{base}/diagnostics/input-fence"))
            .header("x-orkworks-open-plan-token", "fence-diag-attr-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value = response.json().await.unwrap();

        assert_eq!(body["terminalInput"]["acquisitions"], 1);
        assert!(
            body["terminalInput"]["maxWaitUs"].as_u64().unwrap() >= SLOW_THRESHOLD_US,
            "expected terminalInput.maxWaitUs >= {SLOW_THRESHOLD_US}, got {}",
            body["terminalInput"]["maxWaitUs"]
        );
        assert_eq!(body["lastSlowWait"]["holder"], "terminal_input_prepare");
        assert_eq!(body["lastSlowWait"]["priorHolder"], "projection_snapshot");
        assert!(body["lastSlowWait"]["priorHoldUs"].as_u64().unwrap() >= SLOW_THRESHOLD_US);
        assert_eq!(body["lastSlowHold"]["holder"], "projection_snapshot");

        let holders = body["holders"].as_array().unwrap();
        let capture = holders
            .iter()
            .find(|h| h["holder"] == "projection_capture_capacity")
            .unwrap();
        let snapshot = holders
            .iter()
            .find(|h| h["holder"] == "projection_snapshot")
            .unwrap();
        let verify = holders
            .iter()
            .find(|h| h["holder"] == "projection_final_verify")
            .unwrap();
        assert!(capture["acquisitions"].as_u64().unwrap() >= 1);
        assert!(snapshot["acquisitions"].as_u64().unwrap() >= 2);
        assert!(verify["acquisitions"].as_u64().unwrap() >= 1);

        server.abort();
    }
}
