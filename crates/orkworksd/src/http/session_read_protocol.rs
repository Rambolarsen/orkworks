//! Session read protocol negotiation. A workspace that keeps its sessions in SQLite
//! answers old list requests and subscriptions with `426 Upgrade Required` instead of
//! a silently shortened list. `session_read_routes` applies it per request.

use axum::{
    http::{header, HeaderMap, HeaderValue, StatusCode, Uri},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

pub(crate) const SESSION_READ_PROTOCOL_V1: u8 = 1;
pub(crate) const SESSION_READ_PROTOCOL_V2: u8 = 2;
pub(crate) const SESSION_READ_PROTOCOL_HEADER: &str = "x-orkworks-session-read-protocol";
pub(crate) const UPGRADE_HEADER_VALUE: &str = "orkworks-session-read/2";
pub(crate) const UPGRADE_REQUIRED_REASON_CODE: &str = "session_read_protocol_upgrade_required";
pub(crate) const PROTOCOL_MISMATCH_REASON_CODE: &str = "session_read_protocol_mismatch";
pub(crate) const INVALID_PROTOCOL_REASON_CODE: &str = "invalid_session_read_protocol";
pub(crate) const INVALID_SUBSCRIPTION_QUERY_REASON_CODE: &str = "invalid_workspace_updates_query";
pub(crate) const MAX_SUBSCRIPTION_QUERY_BYTES: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StorageFormatVersion {
    Format1Legacy,
    Format2Sqlite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClientSessionReadCapability {
    LegacyOnly,
    V2Only,
    V1AndV2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NegotiatedSessionReadProtocol {
    V1Legacy,
    V2Paged,
}

impl NegotiatedSessionReadProtocol {
    pub(crate) fn protocol_version(self) -> u8 {
        match self {
            Self::V1Legacy => SESSION_READ_PROTOCOL_V1,
            Self::V2Paged => SESSION_READ_PROTOCOL_V2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NegotiationError {
    InvalidDeclaration,
    UpgradeRequired,
    StorageFormatMismatch {
        storage_format: u8,
        supported_protocols: &'static [u8],
    },
}

impl IntoResponse for NegotiationError {
    fn into_response(self) -> Response {
        match self {
            Self::InvalidDeclaration => (
                StatusCode::BAD_REQUEST,
                Json(json!({ "reasonCode": INVALID_PROTOCOL_REASON_CODE })),
            )
                .into_response(),
            Self::UpgradeRequired => upgrade_required(),
            Self::StorageFormatMismatch {
                storage_format,
                supported_protocols,
            } => (
                StatusCode::CONFLICT,
                Json(json!({
                    "reasonCode": PROTOCOL_MISMATCH_REASON_CODE,
                    "storageFormat": storage_format,
                    "supportedProtocols": supported_protocols,
                })),
            )
                .into_response(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct V2SubscriptionQuery {
    pub(crate) workspace: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubscriptionQueryError {
    UpgradeRequired,
    InvalidQuery,
}

impl IntoResponse for SubscriptionQueryError {
    fn into_response(self) -> Response {
        match self {
            Self::UpgradeRequired => upgrade_required(),
            Self::InvalidQuery => (
                StatusCode::BAD_REQUEST,
                Json(json!({ "reasonCode": INVALID_SUBSCRIPTION_QUERY_REASON_CODE })),
            )
                .into_response(),
        }
    }
}

pub(crate) fn upgrade_required() -> Response {
    (
        StatusCode::UPGRADE_REQUIRED,
        [(
            header::UPGRADE,
            HeaderValue::from_static(UPGRADE_HEADER_VALUE),
        )],
        Json(json!({
            "reasonCode": UPGRADE_REQUIRED_REASON_CODE,
            "requiredProtocol": SESSION_READ_PROTOCOL_V2,
            "supportedProtocols": [SESSION_READ_PROTOCOL_V2],
        })),
    )
        .into_response()
}

/// A request for pages in a workspace that has none.
pub(crate) fn storage_mismatch() -> NegotiationError {
    NegotiationError::StorageFormatMismatch {
        storage_format: SESSION_READ_PROTOCOL_V1,
        supported_protocols: &[SESSION_READ_PROTOCOL_V1],
    }
}

impl StorageFormatVersion {
    pub(crate) fn of(is_sql: bool) -> Self {
        if is_sql {
            Self::Format2Sqlite
        } else {
            Self::Format1Legacy
        }
    }

    pub(crate) fn read_protocol(self) -> u8 {
        match self {
            Self::Format1Legacy => SESSION_READ_PROTOCOL_V1,
            Self::Format2Sqlite => SESSION_READ_PROTOCOL_V2,
        }
    }
}

impl ClientSessionReadCapability {
    pub(crate) fn reads_pages(self) -> bool {
        self != Self::LegacyOnly
    }

    pub(crate) fn parse_headers(headers: &HeaderMap) -> Result<Self, NegotiationError> {
        let mut declarations = headers.get_all(SESSION_READ_PROTOCOL_HEADER).iter();
        let Some(value) = declarations.next() else {
            return Ok(Self::LegacyOnly);
        };
        if declarations.next().is_some() {
            return Err(NegotiationError::InvalidDeclaration);
        }
        let Ok(raw) = value.to_str() else {
            return Err(NegotiationError::InvalidDeclaration);
        };
        if raw.is_empty() || raw.len() > 16 || raw != raw.trim() {
            return Err(NegotiationError::InvalidDeclaration);
        }

        let mut supports_v1 = false;
        let mut supports_v2 = false;
        for token in raw.split(',') {
            let trimmed = token.trim_matches(' ');
            match trimmed {
                "1" if !supports_v1 => supports_v1 = true,
                "2" if !supports_v2 => supports_v2 = true,
                _ => return Err(NegotiationError::InvalidDeclaration),
            }
        }

        match (supports_v1, supports_v2) {
            (true, false) => Ok(Self::LegacyOnly),
            (false, true) => Ok(Self::V2Only),
            (true, true) => Ok(Self::V1AndV2),
            (false, false) => Err(NegotiationError::InvalidDeclaration),
        }
    }
}

pub(crate) fn negotiate_session_read_protocol(
    storage: StorageFormatVersion,
    client: ClientSessionReadCapability,
) -> Result<NegotiatedSessionReadProtocol, NegotiationError> {
    match (storage, client) {
        (
            StorageFormatVersion::Format1Legacy,
            ClientSessionReadCapability::LegacyOnly | ClientSessionReadCapability::V1AndV2,
        ) => Ok(NegotiatedSessionReadProtocol::V1Legacy),
        (StorageFormatVersion::Format1Legacy, ClientSessionReadCapability::V2Only) => {
            Err(storage_mismatch())
        }
        (StorageFormatVersion::Format2Sqlite, ClientSessionReadCapability::LegacyOnly) => {
            Err(NegotiationError::UpgradeRequired)
        }
        (
            StorageFormatVersion::Format2Sqlite,
            ClientSessionReadCapability::V2Only | ClientSessionReadCapability::V1AndV2,
        ) => Ok(NegotiatedSessionReadProtocol::V2Paged),
    }
}

pub(crate) fn negotiate_from_headers(
    storage: StorageFormatVersion,
    headers: &HeaderMap,
) -> Result<NegotiatedSessionReadProtocol, NegotiationError> {
    let capability = ClientSessionReadCapability::parse_headers(headers)?;
    negotiate_session_read_protocol(storage, capability)
}

fn parse_canonical_protocol_version(raw: &str) -> Option<u8> {
    let bytes = raw.as_bytes();
    if bytes.is_empty() || bytes[0] == b'0' || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    raw.parse::<u8>().ok()
}

pub(crate) fn parse_v2_subscription_query(
    uri: &Uri,
) -> Result<V2SubscriptionQuery, SubscriptionQueryError> {
    let Some(query) = uri.query() else {
        return Err(SubscriptionQueryError::UpgradeRequired);
    };
    if query.len() > MAX_SUBSCRIPTION_QUERY_BYTES {
        return Err(SubscriptionQueryError::InvalidQuery);
    }

    let mut protocol_raw: Option<String> = None;
    let mut duplicate_protocol = false;
    let mut workspace: Option<String> = None;
    let mut duplicate_workspace = false;
    let mut has_other_param = false;

    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "sessionReadProtocol" => {
                if protocol_raw.is_some() {
                    duplicate_protocol = true;
                } else {
                    protocol_raw = Some(value.into_owned());
                }
            }
            "workspace" => {
                if workspace.is_some() {
                    duplicate_workspace = true;
                } else {
                    workspace = Some(value.into_owned());
                }
            }
            _ => has_other_param = true,
        }
    }

    if duplicate_protocol {
        return Err(SubscriptionQueryError::InvalidQuery);
    }
    let Some(raw_version) = protocol_raw else {
        return Err(SubscriptionQueryError::UpgradeRequired);
    };
    let Some(version) = parse_canonical_protocol_version(&raw_version) else {
        return Err(SubscriptionQueryError::InvalidQuery);
    };
    if version != SESSION_READ_PROTOCOL_V2 {
        return Err(SubscriptionQueryError::UpgradeRequired);
    }
    if has_other_param || duplicate_workspace {
        return Err(SubscriptionQueryError::InvalidQuery);
    }
    match workspace {
        Some(workspace) if !workspace.is_empty() => Ok(V2SubscriptionQuery { workspace }),
        _ => Err(SubscriptionQueryError::InvalidQuery),
    }
}

fn subscription_values(uri: &Uri, name: &str) -> Vec<String> {
    url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
        .filter(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
        .collect()
}

pub(crate) fn subscription_declares_v2(uri: &Uri) -> bool {
    subscription_values(uri, "sessionReadProtocol") == ["2"]
}

/// A client that knows ended sessions are paged, asking for complete rows of the
/// running ones.
pub(crate) fn subscribes_to_session_rows(uri: &Uri) -> bool {
    subscription_declares_v2(uri) && !subscription_values(uri, "capability").is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::api_auth::{ApiAccess, RENDERER_TOKEN_HEADER, WEBSOCKET_PROTOCOL};
    use crate::http::session_live_handlers::{self, SessionSocket};
    use crate::metadata::{session_storage::SessionStorage, MetadataStore};
    use crate::session_application::sql_writes::SessionWrites;
    use crate::session_store::SessionStore;
    use crate::AppState;
    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use axum::{routing::get, Extension, Router};
    use futures_util::StreamExt;
    use serde_json::Value;
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::task::JoinHandle;
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{client::IntoClientRequest, Error as WsError},
    };
    use tower::ServiceExt;

    const TOKEN: &str = "protocol-v2-test-renderer-token";
    const CREATED: &str = "2026-01-01T00:00:00Z";

    async fn read_json_response(response: Response) -> (StatusCode, HeaderMap, Value) {
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap_or_else(|err| {
            panic!(
                "expected JSON body for status {status}, got {:?} ({err})",
                String::from_utf8_lossy(&bytes)
            )
        });
        (status, headers, body)
    }

    fn assert_upgrade_required_parts(status: StatusCode, headers: &HeaderMap, body: &Value) {
        assert_eq!(status, StatusCode::UPGRADE_REQUIRED);
        assert_eq!(
            headers
                .get(header::UPGRADE)
                .and_then(|value| value.to_str().ok()),
            Some(UPGRADE_HEADER_VALUE)
        );
        assert_eq!(
            body,
            &json!({
                "reasonCode": UPGRADE_REQUIRED_REASON_CODE,
                "requiredProtocol": 2,
                "supportedProtocols": [2],
            })
        );
    }

    struct RouterFixture {
        root: tempfile::TempDir,
        state: Arc<AppState>,
        store: Arc<SessionStore>,
        owner: Arc<SessionWrites>,
    }

    impl RouterFixture {
        async fn open() -> Self {
            let root = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            let (metadata_root, workspace) = {
                let mut guard = state.workspace.lock().unwrap();
                let workspace = guard.as_mut().unwrap();
                let metadata_root = workspace.metadata.root_path();
                workspace.lease = Some(Arc::new(
                    crate::workspace_runtime::WorkspaceLease::acquire(&metadata_root).unwrap(),
                ));
                (metadata_root, workspace.path.to_string_lossy().into_owned())
            };
            let store = Arc::new(
                SessionStore::initialize(metadata_root.clone(), workspace)
                    .await
                    .unwrap(),
            );
            {
                let mut guard = state.workspace.lock().unwrap();
                let metadata = &mut guard.as_mut().unwrap().metadata;
                *metadata =
                    MetadataStore::with_storage(&metadata_root, SessionStorage::ActivatedSql);
                metadata.attach_sql_store(store.clone());
            }
            let owner = SessionWrites::bind(state.clone(), store.clone()).unwrap();
            Self {
                root,
                state,
                store,
                owner,
            }
        }

        fn workspace(&self) -> &str {
            self.store.location().1
        }

        async fn insert_session(&self, id: &str, ended: bool) {
            let mut metadata = crate::test_support::test_session_metadata(
                id,
                format!("Session {id}"),
                self.workspace(),
                if ended { "ended" } else { "running" },
                CREATED,
                CREATED,
            );
            metadata.lifecycle = if ended { "dead" } else { "alive" }.into();
            metadata.lifecycle_phase = if ended { "ended" } else { "active" }.into();
            self.store
                .create(serde_json::to_value(metadata).unwrap())
                .await
                .unwrap();
        }

        fn install_live(&self, id: &str) {
            let mut info = crate::test_support::test_session_info(
                id,
                id,
                self.root.path().to_string_lossy().into_owned(),
                "running",
                CREATED,
            );
            info.lifecycle_phase = "active".into();
            info.lifecycle = "alive".into();
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            let workspace = self.state.workspace.lock().unwrap();
            let mut runtime = crate::runtime::session_runtime::SessionRuntime::detached_test();
            runtime.bind_workspace_lease(workspace.as_ref().unwrap().lease.as_ref());
            self.state.sessions.lock().unwrap().insert(
                id.into(),
                crate::SessionHandle {
                    info,
                    active_work_hook: false,
                    kill_tx,
                    output_buffer: crate::peon::RingBuffer::new(200),
                    scan_buf: String::new(),
                    pending_work_signal: None,
                    runtime,
                    terminal_attached: false,
                    resume_in_progress: false,
                    capacity: Default::default(),
                },
            );
        }

        fn router(&self) -> Router {
            crate::build_router_with_access(self.state.clone(), ApiAccess::enforced(TOKEN.into()))
        }

        async fn serve(&self) -> (JoinHandle<()>, SocketAddr) {
            let app = self.router();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let handle = tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            });
            (handle, addr)
        }
    }

    #[test]
    fn capability_header_parsing_accepts_only_canonical_single_header_declarations() {
        let headers = HeaderMap::new();
        assert_eq!(
            ClientSessionReadCapability::parse_headers(&headers),
            Ok(ClientSessionReadCapability::LegacyOnly)
        );

        for (raw, expected) in [
            ("1", ClientSessionReadCapability::LegacyOnly),
            ("2", ClientSessionReadCapability::V2Only),
            ("1,2", ClientSessionReadCapability::V1AndV2),
            ("1, 2", ClientSessionReadCapability::V1AndV2),
            ("2,1", ClientSessionReadCapability::V1AndV2),
            ("2, 1", ClientSessionReadCapability::V1AndV2),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(SESSION_READ_PROTOCOL_HEADER, raw.parse().unwrap());
            assert_eq!(
                ClientSessionReadCapability::parse_headers(&headers),
                Ok(expected),
                "expected {raw:?} to parse as {expected:?}"
            );
        }

        for invalid in [
            "", " ", " 2", "2 ", "0", "01", "02", "3", "1,1", "2,2", "1,2,1", "1,2,3", "1,", ",2",
            "1,,2", "1,\t2", "v2", "+2",
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(SESSION_READ_PROTOCOL_HEADER, invalid.parse().unwrap());
            assert_eq!(
                ClientSessionReadCapability::parse_headers(&headers),
                Err(NegotiationError::InvalidDeclaration),
                "expected {invalid:?} to fail"
            );
        }

        let mut duplicate = HeaderMap::new();
        duplicate.append(SESSION_READ_PROTOCOL_HEADER, "1".parse().unwrap());
        duplicate.append(SESSION_READ_PROTOCOL_HEADER, "2".parse().unwrap());
        assert_eq!(
            ClientSessionReadCapability::parse_headers(&duplicate),
            Err(NegotiationError::InvalidDeclaration)
        );

        let mut non_utf8 = HeaderMap::new();
        non_utf8.insert(
            SESSION_READ_PROTOCOL_HEADER,
            HeaderValue::from_bytes(&[0xff]).unwrap(),
        );
        assert_eq!(
            ClientSessionReadCapability::parse_headers(&non_utf8),
            Err(NegotiationError::InvalidDeclaration)
        );
    }

    #[tokio::test]
    async fn negotiation_matrix_enforces_explicit_upgrade_and_format_compatibility() {
        assert_eq!(
            negotiate_session_read_protocol(
                StorageFormatVersion::Format1Legacy,
                ClientSessionReadCapability::LegacyOnly,
            )
            .map(NegotiatedSessionReadProtocol::protocol_version),
            Ok(SESSION_READ_PROTOCOL_V1)
        );
        assert_eq!(
            negotiate_session_read_protocol(
                StorageFormatVersion::Format1Legacy,
                ClientSessionReadCapability::V1AndV2,
            ),
            Ok(NegotiatedSessionReadProtocol::V1Legacy)
        );
        assert_eq!(
            negotiate_session_read_protocol(
                StorageFormatVersion::Format2Sqlite,
                ClientSessionReadCapability::V2Only,
            )
            .map(NegotiatedSessionReadProtocol::protocol_version),
            Ok(SESSION_READ_PROTOCOL_V2)
        );
        assert_eq!(
            negotiate_session_read_protocol(
                StorageFormatVersion::Format2Sqlite,
                ClientSessionReadCapability::V1AndV2,
            ),
            Ok(NegotiatedSessionReadProtocol::V2Paged)
        );

        let upgrade_err = negotiate_session_read_protocol(
            StorageFormatVersion::Format2Sqlite,
            ClientSessionReadCapability::LegacyOnly,
        )
        .unwrap_err();
        assert_eq!(upgrade_err, NegotiationError::UpgradeRequired);
        let (status, headers, body) = read_json_response(upgrade_err.into_response()).await;
        assert_upgrade_required_parts(status, &headers, &body);

        let mismatch_err = negotiate_session_read_protocol(
            StorageFormatVersion::Format1Legacy,
            ClientSessionReadCapability::V2Only,
        )
        .unwrap_err();
        assert_eq!(
            mismatch_err,
            NegotiationError::StorageFormatMismatch {
                storage_format: 1,
                supported_protocols: &[1],
            }
        );
        let (status, _headers, body) = read_json_response(mismatch_err.into_response()).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(
            body,
            json!({
                "reasonCode": PROTOCOL_MISMATCH_REASON_CODE,
                "storageFormat": 1,
                "supportedProtocols": [1],
            })
        );

        let mut bad_headers = HeaderMap::new();
        bad_headers.insert(SESSION_READ_PROTOCOL_HEADER, "02".parse().unwrap());
        let invalid_err =
            negotiate_from_headers(StorageFormatVersion::Format2Sqlite, &bad_headers).unwrap_err();
        assert_eq!(invalid_err, NegotiationError::InvalidDeclaration);
        let (status, _headers, body) = read_json_response(invalid_err.into_response()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, json!({ "reasonCode": INVALID_PROTOCOL_REASON_CODE }));
    }

    #[test]
    fn v2_subscription_query_parser_distinguishes_legacy_upgrade_from_malformed_queries() {
        let valid: Uri = "/workspace/updates?workspace=%2Ftmp%2Fmy%20repo&sessionReadProtocol=2"
            .parse()
            .unwrap();
        assert_eq!(
            parse_v2_subscription_query(&valid),
            Ok(V2SubscriptionQuery {
                workspace: "/tmp/my repo".into(),
            })
        );

        // Missing or non-2 canonical protocol versions must require upgrade,
        // even when legacy capability/snapshot params are present or workspace is omitted.
        for legacy_uri in [
            "/workspace/updates",
            "/workspace/updates?workspace=%2Frepo",
            "/workspace/updates?workspace=%2Frepo&capability=status-enrichment-v1&snapshot=status-first",
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=1",
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=1&capability=status-enrichment-v1",
            "/workspace/updates?sessionReadProtocol=1",
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=3",
        ] {
            let uri: Uri = legacy_uri.parse().unwrap();
            assert_eq!(
                parse_v2_subscription_query(&uri),
                Err(SubscriptionQueryError::UpgradeRequired),
                "expected 426 UpgradeRequired for {legacy_uri}"
            );
        }

        // Malformed/duplicate protocol values, missing/empty/duplicate workspace on v2,
        // or v2 requests mixing legacy/unknown query params must fail with 400 InvalidQuery.
        for invalid_uri in [
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=",
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=0",
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=02",
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=abc",
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=256",
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=2&sessionReadProtocol=2",
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=1&sessionReadProtocol=2",
            "/workspace/updates?sessionReadProtocol=2",
            "/workspace/updates?workspace=&sessionReadProtocol=2",
            "/workspace/updates?workspace=%2Frepo&workspace=%2Fother&sessionReadProtocol=2",
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=2&capability=status-enrichment-v1",
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=2&snapshot=status-first",
            "/workspace/updates?workspace=%2Frepo&sessionReadProtocol=2&unknown=1",
        ] {
            let uri: Uri = invalid_uri.parse().unwrap();
            assert_eq!(
                parse_v2_subscription_query(&uri),
                Err(SubscriptionQueryError::InvalidQuery),
                "expected 400 InvalidQuery for {invalid_uri}"
            );
        }

        let oversized_query = format!(
            "/workspace/updates?workspace={}&sessionReadProtocol=2",
            "a".repeat(MAX_SUBSCRIPTION_QUERY_BYTES + 1)
        );
        let uri: Uri = oversized_query.parse().unwrap();
        assert_eq!(
            parse_v2_subscription_query(&uri),
            Err(SubscriptionQueryError::InvalidQuery)
        );
    }

    #[tokio::test]
    async fn production_router_rejects_legacy_sessions_list_with_426_after_auth() {
        let fixture = RouterFixture::open().await;
        fixture.insert_session("live-1", false).await;
        fixture.install_live("live-1");
        fixture.insert_session("ended-1", true).await;

        // Unauthenticated request fails closed with 401 before protocol rejection.
        let response = fixture
            .router()
            .oneshot(
                Request::builder()
                    .uri("/sessions")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

        // Cross-origin request fails closed with 403 before auth or 426.
        let response = fixture
            .router()
            .oneshot(
                Request::builder()
                    .uri("/sessions")
                    .header(RENDERER_TOKEN_HEADER, TOKEN)
                    .header(header::ORIGIN, "https://evil.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        // Authenticated legacy /sessions requests (with or without legacy query params)
        // must explicitly return 426 Upgrade Required instead of truncating or falling back.
        for uri in [
            "/sessions",
            "/sessions?archived=exclude",
            "/sessions?archived=only",
            "/sessions?limit=10",
        ] {
            let response = fixture
                .router()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .header(RENDERER_TOKEN_HEADER, TOKEN)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let (status, headers, body) = read_json_response(response).await;
            assert_upgrade_required_parts(status, &headers, &body);
        }

        // Protocol-2 HTTP routes on the same router succeed with auth.
        let live_response = fixture
            .router()
            .oneshot(
                Request::builder()
                    .uri("/sessions/live")
                    .header(RENDERER_TOKEN_HEADER, TOKEN)
                    .header(SESSION_READ_PROTOCOL_HEADER, "2")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, _, body) = read_json_response(live_response).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["rows"].as_array().unwrap().len(), 1);
        assert_eq!(body["rows"][0]["id"], "live-1");

        let history_response = fixture
            .router()
            .oneshot(
                Request::builder()
                    .uri("/sessions/history")
                    .header(RENDERER_TOKEN_HEADER, TOKEN)
                    .header(SESSION_READ_PROTOCOL_HEADER, "2")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, _, body) = read_json_response(history_response).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["rows"].as_array().unwrap().len(), 1);
        assert_eq!(body["rows"][0]["id"], "ended-1");

        let detail_response = fixture
            .router()
            .oneshot(
                Request::builder()
                    .uri("/sessions/ended-1")
                    .header(RENDERER_TOKEN_HEADER, TOKEN)
                    .header(SESSION_READ_PROTOCOL_HEADER, "2")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, _, body) = read_json_response(detail_response).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["document"]["id"], "ended-1");

        fixture.store.close().await.unwrap();
    }

    #[tokio::test]
    async fn protocol_v2_websocket_preserves_security_ordering_and_structured_426() {
        let fixture = RouterFixture::open().await;
        fixture.insert_session("live-ws", false).await;
        fixture.install_live("live-ws");
        let (server, addr) = fixture.serve().await;
        let workspace = fixture.workspace();

        let connect_raw = |query: &str, token: Option<&str>, origin: &str| {
            let url = if query.is_empty() {
                format!("ws://{addr}/workspace/updates")
            } else {
                format!("ws://{addr}/workspace/updates?{query}")
            };
            let mut request = url.into_client_request().unwrap();
            let protocols = match token {
                Some(tok) => format!("{WEBSOCKET_PROTOCOL}, orkworks.token.{tok}"),
                None => WEBSOCKET_PROTOCOL.into(),
            };
            request
                .headers_mut()
                .insert(header::SEC_WEBSOCKET_PROTOCOL, protocols.parse().unwrap());
            request
                .headers_mut()
                .insert(header::ORIGIN, origin.parse().unwrap());
            connect_async(request)
        };

        // 1. Cross-origin request returns 403 even when query params are missing or malformed.
        let Err(WsError::Http(resp)) = connect_raw(
            "sessionReadProtocol=invalid",
            Some(TOKEN),
            "https://evil.example",
        )
        .await
        else {
            panic!("expected cross-origin rejection");
        };
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        // 2. Unauthenticated request returns 401 even when query params are missing or legacy.
        let Err(WsError::Http(resp)) = connect_raw("", None, "file://").await else {
            panic!("expected unauthenticated rejection");
        };
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

        // 3. Legacy WebSocket subscriptions return structured 426 + Upgrade header.
        let encoded_ws =
            url::form_urlencoded::byte_serialize(workspace.as_bytes()).collect::<String>();
        for legacy_query in [
            String::new(),
            format!("workspace={encoded_ws}"),
            format!("workspace={encoded_ws}&capability=status-enrichment-v1&snapshot=status-first"),
            format!("workspace={encoded_ws}&sessionReadProtocol=1"),
        ] {
            let Err(WsError::Http(resp)) = connect_raw(&legacy_query, Some(TOKEN), "file://").await
            else {
                panic!("expected 426 rejection for query {legacy_query:?}");
            };
            assert_eq!(resp.status(), StatusCode::UPGRADE_REQUIRED);
            assert_eq!(
                resp.headers()
                    .get(header::UPGRADE)
                    .and_then(|v| v.to_str().ok()),
                Some(UPGRADE_HEADER_VALUE)
            );
            let body: Value =
                serde_json::from_slice(resp.body().as_deref().unwrap_or(&[])).unwrap();
            assert_eq!(
                body,
                json!({
                    "reasonCode": UPGRADE_REQUIRED_REASON_CODE,
                    "requiredProtocol": 2,
                    "supportedProtocols": [2],
                })
            );
        }

        // 4. Malformed v2 query or mixed legacy params return structured 400.
        for bad_query in [
            format!("workspace={encoded_ws}&sessionReadProtocol=02"),
            format!("workspace={encoded_ws}&sessionReadProtocol=2&snapshot=status-first"),
            "sessionReadProtocol=2".to_string(),
        ] {
            let Err(WsError::Http(resp)) = connect_raw(&bad_query, Some(TOKEN), "file://").await
            else {
                panic!("expected 400 rejection for query {bad_query:?}");
            };
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
            let body: Value =
                serde_json::from_slice(resp.body().as_deref().unwrap_or(&[])).unwrap();
            assert_eq!(
                body,
                json!({ "reasonCode": INVALID_SUBSCRIPTION_QUERY_REASON_CODE })
            );
        }

        // 5. Valid v2 query for wrong workspace returns 409 Conflict.
        let Err(WsError::Http(resp)) = connect_raw(
            "workspace=%2Fwrong%2Fworkspace&sessionReadProtocol=2",
            Some(TOKEN),
            "file://",
        )
        .await
        else {
            panic!("expected 409 conflict");
        };
        assert_eq!(resp.status(), StatusCode::CONFLICT);

        // 6. Plain HTTP GET to /workspace/updates without sessionReadProtocol also returns 426.
        let plain_response = fixture
            .router()
            .oneshot(
                Request::builder()
                    .uri(format!("/workspace/updates?workspace={encoded_ws}"))
                    .header(RENDERER_TOKEN_HEADER, TOKEN)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, headers, body) = read_json_response(plain_response).await;
        assert_upgrade_required_parts(status, &headers, &body);

        // 7. Valid protocol-2 WebSocket connects and emits the v2 live snapshot frame.
        let (mut socket, upgrade_resp) = connect_raw(
            &format!("workspace={encoded_ws}&sessionReadProtocol=2"),
            Some(TOKEN),
            "file://",
        )
        .await
        .unwrap();
        assert_eq!(
            upgrade_resp.headers()[header::SEC_WEBSOCKET_PROTOCOL],
            WEBSOCKET_PROTOCOL
        );
        let frame_msg = tokio::time::timeout(Duration::from_secs(8), socket.next())
            .await
            .expect("live frame deadline")
            .expect("socket open")
            .unwrap();
        let frame: Value = serde_json::from_str(frame_msg.to_text().unwrap()).unwrap();
        assert_eq!(frame["version"], 2);
        assert_eq!(frame["reset"], true);
        assert_eq!(frame["changed"][0]["id"], "live-ws");

        socket.close(None).await.unwrap();
        server.abort();
        fixture.store.close().await.unwrap();
    }

    #[tokio::test]
    async fn subscribe_v2_handler_enforces_origin_before_query_or_upgrade_checks() {
        let fixture = RouterFixture::open().await;
        let handler_only = Router::new()
            .route(
                "/workspace/updates",
                get(session_live_handlers::subscribe_v2),
            )
            .layer(Extension(SessionSocket::new(fixture.owner.clone())));

        let response = handler_only
            .oneshot(
                Request::builder()
                    .uri("/workspace/updates?sessionReadProtocol=invalid")
                    .header(header::ORIGIN, "https://evil.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        fixture.store.close().await.unwrap();
    }
}
