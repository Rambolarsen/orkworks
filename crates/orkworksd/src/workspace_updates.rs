//! Read-only workspace synchronization. Dirty revisions are hints; the shared
//! complete session query remains authoritative. No terminal ownership here.
mod split;
use crate::{session_projection::SessionProjection, AppState};
use axum::{
    extract::Request,
    extract::{
        ws::{Message, WebSocket},
        Query, State, WebSocketUpgrade,
    },
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use notify::{EventKind, RecursiveMode, Watcher};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    borrow::Borrow,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::watch;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Revisions {
    sessions: u64,
    enrichment: u64,
    session_inputs: u64,
    recommendations: u64,
    workspace: u64,
    watcher: u64,
}

impl Revisions {
    fn inspection_generation(self) -> (u64, u64) {
        (self.enrichment, self.session_inputs)
    }
}

#[derive(Clone)]
pub(crate) struct UpdateHub {
    revisions: watch::Sender<Revisions>,
    instance: String,
    shared: Arc<std::sync::Mutex<Option<split::Shared>>>,
    #[cfg(test)]
    inspections: Arc<std::sync::atomic::AtomicUsize>,
    #[cfg(test)]
    fixture_watcher_unavailable: bool,
}
impl Default for UpdateHub {
    fn default() -> Self {
        Self {
            revisions: watch::channel(Revisions::default()).0,
            instance: uuid::Uuid::new_v4().to_string(),
            shared: Default::default(),
            #[cfg(test)]
            inspections: Default::default(),
            #[cfg(test)]
            fixture_watcher_unavailable: false,
        }
    }
}
impl UpdateHub {
    fn subscribe(&self) -> watch::Receiver<Revisions> {
        self.revisions.subscribe()
    }
    pub(crate) fn output_changed(&self) {
        self.revisions
            .send_modify(|r| r.sessions = r.sessions.wrapping_add(1));
    }
    /// Wake status-only subscribers without invalidating Git/document enrichment.
    pub(crate) fn status_changed(&self) {
        self.output_changed();
    }
    pub(crate) fn sessions_changed(&self) {
        self.revisions.send_modify(|r| {
            r.sessions = r.sessions.wrapping_add(1);
            r.enrichment = r.enrichment.wrapping_add(1);
        });
    }
    /// Recheck changed row inputs without clearing checked enrichment globally.
    pub(crate) fn session_inputs_changed(&self) {
        self.revisions.send_modify(|r| {
            r.sessions = r.sessions.wrapping_add(1);
            r.session_inputs = r.session_inputs.wrapping_add(1);
        });
    }
    pub(crate) fn recommendations_changed(&self) {
        self.revisions
            .send_modify(|r| r.recommendations = r.recommendations.wrapping_add(1));
    }
    fn all_changed(&self) {
        self.sessions_changed();
        self.recommendations_changed();
    }
    fn rearm(&self) {
        self.revisions
            .send_modify(|r| r.watcher = r.watcher.wrapping_add(1));
        self.all_changed();
    }
    #[cfg(test)]
    pub(crate) fn status_and_enrichment_revisions(&self) -> (u64, u64) {
        let current = *self.revisions.borrow();
        (current.sessions, current.enrichment)
    }
}

/// A narrower effect is opt-in for handlers that can account for their writes.
#[derive(Clone, Copy)]
pub(crate) enum MutationImpact {
    Unchanged,
    Status,
    Recommendations,
}

impl MutationImpact {
    pub(crate) fn annotate(self, response: impl IntoResponse) -> Response {
        let mut response = response.into_response();
        response.extensions_mut().insert(self);
        response
    }
}

pub(crate) async fn invalidate_mutations(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let mutation = !matches!(
        *request.method(),
        axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS
    );
    let workspace = request.uri().path() == "/workspace";
    let response = next.run(request).await;
    // Unclassified responses may include partially applied mutations.
    if mutation {
        if workspace && response.status().is_success() {
            state
                .updates
                .revisions
                .send_modify(|r| r.workspace = r.workspace.wrapping_add(1));
        }
        match response.extensions().get::<MutationImpact>() {
            Some(MutationImpact::Unchanged) => {}
            Some(MutationImpact::Status) => state.updates.status_changed(),
            Some(MutationImpact::Recommendations) => state.updates.recommendations_changed(),
            None => state.updates.all_changed(),
        }
    }
    response
}

use crate::http::api_auth::{origin_allowed, WEBSOCKET_PROTOCOL};

#[derive(Deserialize)]
pub(crate) struct Subscription {
    workspace: String,
    capability: Option<String>,
    snapshot: Option<String>,
}

pub(crate) async fn subscribe(
    State(state): State<Arc<AppState>>,
    Query(query): Query<Subscription>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    if headers.get("origin").is_some_and(|h| {
        h.to_str()
            .map_or(true, |value| !origin_allowed(Some(value)))
    }) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let identity = workspace_identity(&state);
    let Some((workspace, root)) = identity.filter(|(path, _)| path == &query.workspace) else {
        return StatusCode::CONFLICT.into_response();
    };
    if query
        .capability
        .as_deref()
        .is_some_and(|capability| capability != split::CAPABILITY)
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    ws.protocols([WEBSOCKET_PROTOCOL])
        .max_message_size(4096)
        .on_upgrade(move |socket| async move {
            if query.capability.is_some() {
                let status_first = query.snapshot.as_deref() == Some(split::STATUS_FIRST);
                split::run(socket, state, workspace, root, status_first).await
            } else {
                run(socket, state, workspace, root).await
            }
        })
        .into_response()
}

fn workspace_identity(state: &AppState) -> Option<(String, PathBuf)> {
    state.workspace.lock().ok()?.as_ref().map(|ws| {
        (
            ws.path.to_string_lossy().into_owned(),
            ws.metadata.root_path(),
        )
    })
}

fn session_delta<T: Borrow<Value>>(old: &[T], next: &[T]) -> Option<Value> {
    let old = old.iter().map(Borrow::<Value>::borrow);
    let next = next.iter().map(Borrow::<Value>::borrow);
    let previous: HashMap<&str, &Value> = old
        .clone()
        .filter_map(|row| Some((row["id"].as_str()?, row)))
        .collect();
    let current: HashMap<&str, &Value> = next
        .clone()
        .filter_map(|row| Some((row["id"].as_str()?, row)))
        .collect();
    let changed: Vec<&Value> = next
        .clone()
        .filter(|row| {
            // Reused shared rows still avoid a deep comparison.
            !previous
                .get(row["id"].as_str().unwrap_or(""))
                .is_some_and(|prev| std::ptr::eq(*prev, *row) || *prev == *row)
        })
        .collect();
    let removed: Vec<&Value> = old
        .clone()
        .filter(|row| !current.contains_key(row["id"].as_str().unwrap_or("")))
        .map(|row| &row["id"])
        .collect();
    let order: Vec<&Value> = next.map(|row| &row["id"]).collect();
    let reordered = old.map(|row| &row["id"]).ne(order.iter().copied());
    if changed.is_empty() && removed.is_empty() && !reordered {
        return None;
    }
    let mut delta = json!({"changed": changed, "removed": removed});
    if reordered {
        delta["order"] = json!(order);
    }
    Some(delta)
}

fn metadata_event(event: notify::Event, root: &Path, global: &Path, hub: &UpdateHub) {
    if matches!(event.kind, EventKind::Access(_)) {
        return;
    }
    if event.need_rescan() {
        hub.rearm();
        return;
    }
    for path in event.paths {
        let relative = path.strip_prefix(root).ok();
        let first = relative
            .and_then(|p| p.components().next())
            .and_then(|c| c.as_os_str().to_str());
        // Windows reports directory Modify(Any) for ordinary child writes.
        // Rearm for replacement or unknown events, not child-write metadata.
        if path.parent() == Some(root)
            && matches!(
                event.kind,
                EventKind::Create(_)
                    | EventKind::Remove(_)
                    | EventKind::Modify(notify::event::ModifyKind::Name(_))
                    | EventKind::Any
                    | EventKind::Other
            )
            && matches!(
                first,
                Some(
                    "sessions"
                        | "session-state"
                        | "capacity"
                        | "branch-documents"
                        | "workflow-observations"
                        | "recommendations"
                        | "taskmaster"
                )
            )
        {
            hub.rearm();
        }
        match first {
            Some("sessions" | "session-state" | "capacity") => hub.output_changed(),
            // Observations affect both session rows and assessment/readiness
            // evidence. Ordinary attention/output writes affect only sessions.
            Some("workflow-observations") => {
                hub.output_changed();
                hub.recommendations_changed();
            } // Captured location/plan inputs determine enrichment invalidation.
            Some("branch-documents") => hub.sessions_changed(),
            Some("recommendations" | "taskmaster" | "assessment.json") => {
                hub.recommendations_changed()
            }
            _ if path.starts_with(global) => hub.recommendations_changed(),
            _ => {}
        }
    }
}

// A fixture testing exact API, ownership or virtual-time ordering must drive
// its own producer signals. Native watcher integration tests keep the default.
#[cfg(test)]
fn simulate_unavailable_native_watcher(state: &mut Arc<AppState>) {
    Arc::get_mut(state)
        .expect("configure watcher before sharing the fixture")
        .updates
        .fixture_watcher_unavailable = true;
}

/// Watch immediate metadata children, not terminal logs or arbitrary repositories.
/// Parent watches and periodic rearming cover atomic directory replacement.
fn watch_metadata(
    root: &Path,
    global: &Path,
    hub: UpdateHub,
) -> notify::Result<notify::RecommendedWatcher> {
    #[cfg(test)]
    if hub.fixture_watcher_unavailable {
        return Err(notify::Error::generic("fixture watcher unavailable"));
    }
    let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
    let watched_root = root.clone();
    let global = global.canonicalize().unwrap_or_else(|_| global.to_owned());
    let watched_global = global.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        match event {
            Ok(event) => metadata_event(event, &watched_root, &watched_global, &hub),
            Err(error) => {
                tracing::warn!(%error, "workspace metadata watcher failed; reconciliation remains active");
                hub.rearm();
            }
        }
    })?;
    let mut paths = watcher.paths_mut();
    for dir in [
        root.clone(),
        root.join("sessions"),
        root.join("session-state"),
        root.join("capacity"),
        root.join("branch-documents"),
        root.join("workflow-observations"),
        root.join("recommendations"),
        root.join("taskmaster"),
        global,
    ] {
        if dir.is_dir() {
            paths.add(&dir, RecursiveMode::NonRecursive)?;
        }
    }
    paths.commit()?;
    Ok(watcher)
}

