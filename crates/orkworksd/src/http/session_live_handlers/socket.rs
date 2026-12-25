//! The protocol-2 update stream of a workspace that keeps its sessions in SQLite.
//! Each encoded batch belongs to the instance that captured it. A client
//! switching workspace must retire the old instance before consuming the
//! replacement, including frames already buffered by the network.
use super::{updates::SESSION_READ_PROTOCOL, SessionUpdateSource, SessionWrites, StoreError};
use crate::{
    http::{
        api_auth::{request_origin_allowed, WEBSOCKET_PROTOCOL},
        session_read_protocol::parse_v2_subscription_query,
    },
    session_store::LIVE_RESPONSE_MAX_BYTES,
};
use axum::{
    extract::{
        ws::{rejection::WebSocketUpgradeRejection, Message, WebSocket},
        WebSocketUpgrade,
    },
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    Extension,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;

const READ_INTERVAL: Duration = Duration::from_secs(1);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_WRITE_BUFFER_BYTES: usize = LIVE_RESPONSE_MAX_BYTES + 4096;

// Tungstenite keeps its write buffer allocation for the socket's lifetime.
// One shared route owner admits the renderer and an overlapping reconnect,
// and reserves a slot until each socket and its buffers have been dropped.
#[derive(Clone)]
pub(crate) struct SessionSocket {
    owner: Arc<SessionWrites>,
    slots: Arc<Semaphore>,
}

impl SessionSocket {
    pub(crate) fn sharing(owner: Arc<SessionWrites>, slots: Arc<Semaphore>) -> Self {
        Self { owner, slots }
    }
    #[cfg(test)]
    pub(crate) fn new(owner: Arc<SessionWrites>) -> Self {
        Self::sharing(owner, Arc::new(Semaphore::new(2)))
    }
}

/// Used behind the renderer access middleware, like the production stream.
pub(crate) async fn subscribe_v2(
    access: Option<Extension<SessionSocket>>,
    headers: HeaderMap,
    uri: Uri,
    socket: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    if !request_origin_allowed(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let subscription = match parse_v2_subscription_query(&uri) {
        Ok(subscription) => subscription,
        Err(error) => return error.into_response(),
    };
    let socket = match socket {
        Ok(socket) => socket,
        Err(rejection) => return rejection.into_response(),
    };
    let Some(Extension(SessionSocket { owner, slots })) = access else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    if let Err(error) = owner
        .validate_live_subscription(&subscription.workspace)
        .await
    {
        return match error {
            StoreError::Conflict => StatusCode::CONFLICT,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        }
        .into_response();
    }

    let Ok(slot) = slots.try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    socket
        .protocols([WEBSOCKET_PROTOCOL])
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_WRITE_BUFFER_BYTES)
        .max_frame_size(4096)
        .max_message_size(4096)
        .on_upgrade(move |socket| async move {
            let _slot = slot;
            run(socket, owner).await;
        })
}

async fn send(socket: &mut WebSocket, text: String) -> bool {
    matches!(
        tokio::time::timeout(IO_TIMEOUT, socket.send(Message::Text(text))).await,
        Ok(Ok(()))
    )
}

async fn run(mut socket: WebSocket, owner: Arc<SessionWrites>) {
    let mut source = SessionUpdateSource::new(owner.clone());
    // Reconcile the indexed live set and the single history generation at a
    // bounded cadence. Several durable changes can settle between ticks.
    let mut ticks = tokio::time::interval(READ_INTERVAL);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = ticks.tick() => match tokio::time::timeout(IO_TIMEOUT, source.next()).await {
                Ok(Ok(Some(frame))) => {
                    let Ok((text, _reservation)) = frame.into_text() else { break };
                    if !send(&mut socket, text).await {
                        // The client reconnects and receives a fresh snapshot.
                        return;
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(_)) | Err(_) => {
                    let unavailable = serde_json::json!({
                        "type": "unavailable",
                        "version": SESSION_READ_PROTOCOL,
                    });
                    let _ = send(&mut socket, unavailable.to_string()).await;
                    break;
                }
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) if text == "refresh" => {
                    // Multiple refresh requests before the next tick coalesce.
                    source = SessionUpdateSource::new(owner.clone());
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => break,
            },
        }
    }
    let _ = tokio::time::timeout(IO_TIMEOUT, socket.close()).await;
}
