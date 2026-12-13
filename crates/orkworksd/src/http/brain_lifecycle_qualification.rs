//! Unpublished, opt-in Windows package qualification endpoints.
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use tokio::net::TcpListener;
use tokio::sync::watch;

use crate::AppState;

const DRAIN_TIMEOUT: Duration = Duration::from_millis(1500);
const POLL: Duration = Duration::from_millis(10);
static SHUTDOWN: OnceLock<watch::Sender<bool>> = OnceLock::new();

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/qualification/brain/start", post(start))
        .route("/lifecycle/shutdown", post(shutdown))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StartOptions {
    #[serde(default)]
    hold_job_query: bool,
    #[serde(default)]
    supervise_forced_stop: bool,
}

async fn start(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(options): Query<StartOptions>,
) -> Response {
    if !super::api_auth::desktop_token_matches(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match crate::taskmaster::brain_analysis::start_packaged_fixture(
        state,
        options.hold_job_query,
        options.supervise_forced_stop,
    )
    .await
    {
        Ok(fixture) => Json(fixture).into_response(),
        Err(error) => {
            tracing::warn!(%error, "failed to start packaged Brain witness");
            (StatusCode::CONFLICT, error.to_string()).into_response()
        }
    }
}

async fn shutdown(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if !super::api_auth::desktop_token_matches(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(exit) = SHUTDOWN.get() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };

    let outcome = tokio::time::timeout(DRAIN_TIMEOUT, async {
        loop {
            if state.brain_analysis.poll_lifecycle_shutdown()? {
                return std::io::Result::Ok(());
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await;
    match outcome {
        Ok(Ok(())) => {
            // The desktop also observes settlement on the exact spawned
            // child's stream. A loopback response cannot establish identity
            // by itself after a listener's port has been released.
            println!("ORKWORKSD_SETTLED=1");
            exit.send_replace(true);
            Json(serde_json::json!({"settled": true})).into_response()
        }
        Ok(Err(error)) => {
            tracing::warn!(%error, "packaged Brain shutdown could not settle");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
        Err(_) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({"settled": false, "reason": "cleanup_timeout"})),
        )
            .into_response(),
    }
}

pub(crate) async fn serve(listener: TcpListener, app: Router) {
    let (exit, mut closing) = watch::channel(false);
    SHUTDOWN
        .set(exit)
        .expect("initialize qualification shutdown only once");
    let mut grace = closing.clone();
    let server = async {
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = closing.wait_for(|closed| *closed).await;
            })
            .await
            .expect("serve the packaged lifecycle qualification");
    };
    // Axum can flush the acknowledgement while closing the listener. An
    // idle client must not retain a settled qualification sidecar forever.
    tokio::select! {
        _ = server => {}
        _ = async {
            let _ = grace.wait_for(|closed| *closed).await;
            tokio::time::sleep(Duration::from_millis(500)).await;
        } => {}
        _ = crate::sidecar_shutdown_signal() => {}
    }
}