async fn send(socket: &mut WebSocket, message: Value) -> bool {
    // No unbounded output queue: one pending message; a slow consumer resynchronizes.
    matches!(
        tokio::time::timeout(
            Duration::from_secs(5),
            socket.send(Message::Text(message.to_string()))
        )
        .await,
        Ok(Ok(()))
    )
}

async fn run(mut socket: WebSocket, state: Arc<AppState>, workspace: String, root: PathBuf) {
    let mut changes = state.updates.subscribe(); // Register before initial query.
    let generation = changes.borrow().workspace;
    let global = crate::taskmaster::assessment_access::runtime_for(&state)
        .root_path()
        .to_owned();
    let mut watcher = watch_metadata(&root, &global, state.updates.clone())
        .map_err(|error| tracing::warn!(%error, "workspace watcher unavailable"))
        .ok();
    let mut baseline: Option<Vec<Value>> = None;
    let mut sequence = 0_u64;
    let mut consumed = Revisions::default();
    let mut heartbeat = tokio::time::interval(Duration::from_secs(10));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    heartbeat.tick().await;
    let mut reconcile = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(30),
        Duration::from_secs(30),
    );
    reconcile.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut next_projection = tokio::time::Instant::now();
    let mut full = true;
    loop {
        let captured = *changes.borrow_and_update();
        if captured.workspace != generation
            || workspace_identity(&state) != Some((workspace.clone(), root.clone()))
        {
            break;
        }
        if captured.watcher != consumed.watcher {
            watcher = watch_metadata(&root, &global, state.updates.clone()).ok();
        }
        let sessions_dirty = baseline.is_none() || full || captured.sessions != consumed.sessions;
        let recommendations_dirty =
            baseline.is_none() || full || captured.recommendations != consumed.recommendations;
        if sessions_dirty {
            // Changes during the await remain visible through the captured revision.
            tokio::time::sleep_until(next_projection).await;
            next_projection = tokio::time::Instant::now() + Duration::from_secs(2);
            let query_state = state.clone();
            let result = tokio::task::spawn_blocking(move || {
                SessionProjection::new(query_state).list_with_transient_retries()
            })
            .await;
            if workspace_identity(&state) != Some((workspace.clone(), root.clone()))
                || changes.borrow().workspace != generation
            {
                break;
            }
            let Ok(Ok(rows)) = result else {
                let _ = send(&mut socket, json!({"type":"unavailable"})).await;
                break; // Preserve baseline; reconnect must start from complete authoritative query.
            };
            let Ok(rows) = rows
                .into_iter()
                .map(serde_json::to_value)
                .collect::<Result<Vec<_>, _>>()
            else {
                break;
            };
            let mut payload = if let Some(old) = &baseline {
                session_delta(old, &rows).map(|mut message| {
                    message["type"] = json!("sessions-delta");
                    message
                })
            } else {
                Some(json!({"type":"snapshot", "sessions":rows}))
            };
            if let Some(ref mut message) = payload {
                message["version"] = json!(1);
                message["instance"] = json!(state.updates.instance);
                message["workspace"] = json!(workspace);
                message["generation"] = json!(generation);
                if baseline.is_some() {
                    message["base"] = json!(sequence);
                    sequence += 1;
                }
                message["sequence"] = json!(sequence);
                if !send(&mut socket, message.take()).await {
                    break;
                }
            }
            baseline = Some(rows);
        }
        if recommendations_dirty {
            let base = sequence;
            sequence += 1;
            if !send(
                &mut socket,
                json!({"type":"recommendations-invalidated", "version":1,
                "instance":state.updates.instance, "workspace":workspace, "generation":generation,
                "base":base, "sequence":sequence}),
            )
            .await
            {
                break;
            }
        }
        consumed = captured;
        full = false;
        tokio::select! {
            changed = changes.changed() => { if changed.is_err() { break; } }
            _ = reconcile.tick() => {
                full = true;
                // Recreate directory watches after errors or directory replacement.
                watcher = watch_metadata(&root, &global, state.updates.clone()).ok();
            }
            _ = heartbeat.tick() => {
                if !send(&mut socket, json!({"type":"heartbeat"})).await { break; }
                // Check workspace identity even when all producers are idle.
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(text))) if text == "refresh" => { full = true; }
                    Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => {}
                    _ => break,
                }
            }
        }
    }
    drop(watcher);
    let _ = socket.close().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn seed_sessions(
        state: &Arc<AppState>,
        directory: &Path,
        count: usize,
    ) -> crate::metadata::MetadataStore {
        let root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let metadata = crate::metadata::MetadataStore::new(&root);
        for index in 0..count {
            metadata.write_session(&crate::test_support::test_session_metadata(
                format!("session-{index}"),
                format!("History {index}"),
                directory.display().to_string(),
                "ended",
                "2026-10-24T10:00:00Z",
                "2026-10-24T10:00:00Z",
            ));
        }
        metadata
    }
    async fn serve(app: axum::Router) -> (tokio::task::JoinHandle<()>, std::net::SocketAddr) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        (
            tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            }),
            address,
        )
    }

    #[tokio::test]
    async fn authenticated_routes_scope_stream_invalidation() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;

        let directory = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(directory.path());
        seed_sessions(&state, directory.path(), 2);
        let app = crate::build_router_with_access(
            state.clone(),
            crate::http::api_auth::ApiAccess::enforced("fixture-renderer".into()),
        );
        let attention = "/sessions/session-0/attention";
        let cases = [
            (
                attention,
                "{",
                StatusCode::BAD_REQUEST,
                (false, false, false),
            ),
            (
                attention,
                r#"{"status":"idle"}"#,
                StatusCode::OK,
                (true, false, false),
            ),
            (
                attention,
                r#"{"status":"idle"}"#,
                StatusCode::OK,
                (true, false, false),
            ),
            (
                "/workspace/active-session",
                r#"{"sessionId":"session-0"}"#,
                StatusCode::OK,
                (false, false, true),
            ),
            (
                attention,
                r#"{"status":"idle","cwd":"/tmp/a-new-location"}"#,
                StatusCode::OK,
                (true, false, false),
            ),
            (
                attention,
                r#"{"status":"idle","planPath":null}"#,
                StatusCode::OK,
                (true, false, false),
            ),
        ];
        let mut results = Vec::new();
        for (route, payload, status, expected) in cases {
            let before = *state.updates.revisions.borrow();
            let request = Request::post(route)
                .header("content-type", "application/json")
                .header("x-orkworks-renderer-token", "fixture-renderer")
                .body(Body::from(payload))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{route} {payload}");
            let after = *state.updates.revisions.borrow();
            results.push((
                route,
                payload,
                (
                    after.sessions != before.sessions,
                    after.enrichment != before.enrichment,
                    after.recommendations != before.recommendations,
                ),
                expected,
            ));
        }
        for (route, payload, actual, expected) in results {
            assert_eq!(actual, expected, "{route} {payload}");
        }
    }

    #[test]
    fn metadata_changes_invalidate_only_affected_views() {
        let root = Path::new("metadata");
        let global = Path::new("global");
        for (path, sessions, recommendations) in [
            (root.join("sessions/session.json"), true, false),
            (
                root.join("workflow-observations/observation.json"),
                true,
                true,
            ),
            (
                root.join("recommendations/recommendation.json"),
                false,
                true,
            ),
            (root.join("taskmaster/.evaluation.lock"), false, true),
            (global.join("evaluations.json"), false, true),
        ] {
            let hub = UpdateHub::default();
            metadata_event(
                notify::Event::new(EventKind::Modify(notify::event::ModifyKind::Any))
                    .add_path(path.clone()),
                root,
                global,
                &hub,
            );
            let revision = *hub.revisions.borrow();
            assert_eq!(revision.sessions != 0, sessions, "{path:?}");
            assert_eq!(revision.recommendations != 0, recommendations, "{path:?}");
        }
    }

    #[test]
    fn directory_content_modification_does_not_rearm_repository_inspection() {
        let hub = UpdateHub::default();
        let root = Path::new("metadata");
        // ReadDirectoryChangesW maps FILE_ACTION_MODIFIED to Modify(Any),
        // including the parent directory when a session file is persisted.
        metadata_event(
            notify::Event::new(EventKind::Modify(notify::event::ModifyKind::Any))
                .add_path(root.join("sessions")),
            root,
            Path::new("global"),
            &hub,
        );
        let revision = *hub.revisions.borrow();
        assert_ne!(revision.sessions, 0);
        assert_eq!(
            revision.enrichment, 0,
            "ordinary directory modification is status-only"
        );
        assert_eq!(revision.watcher, 0);
        for kind in [
            EventKind::Create(notify::event::CreateKind::Folder),
            EventKind::Remove(notify::event::RemoveKind::Folder),
            EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::Both,
            )),
        ] {
            let before = *hub.revisions.borrow();
            metadata_event(
                notify::Event::new(kind).add_path(root.join("sessions")),
                root,
                Path::new("global"),
                &hub,
            );
            let after = *hub.revisions.borrow();
            assert_ne!(after.watcher, before.watcher);
            assert_ne!(after.enrichment, before.enrichment);
        }
    }

    #[test]
    fn output_dirties_status_without_invalidating_enrichment() {
        let hub = UpdateHub::default();
        let receiver = hub.subscribe();
        let before = *receiver.borrow();
        hub.output_changed();
        let after = *receiver.borrow();
        assert_ne!(before.sessions, after.sessions);
        assert_eq!(before.enrichment, after.enrichment);
        hub.sessions_changed();
        assert_ne!(receiver.borrow().enrichment, after.enrichment);
    }

    #[test]
    fn delta_sends_only_changed_rows_and_explicit_removals() {
        let old = vec![json!({"id":"a","label":"old"}), json!({"id":"b"})];
        let next = vec![json!({"id":"a","label":"new"}), json!({"id":"c"})];
        let delta = session_delta(&old, &next).unwrap();
        assert_eq!(
            delta["changed"],
            json!([{"id":"a","label":"new"},{"id":"c"}])
        );
        assert_eq!(delta["removed"], json!(["b"]));
        assert_eq!(delta["order"], json!(["a", "c"]));
        assert!(session_delta(&next, &next).is_none());
    }

    #[test]
    fn reorder_is_published_without_resending_unchanged_rows() {
        let old = vec![json!({"id":"a"}), json!({"id":"b"})];
        let next = vec![json!({"id":"b"}), json!({"id":"a"})];
        let delta = session_delta(&old, &next).unwrap();
        assert_eq!(delta["changed"], json!([]));
        assert_eq!(delta["order"], json!(["b", "a"]));
    }

    #[test]
    fn shared_delta_preserves_identity_content_equality_and_order() {
        let old = [Arc::new(json!({"id":"a"})), Arc::new(json!({"id":"b"}))];
        let equal = [Arc::clone(&old[0]), Arc::new(old[1].as_ref().clone())];
        assert!(Arc::ptr_eq(&old[0], &equal[0]));
        assert!(!Arc::ptr_eq(&old[1], &equal[1]));
        assert!(session_delta(&old, &equal).is_none());

        let reordered = [Arc::clone(&equal[1]), Arc::clone(&equal[0])];
        assert_eq!(
            session_delta(&old, &reordered),
            Some(json!({"changed":[],"removed":[],"order":["b","a"]}))
        );
        let edited = [
            Arc::clone(&equal[0]),
            Arc::new(json!({"id":"b","label":"new"})),
        ];
        assert_eq!(
            session_delta(&old, &edited),
            Some(json!({"changed":[{"id":"b","label":"new"}],"removed":[]}))
        );
        let replaced = [Arc::clone(&equal[0]), Arc::new(json!({"id":"c"}))];
        assert_eq!(
            session_delta(&old, &replaced),
            Some(json!({"changed":[{"id":"c"}],"removed":["b"],"order":["a","c"]}))
        );
    }

    #[test]
    fn rejects_remote_browser_origins_without_changing_legacy_routes() {
        assert!(origin_allowed(None));
        assert!(origin_allowed(Some("null")));
        assert!(origin_allowed(Some("http://localhost:5173")));
        assert!(origin_allowed(Some("http://127.0.0.1:5173")));
        assert!(!origin_allowed(Some("https://example.com")));
        assert!(!origin_allowed(Some("http://localhost.example.com")));
        assert!(!origin_allowed(Some("file:///tmp/page.html")));
    }

    #[test]
    fn dirty_signal_retains_changes_received_during_capture() {
        let hub = UpdateHub::default();
        let mut receiver = hub.subscribe();
        let captured = *receiver.borrow_and_update();
        hub.sessions_changed();
        assert_ne!(receiver.borrow().sessions, captured.sessions);
        hub.recommendations_changed();
        assert_ne!(receiver.borrow().recommendations, captured.recommendations);
    }
    async fn next_json(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    ) -> Value {
        use futures_util::StreamExt;
        let message = tokio::time::timeout(Duration::from_secs(8), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        serde_json::from_str(message.to_text().unwrap()).unwrap()
    }

    async fn next_session_update(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        cursor: &mut u64,
    ) -> Value {
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let message = next_json(socket).await;
                if message["type"] == "heartbeat" {
                    continue;
                }
                if message["type"] == "unavailable" {
                    return message;
                }
                assert_eq!(message["base"], json!(*cursor), "{message}");
                assert_eq!(message["sequence"], json!(*cursor + 1), "{message}");
                *cursor += 1;
                if message["type"] != "recommendations-invalidated" {
                    return message;
                }
            }
        })
        .await
        .expect("session update deadline")
    }

    #[tokio::test]
    async fn authenticated_attention_and_selection_preserve_unrelated_enrichment() {
        use axum::http::header::SEC_WEBSOCKET_PROTOCOL;
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;

        let directory = tempfile::tempdir().unwrap();
        let mut state = crate::test_support::test_app_state_with_workspace(directory.path());
        simulate_unavailable_native_watcher(&mut state);
        let metadata = seed_sessions(&state, directory.path(), 2);
        let mut record = metadata.read_session("session-0").unwrap();
        record.lifecycle = "alive".into();
        record.lifecycle_phase = "active".into();
        record.status = "running".into();
        record.terminal_outcome = None;
        record.cwd = directory.path().display().to_string();
        metadata.write_session(&record);
        let moved = directory.path().join("new-cwd");
        std::fs::create_dir(&moved).unwrap();
        let plan_path = "docs/superpowers/plans/fixture.md";
        let plan = directory.path().join(plan_path);
        std::fs::create_dir_all(plan.parent().unwrap()).unwrap();
        std::fs::write(plan, "# Test plan\n").unwrap();

        let access = crate::http::api_auth::ApiAccess::enforced("fixture-token".into());
        let (server, address) = serve(crate::build_router_with_access(state.clone(), access)).await;
        let mut url = url::Url::parse(&format!("ws://{address}/workspace/updates")).unwrap();
        url.query_pairs_mut()
            .append_pair("workspace", &directory.path().display().to_string())
            .append_pair("capability", "status-enrichment-v1")
            .append_pair("snapshot", "status-first");
        let mut request = url.as_str().into_client_request().unwrap();
        request.headers_mut().insert(
            SEC_WEBSOCKET_PROTOCOL,
            "orkworks.v1, orkworks.token.fixture-token".parse().unwrap(),
        );
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        let snapshot = next_json(&mut socket).await;
        assert_eq!(snapshot["type"], "snapshot");
        assert_eq!(snapshot["sessions"].as_array().unwrap().len(), 2);
        let mut cursor = snapshot["sequence"].as_u64().unwrap();
        let baseline = snapshot["sessions"].as_array().unwrap();
        if baseline
            .iter()
            .any(|row| row["enrichment"]["state"] == "pending")
        {
            // Status-first allows an independent status capture to publish
            // before Git inspection finishes. Establish the checked baseline
            // without treating a valid status-only delta as enrichment.
            let ready = tokio::time::timeout(Duration::from_secs(8), async {
                loop {
                    let message = next_session_update(&mut socket, &mut cursor).await;
                    if message["type"] != "session-status-delta" {
                        break message;
                    }
                    assert_eq!(message["removed"], json!([]), "{message}");
                    for row in message["changed"].as_array().unwrap() {
                        let original = baseline
                            .iter()
                            .find(|item| item["id"] == row["id"])
                            .unwrap();
                        assert_eq!(
                            row["enrichmentRevision"], original["enrichmentRevision"],
                            "{message}"
                        );
                    }
                }
            })
            .await
            .expect("initial enrichment deadline");
            assert_eq!(ready["type"], "session-enrichment-delta", "{ready}");
            let rows = ready["changed"].as_array().unwrap();
            assert_eq!(rows.len(), 2);
            assert!(rows.iter().all(|row| row["state"] != "pending"));
        }
        let unrelated_revision = &baseline
            .iter()
            .find(|row| row["id"] == "session-1")
            .unwrap()["enrichmentRevision"];
        let before = *state.updates.revisions.borrow();

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let oversized = " ".repeat(crate::http::session_handlers::MAX_ATTENTION_BODY_BYTES + 1);
        for (path, body, expected) in [
            (
                "/workspace/active-session",
                r#"{"sessionId":"session-0"}"#,
                StatusCode::OK,
            ),
            (
                "/sessions/session-0/attention",
                "{",
                StatusCode::BAD_REQUEST,
            ),
            (
                "/sessions/session-0/attention",
                r#"{"status":"invalid"}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                "/sessions/session-0/attention",
                &oversized,
                StatusCode::PAYLOAD_TOO_LARGE,
            ),
            ("/sessions/%FF/attention", "{}", StatusCode::BAD_REQUEST),
            (
                "/sessions/session-0/attention",
                r#"{"status":"waiting_for_input","source":"claude_hook","event":"Notification","notificationType":"permission_prompt","harnessSessionId":"fixture","promptHookGeneration":"fixture"}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                "/sessions/session-0/attention",
                r#"{"status":"waiting_for_input"}"#,
                StatusCode::OK,
            ),
            (
                "/sessions/session-0/attention",
                r#"{"status":"waiting_for_input"}"#,
                StatusCode::OK,
            ),
        ] {
            let status = client
                .post(format!("http://{address}{path}"))
                .header(
                    crate::http::api_auth::RENDERER_TOKEN_HEADER,
                    "fixture-token",
                )
                .header("content-type", "application/json")
                .body(body.to_owned())
                .send()
                .await
                .unwrap()
                .status();
            assert_eq!(status, expected, "{path}, body length {}", body.len());
            assert_eq!(
                state.updates.revisions.borrow().enrichment,
                before.enrichment,
                "{path}, body length {}",
                body.len()
            );
        }
        assert_ne!(
            state.updates.revisions.borrow().recommendations,
            before.recommendations
        );
        let attention = next_session_update(&mut socket, &mut cursor).await;
        assert_eq!(attention["type"], "session-status-delta");
        let rows = attention["changed"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], "session-0");
        assert_eq!(rows[0]["attention"], "needs_you");
        let mut revision = rows[0]["enrichmentRevision"].clone();
        assert_eq!(
            revision,
            snapshot["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"] == "session-0")
                .unwrap()["enrichmentRevision"]
        );

        for body in [
            json!({"status":"waiting_for_input", "cwd":moved}),
            json!({"status":"waiting_for_input", "planPath":plan_path}),
        ] {
            let response = client
                .post(format!("http://{address}/sessions/session-0/attention"))
                .header(
                    crate::http::api_auth::RENDERER_TOKEN_HEADER,
                    "fixture-token",
                )
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{body}");
            let changed_revision = loop {
                let msg = next_session_update(&mut socket, &mut cursor).await;
                let rows = msg["changed"].as_array().unwrap();
                assert!(
                    rows.iter().all(|row| row["id"] == "session-0"
                        || (row["revision"] == *unrelated_revision && row["state"] != "pending")),
                    "{msg}"
                );
                if msg["type"] == "session-status-delta" {
                    let row = &rows[0];
                    if row["enrichmentRevision"] != revision {
                        break row["enrichmentRevision"].clone();
                    }
                }
            };
            loop {
                let msg = next_session_update(&mut socket, &mut cursor).await;
                let rows = msg["changed"].as_array().unwrap();
                assert!(
                    rows.iter().all(|row| row["id"] == "session-0"
                        || (row["revision"] == *unrelated_revision && row["state"] != "pending")),
                    "{msg}"
                );
                if msg["type"] == "session-enrichment-delta" {
                    if let Some(row) = rows.iter().find(|row| {
                        row["id"] == "session-0"
                            && row["revision"] == changed_revision
                            && row["state"] != "pending"
                    }) {
                        if body.get("planPath").is_some() {
                            assert_eq!(row["data"]["hasOpenablePlan"], true);
                        }
                        break;
                    }
                }
            }
            revision = changed_revision;
        }

        let before = state.updates.revisions.borrow().enrichment;
        let unknown = client
            .post(format!("http://{address}/sessions/session-0/plan-path"))
            .header(
                crate::http::api_auth::RENDERER_TOKEN_HEADER,
                "fixture-token",
            )
            .header("content-type", "application/json")
            .body("{")
            .send()
            .await
            .unwrap();
        assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);
        assert_ne!(state.updates.revisions.borrow().enrichment, before);
        server.abort();
    }

    #[tokio::test]
    async fn negotiated_socket_receives_capability_and_status_only_updates() {
        use axum::http::header::{ORIGIN, SEC_WEBSOCKET_PROTOCOL};
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;

        let directory = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(directory.path());
        let metadata = seed_sessions(&state, directory.path(), 4);
        let access = crate::http::api_auth::ApiAccess::enforced("fixture-token".into());
        let (server, address) = serve(crate::build_router_with_access(state.clone(), access)).await;
        let mut url = url::Url::parse(&format!("ws://{address}/workspace/updates")).unwrap();
        url.query_pairs_mut()
            .append_pair("workspace", &directory.path().display().to_string())
            .append_pair("capability", "status-enrichment-v1");
        let mut request = url.as_str().into_client_request().unwrap();
        request
            .headers_mut()
            .insert(ORIGIN, "file://".parse().unwrap());
        request.headers_mut().insert(
            SEC_WEBSOCKET_PROTOCOL,
            "orkworks.v1, orkworks.token.fixture-token".parse().unwrap(),
        );
        let (mut socket, response) = tokio_tungstenite::connect_async(request).await.unwrap();
        assert_eq!(response.headers()[SEC_WEBSOCKET_PROTOCOL], "orkworks.v1");
        let snapshot = next_json(&mut socket).await;
        assert_eq!(snapshot["capability"], "status-enrichment-v1");
        let mut record = metadata
            .try_read_revisioned_session("session-1")
            .unwrap()
            .unwrap()
            .metadata;
        record.label = "Status only".into();
        metadata.write_session(&record);
        let mut cursor = snapshot["sequence"].as_u64().unwrap();
        loop {
            let message = next_json(&mut socket).await;
            if message["type"] == "heartbeat" {
                continue;
            }
            assert_eq!(message["base"], cursor);
            cursor += 1;
            assert_eq!(message["sequence"], cursor);
            if message["type"] == "session-status-delta" {
                assert!(message["changed"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|row| row.get("branch").is_none()));
                if message["changed"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row["label"] == "Status only")
                {
                    break;
                }
            }
        }
        server.abort();
    }

    #[tokio::test]
    async fn real_socket_publishes_changed_row_then_removal_without_full_retransmission() {
        let directory = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(directory.path());
        let root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let metadata = crate::metadata::MetadataStore::new(&root);
        for index in 0..32 {
            metadata.write_session(&crate::test_support::test_session_metadata(
                format!("session-{index}"),
                format!("History {index}"),
                directory.path().display().to_string(),
                "ended",
                "2026-10-24T10:00:00Z",
                "2026-10-24T10:00:00Z",
            ));
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = crate::build_router(state.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let mut url = url::Url::parse(&format!("ws://{address}/workspace/updates")).unwrap();
        url.query_pairs_mut()
            .append_pair("workspace", &directory.path().display().to_string());
        let (mut socket, _) = tokio_tungstenite::connect_async(url.as_str())
            .await
            .unwrap();
        let snapshot = next_json(&mut socket).await;
        assert_eq!(snapshot["type"], "snapshot");
        assert_eq!(snapshot["sessions"].as_array().unwrap().len(), 32);
        let invalidation = next_json(&mut socket).await;
        assert_eq!(invalidation["base"], snapshot["sequence"]);
        let mut changed = metadata
            .try_read_revisioned_session("session-7")
            .unwrap()
            .unwrap()
            .metadata;
        changed.label = "Updated one row".into();
        metadata.write_session(&changed); // Exercise the real native watcher, no manual dirty signal.
        let mut cursor = invalidation["sequence"].as_u64().unwrap();
        let delta = next_session_update(&mut socket, &mut cursor).await;
        assert_eq!(delta["type"], "sessions-delta");
        assert_eq!(delta["changed"].as_array().unwrap().len(), 1);
        assert_eq!(delta["changed"][0]["id"], "session-7");
        assert!(delta.to_string().len() < snapshot.to_string().len() / 4);
        {
            // Exercise removal publication without intentionally racing the strict
            // directory scan; incomplete reads are covered by the corruption case.
            let _projection = state.projection_lock.lock().unwrap();
            metadata.delete_session("session-7").unwrap();
        }
        let removal = next_session_update(&mut socket, &mut cursor).await;
        assert_eq!(removal["type"], "sessions-delta", "{removal}");
        assert_eq!(removal["removed"], json!(["session-7"]));
        assert_eq!(removal["changed"], json!([]));
        assert_eq!(removal["order"].as_array().unwrap().len(), 31);
        // A corrupt remembered record must close for recovery, never remove it.
        std::fs::write(root.join("sessions/session-8.json"), b"invalid json").unwrap();
        let unavailable = next_session_update(&mut socket, &mut cursor).await;
        assert_eq!(unavailable["type"], "unavailable");
        server.abort();
    }

    #[tokio::test]
    async fn socket_rejects_wrong_workspace_and_remote_origin_and_closes_after_replacement() {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let directory = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(directory.path());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = crate::build_router(state.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let wrong = format!("ws://{address}/workspace/updates?workspace=wrong");
        assert!(tokio_tungstenite::connect_async(&wrong).await.is_err());
        let mut url = url::Url::parse(&format!("ws://{address}/workspace/updates")).unwrap();
        url.query_pairs_mut()
            .append_pair("workspace", &directory.path().display().to_string());
        let mut request = url.as_str().into_client_request().unwrap();
        request
            .headers_mut()
            .insert("origin", "https://example.com".parse().unwrap());
        let error = tokio_tungstenite::connect_async(request).await.unwrap_err();
        assert!(
            matches!(error, tokio_tungstenite::tungstenite::Error::Http(response) if response.status() == 403)
        );
        let (mut socket, _) = tokio_tungstenite::connect_async(url.as_str())
            .await
            .unwrap();
        assert_eq!(next_json(&mut socket).await["type"], "snapshot");
        next_json(&mut socket).await;
        *state.workspace.lock().unwrap() = None;
        state.updates.sessions_changed();
        let closed = tokio::time::timeout(Duration::from_secs(5), socket.next())
            .await
            .unwrap();
        assert!(matches!(
            closed,
            None | Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_)))
        ));
        server.abort();
    }
    #[tokio::test]
    async fn established_directory_disappearance_is_unavailable_then_recreation_resynchronizes() {
        assert_directory_recovery(None).await;
    }

    #[tokio::test]
    async fn adaptive_socket_recovers_from_an_incomplete_session_read() {
        assert_directory_recovery(Some(split::CAPABILITY)).await;
    }

    async fn assert_directory_recovery(capability: Option<&str>) {
        let directory = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(directory.path());
        let root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let metadata = crate::metadata::MetadataStore::new(&root);
        metadata.write_session(&crate::test_support::test_session_metadata(
            "retained",
            "Retained history",
            directory.path().display().to_string(),
            "ended",
            "2026-10-24T10:00:00Z",
            "2026-10-24T10:00:00Z",
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = crate::build_router(state.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let mut url = url::Url::parse(&format!("ws://{address}/workspace/updates")).unwrap();
        url.query_pairs_mut()
            .append_pair("workspace", &directory.path().display().to_string());
        if let Some(capability) = capability {
            url.query_pairs_mut()
                .append_pair("capability", capability)
                .append_pair("snapshot", split::STATUS_FIRST);
        }
        let (mut socket, _) = tokio_tungstenite::connect_async(url.as_str())
            .await
            .unwrap();
        assert_eq!(
            next_json(&mut socket).await["sessions"][0]["id"],
            "retained"
        );
        if capability.is_none() {
            next_json(&mut socket).await;
        }
        std::fs::rename(root.join("sessions"), root.join("sessions-replacing")).unwrap();
        // Both transports must reject this incomplete directory, not publish an empty list.
        assert!(SessionProjection::new(state.clone()).list().is_err());
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let message = next_json(&mut socket).await;
                if message["type"] == "unavailable" {
                    break;
                }
                assert_ne!(message["type"], "snapshot");
                assert!(message["removed"].as_array().is_none_or(Vec::is_empty));
            }
        })
        .await
        .unwrap();
        std::fs::rename(root.join("sessions-replacing"), root.join("sessions")).unwrap();
        let (mut recovered, _) = tokio_tungstenite::connect_async(url.as_str())
            .await
            .unwrap();
        let snapshot = next_json(&mut recovered).await;
        assert_eq!(snapshot["type"], "snapshot");
        assert_eq!(snapshot["sessions"][0]["id"], "retained");
        server.abort();
    }
}
