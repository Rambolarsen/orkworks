//! Negotiated display updates. The legacy stream and authoritative REST path
//! remain independent. A watch value bounds backlog to one current display.
use super::*;
use crate::session_projection::{LocationInputs, StreamProjection};
use serde::Serialize;
use tokio::task::JoinHandle;

pub(super) const CAPABILITY: &str = "status-enrichment-v1";
pub(super) const STATUS_FIRST: &str = "status-first";
const FIELDS: &[&str] = &[
    "cwd",
    "worktreeBinding",
    "gitContextSource",
    "repoRoot",
    "branch",
    "dirty",
    "changedFiles",
    "lineChanges",
    "isWorktree",
    "conflictWarning",
    "recommendation",
    "hasOpenablePlan",
    "planDocuments",
];
const ENRICHMENT_INTERVAL: Duration = Duration::from_secs(5);
const IDLE_ENRICHMENT_INTERVAL: Duration = Duration::from_secs(30);
const OUTPUT_ACTIVITY_WINDOW: Duration = Duration::from_secs(10);
const STATUS_INTERVAL: Duration = Duration::from_secs(2);
const MAX_CONSECUTIVE_STALE_INSPECTIONS: usize = 3;
type Job = JoinHandle<Result<StreamProjection, crate::session_projection::ProjectionError>>;

// A periodic deadline is anchored to the last start, never to each output
// event. Quiet workspaces retain reconciliation without five-second scans.
fn inspection_deadline(
    last_started: tokio::time::Instant,
    last_output_change: Option<tokio::time::Instant>,
    now: tokio::time::Instant,
) -> tokio::time::Instant {
    let active = last_output_change
        .is_some_and(|last| now.saturating_duration_since(last) < OUTPUT_ACTIVITY_WINDOW);
    last_started
        + if active {
            ENRICHMENT_INTERVAL
        } else {
            IDLE_ENRICHMENT_INTERVAL
        }
}

#[derive(Clone)]
struct Owner {
    workspace: String,
    root: PathBuf,
    generation: u64,
    documents: Arc<crate::branch_documents_store::Store>,
}
impl Owner {
    fn current(&self, state: &AppState) -> bool {
        let generation = state.updates.revisions.borrow().workspace;
        generation == self.generation
            && state.workspace.lock().unwrap().as_ref().is_some_and(|ws| {
                ws.path.to_string_lossy() == self.workspace
                    && ws.metadata.root_path() == self.root
                    && Arc::ptr_eq(&self.documents, &ws.metadata.branch_documents)
            })
    }

    fn validates_capture(
        &self,
        state: &AppState,
        generation: (u64, u64),
        validate_locations: impl FnOnce() -> bool,
    ) -> bool {
        let _fence =
            state.lock_projection_fence(crate::input_fence_metrics::FenceHolder::WorkspaceUpdates);
        // Reject a superseded capture before doing per-row filesystem checks.
        // Recheck after validation as revisions can advance while it runs.
        let generation_matches =
            || generation == state.updates.revisions.borrow().inspection_generation();
        self.current(state) && generation_matches() && validate_locations() && generation_matches()
    }
}

pub(super) struct Shared {
    owner: Owner,
    sender: watch::Sender<Option<Arc<Display>>>,
    status_requests: watch::Sender<u64>,
}

#[derive(Serialize)]
struct EnrichmentData<'a> {
    cwd: &'a str,
    #[serde(rename = "worktreeBinding", skip_serializing_if = "Option::is_none")]
    worktree_binding: Option<&'a crate::session_location::WorktreeBinding>,
    #[serde(rename = "gitContextSource", skip_serializing_if = "Option::is_none")]
    git_context_source: Option<crate::session_location::GitLocationSource>,
    #[serde(rename = "repoRoot")]
    repo_root: Option<&'a str>,
    branch: Option<&'a str>,
    dirty: Option<bool>,
    #[serde(rename = "changedFiles")]
    changed_files: Option<usize>,
    #[serde(rename = "lineChanges", skip_serializing_if = "Option::is_none")]
    line_changes: Option<crate::git::LineChanges>,
    #[serde(rename = "isWorktree")]
    is_worktree: Option<bool>,
    #[serde(rename = "conflictWarning")]
    conflict_warning: Option<&'a str>,
    recommendation: Option<&'a str>,
    #[serde(rename = "hasOpenablePlan", skip_serializing_if = "Option::is_none")]
    has_openable_plan: Option<bool>,
    #[serde(rename = "planDocuments", skip_serializing_if = "Option::is_none")]
    plan_documents: Option<&'a crate::branch_documents::Projection>,
}

impl<'a> EnrichmentData<'a> {
    fn from_info(info: &'a crate::session_types::SessionInfo) -> Self {
        Self {
            cwd: &info.cwd,
            worktree_binding: info.worktree_binding.as_ref(),
            git_context_source: info.git_context_source,
            repo_root: info.repo_root.as_deref(),
            branch: info.branch.as_deref(),
            dirty: info.dirty,
            changed_files: info.changed_files,
            line_changes: info.line_changes,
            is_worktree: info.is_worktree,
            conflict_warning: info.conflict_warning.as_deref(),
            recommendation: info.recommendation.as_deref(),
            has_openable_plan: info.has_openable_plan,
            plan_documents: info.plan_documents.as_ref(),
        }
    }
}

#[derive(Clone, Default)]
struct Display {
    status: Vec<Arc<Value>>,
    enrichment: HashMap<String, Arc<Value>>,
    recommendations: u64,
    captured_request: Option<u64>,
    captured_generation: (u64, u64),
    last_output_change: Option<tokio::time::Instant>,
}
fn key(prepared: &StreamProjection, id: &str, epoch: u64) -> String {
    use sha2::{Digest, Sha256};
    let input = format!(
        "{epoch}:{:?}:{:?}",
        prepared.locations.get(id),
        prepared.plans.get(id)
    );
    hex::encode(Sha256::digest(input.as_bytes()))
}
#[cfg(test)]
thread_local! {
    static STATUS_SERIALIZATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
fn status_row(
    info: &crate::session_types::SessionInfo,
    prepared: &StreamProjection,
    epoch: u64,
) -> Value {
    #[cfg(test)]
    STATUS_SERIALIZATIONS.with(|count| count.set(count.get() + 1));
    let mut row = serde_json::to_value(info).expect("session serializes");
    for field in FIELDS {
        row.as_object_mut().unwrap().remove(*field);
    }
    row["enrichmentRevision"] = json!(key(prepared, &info.id, epoch));
    row
}

struct ArchivedStatusRow {
    info: crate::session_types::SessionInfo,
    location: Option<Option<LocationInputs>>,
    plan: Option<Option<crate::metadata::PlanReference>>,
    epoch: u64,
    row: Arc<Value>,
}

fn pending(row: &Value) -> Arc<Value> {
    Arc::new(json!({"id":row["id"], "revision":row["enrichmentRevision"],
        "data":{"cwd":""}, "state":"pending", "checkedAt":null}))
}
fn pending_entry(entry: &Value) -> Arc<Value> {
    Arc::new(json!({"id":entry["id"], "revision":entry["revision"],
        "data":{"cwd":""}, "state":"pending", "checkedAt":null}))
}
impl Display {
    fn admits_snapshot(&self, required_status: u64, current_generation: (u64, u64)) -> bool {
        self.captured_generation == current_generation
            && self
                .captured_request
                .is_some_and(|revision| revision >= required_status)
    }

    fn enrichment_checked(&self) -> bool {
        self.enrichment
            .values()
            .all(|row| row["state"] != "pending")
    }

    // Membership comes only from the current status capture, never a late scan.
    fn status(
        &mut self,
        prepared: &StreamProjection,
        epoch: u64,
        archived_status: &mut HashMap<String, ArchivedStatusRow>,
    ) -> bool {
        let previous: HashMap<_, _> = self
            .status
            .iter()
            .map(|row| (row["id"].as_str().unwrap(), row))
            .collect();
        // Rebuild membership from the authorized capture. Old archives that
        // were restored or removed cannot persist in the publisher cache.
        let mut previous_archives = std::mem::take(archived_status);
        archived_status.reserve(previous_archives.len());
        let next: Vec<_> = prepared
            .infos
            .iter()
            .map(|info| {
                let archived = info.organization.session_state
                    == Some(crate::session_archive::SessionState::Archived);
                let location = prepared.locations.get(&info.id);
                let plan = prepared.plans.get(&info.id);
                if archived {
                    if let Some(cached) = previous_archives.remove(&info.id).filter(|cached| {
                        cached.info == *info
                            && cached.epoch == epoch
                            && cached.location.as_ref() == location
                            && cached.plan.as_ref() == plan
                    }) {
                        let row = Arc::clone(&cached.row);
                        archived_status.insert(info.id.clone(), cached);
                        return row;
                    }
                }
                let row = status_row(info, prepared, epoch);
                let row = match previous.get(info.id.as_str()) {
                    Some(old) if old.as_ref() == &row => Arc::clone(old),
                    _ => Arc::new(row),
                };
                if archived {
                    archived_status.insert(
                        info.id.clone(),
                        ArchivedStatusRow {
                            info: info.clone(),
                            location: location.cloned(),
                            plan: plan.cloned(),
                            epoch,
                            row: Arc::clone(&row),
                        },
                    );
                }
                row
            })
            .collect();
        if next.iter().any(|row| {
            row["lastOutputAt"].as_str().is_some()
                && previous
                    .get(row["id"].as_str().unwrap())
                    .is_some_and(|old| {
                        !Arc::ptr_eq(old, row) && old["lastOutputAt"] != row["lastOutputAt"]
                    })
        }) {
            self.last_output_change = Some(tokio::time::Instant::now());
        }
        let mut invalidated = false;
        let mut enrichment = HashMap::with_capacity(next.len());
        for row in &next {
            let id = row["id"].as_str().unwrap();
            let value = self
                .enrichment
                .get(id)
                .filter(|value| value["revision"] == row["enrichmentRevision"])
                .cloned()
                .unwrap_or_else(|| {
                    invalidated = true;
                    pending(row)
                });
            enrichment.insert(id.to_owned(), value);
        }
        self.status = next;
        self.enrichment = enrichment;
        invalidated
    }
    fn inspect(&mut self, prepared: &StreamProjection, epoch: u64, checked_at: u64) {
        for info in &prepared.infos {
            let Some(current) = self.enrichment.get_mut(&info.id) else {
                continue;
            };
            if current["revision"] != key(prepared, &info.id, epoch) {
                continue;
            }
            let data = serde_json::to_value(EnrichmentData::from_info(info))
                .expect("enrichment serializes");
            let availability = if (info.worktree_binding.is_some() && info.repo_root.is_none())
                || info
                    .plan_documents
                    .as_ref()
                    .is_some_and(|documents| documents.notice.is_some())
            {
                "unavailable"
            } else {
                "ready"
            };
            let next_value = json!({"id": info.id, "revision": current["revision"],
                "data":data, "state":availability, "checkedAt":checked_at});
            if current.as_ref() != &next_value {
                *current = Arc::new(next_value);
            }
        }
    }
    fn rows(&self, now: u64) -> Vec<Value> {
        self.status
            .iter()
            .map(|status| {
                let mut row = status.as_ref().clone();
                let enrichment = &self.enrichment[status["id"].as_str().unwrap()];
                row.as_object_mut()
                    .unwrap()
                    .extend(enrichment["data"].as_object().unwrap().clone());
                let freshness = match (
                    enrichment["state"].as_str().unwrap(),
                    enrichment["checkedAt"].as_u64(),
                ) {
                    ("ready", Some(checked_at)) if now.saturating_sub(checked_at) >= 5_000 => {
                        "stale"
                    }
                    (freshness, _) => freshness,
                };
                row["enrichment"] = json!({"state":freshness, "checkedAt":enrichment["checkedAt"]});
                row
            })
            .collect()
    }
}
fn launch(state: &Arc<AppState>, enrich: bool) -> Job {
    #[cfg(test)]
    if enrich {
        state
            .updates
            .inspections
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        crate::session_projection::SessionProjection::new(state).stream_projection(enrich)
    })
}
fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn subscribe_shared(
    state: Arc<AppState>,
    workspace: String,
    root: PathBuf,
) -> Option<(Owner, u64, watch::Receiver<Option<Arc<Display>>>)> {
    subscribe_shared_with_watcher(state, workspace, root, watch_metadata)
}

fn subscribe_shared_with_watcher(
    state: Arc<AppState>,
    workspace: String,
    root: PathBuf,
    watch: impl Fn(&Path, &Path, UpdateHub) -> notify::Result<notify::RecommendedWatcher>
        + Send
        + 'static,
) -> Option<(Owner, u64, watch::Receiver<Option<Arc<Display>>>)> {
    let mut shared = state.updates.shared.lock().unwrap();
    if let Some(existing) = shared.as_ref().filter(|entry| {
        entry.owner.workspace == workspace
            && entry.owner.root == root
            && entry.owner.current(&state)
    }) {
        // This wakes only the shared adaptive publisher. Legacy streams and
        // outstanding inspections continue to observe actual workspace changes.
        let mut required = 0;
        existing.status_requests.send_modify(|revision| {
            *revision = revision.wrapping_add(1);
            required = *revision;
        });
        return Some((
            existing.owner.clone(),
            required,
            existing.sender.subscribe(),
        ));
    }
    let documents = {
        let current = state.workspace.lock().unwrap();
        let current = current.as_ref()?;
        if current.path.to_string_lossy() != workspace || current.metadata.root_path() != root {
            return None;
        }
        current.metadata.branch_documents.clone()
    };
    let owner = Owner {
        workspace,
        root,
        generation: state.updates.revisions.borrow().workspace,
        documents,
    };
    let (sender, receiver) = watch::channel(None);
    let (status_requests, requests) = watch::channel(1);
    *shared = Some(Shared {
        owner: owner.clone(),
        sender: sender.clone(),
        status_requests,
    });
    tokio::spawn(publish(
        state.clone(),
        owner.clone(),
        sender,
        requests,
        watch,
    ));
    Some((owner, 1, receiver))
}

async fn publish(
    state: Arc<AppState>,
    owner: Owner,
    sender: watch::Sender<Option<Arc<Display>>>,
    mut requests: watch::Receiver<u64>,
    watch: impl Fn(&Path, &Path, UpdateHub) -> notify::Result<notify::RecommendedWatcher>,
) {
    let mut revisions = state.updates.subscribe();
    let global = crate::taskmaster::assessment_access::runtime_for(&state)
        .root_path()
        .to_owned();
    let mut watcher = watch(&owner.root, &global, state.updates.clone()).ok();
    let mut consumed = *revisions.borrow_and_update();
    let mut display = Display::default();
    let mut archived_status = HashMap::new();
    let mut consumed_request = *requests.borrow_and_update();
    let mut status: Option<Job> = None;
    let mut status_generation = consumed.inspection_generation();
    let mut status_request = consumed_request;
    let mut inspection: Option<Job> = None;
    let mut inspection_generation = consumed.inspection_generation();
    let mut inspection_started = now_millis();
    let mut next_status = tokio::time::Instant::now();
    let mut last_inspection = tokio::time::Instant::now();
    let mut reconcile = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut status_dirty = true;
    let mut inspection_dirty = true;
    let mut publish_dirty = false;
    let mut consecutive_stale_inspections: usize = 0;
    loop {
        if !owner.current(&state) {
            break;
        }
        let current = *revisions.borrow_and_update();
        if current.enrichment != consumed.enrichment {
            // Known mutation/unknown scope invalidates all until a new status
            // capture establishes new revision keys. Do not publish old paths.
            for value in display.enrichment.values_mut() {
                *value = pending_entry(value);
            }
            inspection_dirty = true;
            status_dirty = true;
            publish_dirty = true;
        }
        let requested = *requests.borrow_and_update();
        if current.session_inputs != consumed.session_inputs {
            // Capture changed row keys before launching a new inspection;
            // the status diff will mark only mismatched rows pending.
            next_status = tokio::time::Instant::now();
        }
        if current.sessions != consumed.sessions || requested != consumed_request {
            status_dirty = true;
        }
        consumed_request = requested;
        let now = tokio::time::Instant::now();
        let reconcile_due = now >= reconcile;
        if reconcile_due {
            status_dirty = true;
            reconcile = now + Duration::from_secs(30);
        }
        if reconcile_due || current.watcher != consumed.watcher {
            watcher = watch(&owner.root, &global, state.updates.clone()).ok();
        }
        if reconcile_due || current.recommendations != consumed.recommendations {
            // Keep the published revision independent so a missed watcher
            // notification still gives connected clients a chance to refresh.
            display.recommendations = display.recommendations.wrapping_add(1);
            publish_dirty = true;
        }
        consumed = current;
        if display.captured_request.is_some() && publish_dirty {
            sender.send_replace(Some(Arc::new(display.clone())));
            publish_dirty = false;
        }
        if status.is_none() && status_dirty && now >= next_status {
            status_generation = current.inspection_generation();
            status_request = requested;
            status = Some(launch(&state, false));
            status_dirty = false;
            next_status = now + STATUS_INTERVAL;
        }
        let next_inspection = inspection_deadline(last_inspection, display.last_output_change, now);
        // Publish the initial complete status capture before starting Git work.
        let can_inspect = display.captured_request.is_some()
            && display.captured_generation.1 == current.session_inputs
            && inspection.is_none();
        if can_inspect && (inspection_dirty || now >= next_inspection) {
            inspection = Some(launch(&state, true));
            inspection_dirty = false;
            inspection_generation = current.inspection_generation();
            inspection_started = now_millis();
            last_inspection = now;
        }
        // Only armed deadlines participate; a running task cannot cause a busy loop.
        let status_deadline = if status.is_none() && status_dirty {
            next_status
        } else {
            reconcile
        };
        let inspect_deadline = if can_inspect && inspection.is_none() {
            next_inspection
        } else {
            reconcile
        };
        let deadline = reconcile.min(status_deadline).min(inspect_deadline);
        tokio::select! {
            _ = sender.closed() => break,
            changed = revisions.changed() => { if changed.is_err() { break; } },
            requested = requests.changed() => { if requested.is_err() { break; } },
            _ = tokio::time::sleep_until(deadline) => {},
            result = async { status.as_mut().unwrap().await }, if status.is_some() => {
                status = None;
                let Ok(Ok(prepared)) = result else { break; };
                if !owner.current(&state) { break; }
                // The capture happened before this await. Dirty inputs are checked
                // again under the same admission fence off the async worker thread,
                // and the fence is dropped before serializing display rows.
                let validate_state = state.clone();
                let validate_owner = owner.clone();
                let (valid, prepared) = match tokio::task::spawn_blocking(move || {
                    let valid = validate_owner.validates_capture(&validate_state, status_generation, || {
                        LocationInputs::matches_captured(&validate_state, &prepared.locations)
                    });
                    (valid, prepared)
                })
                .await
                {
                    Ok(pair) => pair,
                    Err(_) => break,
                };
                if !owner.current(&state) { break; }
                if !valid {
                    status_dirty = true; continue;
                }
                inspection_dirty |= display.status(&prepared, status_generation.0, &mut archived_status);
                display.captured_request = Some(status_request);
                display.captured_generation = status_generation;
                publish_dirty = true;
            },
            result = async { inspection.as_mut().unwrap().await }, if inspection.is_some() => {
                inspection = None;
                if !owner.current(&state) { break; }
                match result {
                    Ok(Ok(prepared)) => {
                        let validate_state = state.clone();
                        let validate_owner = owner.clone();
                        let (valid, prepared) = match tokio::task::spawn_blocking(move || {
                            let valid = validate_owner.validates_capture(&validate_state, inspection_generation, || {
                                LocationInputs::matches_captured(&validate_state, &prepared.locations)
                            });
                            (valid, prepared)
                        })
                        .await
                        {
                            Ok(pair) => pair,
                            Err(_) => break,
                        };
                        if !owner.current(&state) { break; }
                        if valid {
                            consecutive_stale_inspections = 0;
                            display.inspect(&prepared, inspection_generation.0, inspection_started);
                            publish_dirty = true;
                        } else {
                            inspection_dirty = true;
                            status_dirty = true;
                        }
                    }
                    Ok(Err(error))
                        if error.is_transient_location_change()
                            && consecutive_stale_inspections < MAX_CONSECUTIVE_STALE_INSPECTIONS =>
                    {
                        consecutive_stale_inspections += 1;
                        tracing::debug!(
                            attempt = consecutive_stale_inspections,
                            "retrying workspace stream inspection after transient session location change"
                        );
                        inspection_dirty = true;
                        status_dirty = true;
                    }
                    _ => break,
                }
            },
        }
    }
    // spawn_blocking cannot be interrupted; dropping joins detaches computation,
    // but its captured owner can no longer publish to any subscriber.
    drop(watcher);
    let mut shared = state.updates.shared.lock().unwrap();
    if shared
        .as_ref()
        .is_some_and(|entry| entry.sender.same_channel(&sender))
    {
        *shared = None;
    }
}

pub(super) async fn run(
    mut socket: WebSocket,
    state: Arc<AppState>,
    workspace: String,
    root: PathBuf,
    status_first: bool,
) {
    let Some((owner, required_status, mut updates)) =
        subscribe_shared(state.clone(), workspace.clone(), root)
    else {
        return;
    };
    let mut baseline: Option<Arc<Display>> = None;
    let mut sequence = 0_u64;
    let mut heartbeat = tokio::time::interval(Duration::from_secs(10));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    heartbeat.tick().await;
    loop {
        if baseline.is_none() && !owner.current(&state) {
            break;
        }
        let next = updates.borrow_and_update().clone();
        if let Some(next) = next.filter(|next| {
            let revisions = *state.updates.revisions.borrow();
            if baseline.is_some() {
                return next.captured_generation.1 == revisions.session_inputs;
            }
            revisions.workspace == owner.generation
                && next.admits_snapshot(required_status, revisions.inspection_generation())
                && (status_first || next.enrichment_checked())
        }) {
            let mut messages = Vec::new();
            if let Some(old) = &baseline {
                if let Some(mut delta) = session_delta(&old.status, &next.status) {
                    delta["type"] = json!("session-status-delta");
                    messages.push(delta);
                }
                let changed: Vec<&Value> = next
                    .status
                    .iter()
                    .filter_map(|row| {
                        let id = row["id"].as_str().unwrap();
                        let value = &next.enrichment[id];
                        (!old
                            .enrichment
                            .get(id)
                            .is_some_and(|prev| Arc::ptr_eq(prev, value) || prev == value))
                        .then_some(value.as_ref())
                    })
                    .collect();
                if !changed.is_empty() {
                    messages.push(json!({"type":"session-enrichment-delta", "changed":changed}));
                }
                if old.recommendations != next.recommendations {
                    messages.push(json!({"type":"recommendations-invalidated"}));
                }
            } else {
                messages.push(
                    json!({"type":"snapshot", "capability":CAPABILITY, "sessions":next.rows(now_millis())}),
                );
            }
            for mut message in messages {
                if baseline.is_some() {
                    message["base"] = json!(sequence);
                    sequence += 1;
                }
                message["version"] = json!(1);
                message["instance"] = json!(state.updates.instance);
                message["workspace"] = json!(workspace);
                message["generation"] = json!(owner.generation);
                message["sequence"] = json!(sequence);
                if !send(&mut socket, message).await {
                    return;
                }
            }
            baseline = Some(next);
        }
        tokio::select! {
            changed = updates.changed() => { if changed.is_err() { let _ = send(&mut socket, json!({"type":"unavailable"})).await; break; } },
            _ = heartbeat.tick() => { if !send(&mut socket, json!({"type":"heartbeat"})).await { break; } },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) if text == "refresh" => state.updates.sessions_changed(),
                Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => {},
                _ => break,
            },
        }
    }
    let _ = socket.close().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn fixture() -> (
        tempfile::TempDir,
        Arc<AppState>,
        crate::metadata::MetadataStore,
    ) {
        fixture_with_layout(32, 1)
    }

    fn fixture_with_layout(
        rows: usize,
        repositories: usize,
    ) -> (
        tempfile::TempDir,
        Arc<AppState>,
        crate::metadata::MetadataStore,
    ) {
        let dir = tempfile::tempdir().unwrap();
        git2::Repository::init(dir.path()).unwrap();
        let mut roots = vec![dir.path().to_path_buf()];
        for n in 1..repositories {
            let root = dir.path().join(format!("repo-{n}"));
            git2::Repository::init(&root).unwrap();
            roots.push(root);
        }
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let root = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path();
        let metadata = crate::metadata::MetadataStore::new(&root);
        for n in 0..rows {
            let mut record = crate::test_support::test_session_metadata(
                format!("row-{n}"),
                format!("Row {n}"),
                dir.path().display().to_string(),
                "ended",
                "2026-10-24T10:00:00Z",
                "2026-10-24T10:00:00Z",
            );
            record.cwd = roots[n % roots.len()].display().to_string();
            metadata.write_session(&record);
        }
        (dir, state, metadata)
    }
    fn block_inspection(
        state: &AppState,
    ) -> (
        tokio::sync::oneshot::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        *store.before_scan.lock().unwrap() = Some(Box::new(move || {
            let _ = entered_tx.send(());
            let _ = release_rx.recv_timeout(Duration::from_secs(15));
        }));
        (entered_rx, release_tx)
    }

    fn adaptive_url(
        address: std::net::SocketAddr,
        workspace: &Path,
        status_first: bool,
    ) -> url::Url {
        let mut url = url::Url::parse(&format!("ws://{address}/workspace/updates")).unwrap();
        url.query_pairs_mut()
            .append_pair("workspace", workspace.to_str().unwrap())
            .append_pair("capability", CAPABILITY);
        if status_first {
            url.query_pairs_mut().append_pair("snapshot", STATUS_FIRST);
        }
        url
    }

    async fn display_where(
        rx: &mut watch::Receiver<Option<Arc<Display>>>,
        predicate: impl Fn(&Display) -> bool,
    ) -> Arc<Display> {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let Some(display) = rx.borrow_and_update().clone() {
                    if predicate(&display) {
                        return display;
                    }
                }
                rx.changed().await.unwrap();
            }
        })
        .await
        .expect("publisher made progress")
    }
    #[tokio::test]
    async fn periodic_reconciliation_invalidates_recommendations_without_a_watcher_event() {
        let (dir, state, metadata) = fixture_with_layout(0, 1);
        let watch_attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let attempts = watch_attempts.clone();
        // Simulate the unavailable native watcher explicitly. A real FSEvents
        // subscription may deliver queued fixture setup notifications after
        // the initial snapshot, even though the test performs no new writes.
        let (_, required, mut rx) = subscribe_shared_with_watcher(
            state.clone(),
            dir.path().to_string_lossy().into_owned(),
            metadata.root_path(),
            move |_, _, _| {
                attempts.fetch_add(1, Ordering::SeqCst);
                Err(notify::Error::generic("fixture watcher unavailable"))
            },
        )
        .unwrap();
        let initial = display_where(&mut rx, |display| {
            display.captured_request == Some(required)
        })
        .await;
        let producer_revision = state.updates.revisions.borrow().recommendations;
        assert_eq!(watch_attempts.load(Ordering::SeqCst), 1);

        // Arm the publisher on real time, then advance its existing quiet
        // workspace deadline without making any metadata changes.
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(30)).await;
        tokio::time::resume();
        let periodic = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let display = rx.borrow_and_update().clone().unwrap();
                if display.recommendations != initial.recommendations {
                    break display;
                }
                rx.changed().await.unwrap();
            }
        })
        .await
        .expect("periodic reconciliation should invalidate recommendations");
        assert_eq!(watch_attempts.load(Ordering::SeqCst), 2);
        assert_eq!(
            state.updates.revisions.borrow().recommendations,
            producer_revision
        );

        state.updates.recommendations_changed();
        display_where(&mut rx, |display| {
            display.recommendations != periodic.recommendations
        })
        .await;
    }

    #[test]
    fn a_mutation_after_status_capture_blocks_first_snapshot_admission() {
        let (_dir, state, _) = fixture();
        let mut display = Display::default();
        display.captured_request = Some(1);
        let captured = state.updates.revisions.borrow().inspection_generation();
        display.captured_generation = captured;
        assert!(display.admits_snapshot(1, captured));
        state.updates.output_changed();
        assert!(
            display.admits_snapshot(1, state.updates.revisions.borrow().inspection_generation())
        );
        assert!(!display.admits_snapshot(2, captured));

        state.updates.session_inputs_changed();
        let scoped = state.updates.revisions.borrow().inspection_generation();
        assert_eq!(scoped.0, captured.0);
        assert!(!display.admits_snapshot(1, scoped));

        state.updates.sessions_changed();
        let superseding = state.updates.revisions.borrow().inspection_generation();
        assert!(!display.admits_snapshot(1, superseding));
    }

    fn fixture_owner(state: &AppState) -> Owner {
        let workspace = state.workspace.lock().unwrap();
        let workspace = workspace.as_ref().unwrap();
        Owner {
            workspace: workspace.path.to_string_lossy().into_owned(),
            root: workspace.metadata.root_path(),
            generation: state.updates.revisions.borrow().workspace,
            documents: workspace.metadata.branch_documents.clone(),
        }
    }

    #[test]
    fn obsolete_capture_skips_location_validation() {
        let (_dir, state, _) = fixture();
        let owner = fixture_owner(&state);
        let prepared = crate::session_projection::SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap();
        for mutate in [
            UpdateHub::session_inputs_changed,
            UpdateHub::sessions_changed,
        ] {
            let generation = state.updates.revisions.borrow().inspection_generation();
            mutate(&state.updates);
            let mut validated = false;
            assert!(!owner.validates_capture(&state, generation, || {
                validated = true;
                LocationInputs::matches_captured(&state, &prepared.locations)
            }));
            assert!(
                !validated,
                "known obsolete capture must skip fresh location validation"
            );
        }
    }

    #[test]
    fn eligible_capture_validates_locations_and_rechecks_generation() {
        let (dir, state, metadata) = fixture();
        let owner = fixture_owner(&state);
        let prepared = crate::session_projection::SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap();
        let generation = state.updates.revisions.borrow().inspection_generation();

        state.updates.output_changed();
        let mut validated = false;
        assert!(owner.validates_capture(&state, generation, || {
            validated = true;
            LocationInputs::matches_captured(&state, &prepared.locations)
        }));
        assert!(validated);

        let mut record = metadata
            .try_read_revisioned_session("row-0")
            .unwrap()
            .unwrap()
            .metadata;
        record.cwd = dir.path().join("changed").display().to_string();
        metadata.write_session(&record);
        assert!(!owner.validates_capture(&state, generation, || {
            LocationInputs::matches_captured(&state, &prepared.locations)
        }));

        let prepared = crate::session_projection::SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap();
        let mut validated = false;
        assert!(!owner.validates_capture(&state, generation, || {
            validated = true;
            assert!(LocationInputs::matches_captured(
                &state,
                &prepared.locations
            ));
            state.updates.session_inputs_changed();
            true
        }));
        assert!(validated);
    }

    #[test]
    fn periodic_deadline_tracks_output_activity_without_postponing_work() {
        let start = tokio::time::Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        assert_eq!(inspection_deadline(start, None, at(4)), at(30));
        assert_eq!(inspection_deadline(start, Some(at(2)), at(2)), at(5));
        assert_eq!(inspection_deadline(start, Some(at(4)), at(4)), at(5));
        assert_eq!(inspection_deadline(at(5), Some(at(4)), at(13)), at(10));
        assert_eq!(inspection_deadline(at(5), Some(at(4)), at(14)), at(35));
        assert!(inspection_deadline(at(5), Some(at(20)), at(20)) <= at(20));
        assert_eq!(inspection_deadline(at(20), Some(at(20)), at(20)), at(25));
    }

    #[test]
    fn only_new_output_on_existing_rows_selects_the_active_cadence() {
        let (_dir, state, _) = fixture();
        let mut prepared = crate::session_projection::SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap();
        prepared.infos[0].last_output_at = Some("2026-11-19T10:00:00Z".into());
        let mut display = Display::default();
        display.status(&prepared, 0, &mut HashMap::new());
        assert!(
            display.last_output_change.is_none(),
            "history is not activity"
        );
        prepared.infos[0].label = "Changed metadata".into();
        display.status(&prepared, 0, &mut HashMap::new());
        assert!(display.last_output_change.is_none());
        prepared.infos[0].last_output_at = Some("2026-11-19T10:00:02Z".into());
        display.status(&prepared, 0, &mut HashMap::new());
        assert!(display.last_output_change.is_some());
    }

    #[test]
    fn unchanged_archived_status_skips_serialization_but_changed_inputs_refresh_the_row() {
        use crate::{
            metadata::{PlanReference, PlanSource},
            session_archive::SessionState,
        };

        let (_dir, state, _) = fixture();
        let mut prepared = crate::session_projection::SessionProjection::new(state)
            .stream_projection(false)
            .unwrap();
        prepared.infos.truncate(1);
        prepared.infos[0].organization.session_state = Some(SessionState::Archived);
        let id = prepared.infos[0].id.clone();
        let mut display = Display::default();
        let mut archived_status = HashMap::new();
        display.status(&prepared, 0, &mut archived_status);
        let first = display.status[0].clone();

        STATUS_SERIALIZATIONS.with(|count| count.set(0));
        display.status(&prepared, 0, &mut archived_status);
        assert_eq!(STATUS_SERIALIZATIONS.with(|count| count.get()), 0);
        assert!(Arc::ptr_eq(&first, &display.status[0]));

        prepared.infos[0].label = "Renamed archive".into();
        display.status(&prepared, 0, &mut archived_status);
        assert_eq!(display.status[0]["label"], "Renamed archive");
        assert_eq!(
            display.status[0]["enrichmentRevision"],
            first["enrichmentRevision"]
        );

        let old_revision = display.status[0]["enrichmentRevision"].clone();
        prepared.plans.insert(
            id.clone(),
            Some(PlanReference {
                worktree_root: None,
                relative_path: "plans/new.md".into(),
                source: PlanSource::UserSelected,
            }),
        );
        assert!(display.status(&prepared, 0, &mut archived_status));
        assert_ne!(display.status[0]["enrichmentRevision"], old_revision);
        assert_eq!(display.enrichment[&id]["state"], "pending");

        let old_revision = display.status[0]["enrichmentRevision"].clone();
        assert!(prepared.locations.remove(&id).is_some());
        assert!(display.status(&prepared, 0, &mut archived_status));
        assert_ne!(display.status[0]["enrichmentRevision"], old_revision);

        let old_revision = display.status[0]["enrichmentRevision"].clone();
        assert!(display.status(&prepared, 1, &mut archived_status));
        assert_ne!(display.status[0]["enrichmentRevision"], old_revision);

        prepared.infos.clear();
        display.status(&prepared, 1, &mut archived_status);
        assert!(display.status.is_empty());
        assert!(archived_status.is_empty());
    }

    // Keep virtual time fixed while blocking filesystem captures complete. A
    // real deadline bounds failures without auto-advancing periodic timers.
    async fn display_where_frozen(
        rx: &mut watch::Receiver<Option<Arc<Display>>>,
        predicate: impl Fn(&Display) -> bool,
    ) -> Arc<Display> {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(display) = rx.borrow_and_update().clone() {
                if predicate(&display) {
                    return display;
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "publisher made progress at fixed virtual time"
            );
            std::thread::sleep(Duration::from_millis(1));
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn idle_publisher_does_not_inspect_at_five_seconds() {
        let (dir, state, metadata) = fixture();
        let (_, required, mut rx) = subscribe_shared(
            state.clone(),
            dir.path().display().to_string(),
            metadata.root_path(),
        )
        .unwrap();
        display_where(&mut rx, |d| {
            d.captured_request == Some(required)
                && d.enrichment.values().all(|e| e["state"] != "pending")
        })
        .await;
        let before = state.updates.inspections.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert_eq!(
            state.updates.inspections.load(Ordering::SeqCst),
            before,
            "quiet sessions must wait for idle reconciliation, not a five-second scan"
        );
    }

    #[tokio::test]
    async fn upgrade_cannot_reuse_another_workspaces_publisher() {
        let (dir, state, metadata) = fixture();
        let (owner, _, _current) = subscribe_shared(
            state.clone(),
            dir.path().display().to_string(),
            metadata.root_path(),
        )
        .unwrap();
        // Simulate an upgrade whose requested workspace was replaced after the
        // HTTP handler's initial check, before attaching to the publisher.
        assert!(subscribe_shared(
            state.clone(),
            "/previous-workspace".into(),
            metadata.root_path()
        )
        .is_none());
        // The owner object changes before the router signals a new generation.
        state.workspace.lock().unwrap().as_mut().unwrap().metadata =
            crate::metadata::MetadataStore::new(&metadata.root_path());
        assert!(!owner.current(&state));
    }

    #[tokio::test]
    async fn cold_socket_delivers_pending_snapshot_before_git_inspection_finishes() {
        use futures_util::StreamExt;

        let (dir, state, metadata) = fixture();
        metadata
            .mutate_session(
                "row-0",
                crate::metadata::session_transactions::WriteScope::ALL,
                |record| {
                    record.worktree_binding = Some(crate::session_location::WorktreeBinding {
                        root: dir.path().join("missing").display().to_string(),
                        common_dir: dir.path().join(".git").display().to_string(),
                    });
                    Ok(())
                },
            )
            .unwrap();
        let (entered_rx, release_tx) = block_inspection(&state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = crate::build_router(state);
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let url = adaptive_url(address, dir.path(), true);
        let previous_url = adaptive_url(address, dir.path(), false);
        let (mut previous, _) = tokio_tungstenite::connect_async(previous_url.as_str())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(4), entered_rx)
            .await
            .unwrap()
            .unwrap();
        let previous_while_blocked =
            tokio::time::timeout(Duration::from_millis(500), previous.next()).await;
        let (mut socket, _) = tokio_tungstenite::connect_async(url.as_str())
            .await
            .unwrap();
        let baseline = tokio::time::timeout(Duration::from_secs(4), socket.next()).await;
        release_tx.send(()).unwrap();
        assert!(
            previous_while_blocked.is_err(),
            "older clients require checked enrichment"
        );
        let baseline: Value = serde_json::from_str(
            baseline
                .expect("status snapshot must arrive without Git")
                .unwrap()
                .unwrap()
                .to_text()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(baseline["type"], "snapshot");
        assert_eq!(baseline["capability"], CAPABILITY);
        let rows = baseline["sessions"].as_array().unwrap();
        assert_eq!(rows.len(), 32);
        assert!(rows.iter().all(|row| {
            row["cwd"] == ""
                && row["enrichment"] == json!({"state":"pending", "checkedAt":null})
                && row.get("planDocuments").is_none()
        }));
        let update: Value = serde_json::from_str(
            tokio::time::timeout(Duration::from_secs(10), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap()
                .to_text()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(update["type"], "session-enrichment-delta");
        assert_eq!(update["base"], baseline["sequence"]);
        let changed = update["changed"].as_array().unwrap();
        assert_eq!(changed.len(), 32);
        assert!(changed.iter().all(|entry| {
            entry["state"] != "pending"
                && rows.iter().any(|row| {
                    row["id"] == entry["id"] && row["enrichmentRevision"] == entry["revision"]
                })
        }));
        let unavailable = changed.iter().find(|row| row["id"] == "row-0").unwrap();
        assert_eq!(unavailable["state"], "unavailable");
        assert_eq!(unavailable["data"]["repoRoot"], Value::Null);
        let previous_baseline: Value = serde_json::from_str(
            tokio::time::timeout(Duration::from_secs(8), previous.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap()
                .to_text()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(previous_baseline["type"], "snapshot");
        assert_eq!(previous_baseline["capability"], CAPABILITY);
        let previous_rows = previous_baseline["sessions"].as_array().unwrap();
        assert_eq!(previous_rows.len(), rows.len());
        assert!(previous_rows.iter().all(|row| {
            row["enrichment"]["state"] != "pending" && row["enrichment"]["checkedAt"].is_u64()
        }));
        server.abort();
    }

    #[tokio::test]
    async fn adaptive_reconnect_uses_new_owner_while_old_inspection_is_blocked() {
        use futures_util::StreamExt;

        let (dir, mut state, _) = fixture();
        simulate_unavailable_native_watcher(&mut state);
        let (replacement_dir, replacement, metadata) = fixture();
        let mut record = metadata
            .try_read_revisioned_session("row-0")
            .unwrap()
            .unwrap()
            .metadata;
        record.label = "Replacement workspace".into();
        metadata.write_session(&record);
        let (entered, release) = block_inspection(&state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = crate::build_router(state.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let old_url = adaptive_url(address, dir.path(), true);
        let (mut old, _) = tokio_tungstenite::connect_async(old_url.as_str())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(8), async {
            let frame = old.next().await.unwrap().unwrap();
            let snapshot: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            assert_eq!(snapshot["type"], "snapshot");
            assert_eq!(snapshot["generation"], 0);
            entered.await.unwrap();
        })
        .await
        .unwrap();

        // Establish the old owner's independent recommendation event before
        // replacing it. A valid frame sent before replacement may otherwise
        // still be queued when the client begins checking for unavailable.
        state.updates.recommendations_changed();
        let invalidation: Value = serde_json::from_str(
            tokio::time::timeout(Duration::from_secs(8), old.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap()
                .to_text()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(invalidation["type"], "recommendations-invalidated");
        assert_eq!(invalidation["generation"], 0);
        assert_eq!(invalidation["base"], 0);
        assert_eq!(invalidation["sequence"], 1);

        *state.workspace.lock().unwrap() = replacement.workspace.lock().unwrap().take();
        state
            .updates
            .revisions
            .send_modify(|revisions| revisions.workspace += 1);
        state.updates.sessions_changed();
        let new_url = adaptive_url(address, replacement_dir.path(), true);
        let (mut new, _) = tokio_tungstenite::connect_async(new_url.as_str())
            .await
            .unwrap();
        let next = tokio::time::timeout(Duration::from_secs(8), new.next()).await;
        release.send(()).unwrap();
        let frame = next.unwrap().unwrap().unwrap();
        let snapshot: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        assert_eq!(snapshot["type"], "snapshot");
        assert_eq!(snapshot["generation"], 1);
        assert!(snapshot["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["label"] == "Replacement workspace"));
        let old_frame = tokio::time::timeout(Duration::from_secs(8), old.next())
            .await
            .unwrap();
        if let Some(Ok(frame)) = old_frame {
            if let Ok(text) = frame.to_text() {
                let message: Value = serde_json::from_str(text).unwrap();
                assert_eq!(message["type"], "unavailable");
            } else {
                assert!(frame.is_close());
            }
        }
        server.abort();
    }

    #[tokio::test]
    async fn reconnect_captures_status_without_invalidating_shared_enrichment() {
        let (dir, mut state, metadata) = fixture();
        simulate_unavailable_native_watcher(&mut state);
        let workspace = dir.path().display().to_string();
        tokio::time::pause();
        let (_, _, mut first) =
            subscribe_shared(state.clone(), workspace.clone(), metadata.root_path()).unwrap();
        let initial = display_where_frozen(&mut first, |d| {
            !d.enrichment.is_empty() && d.enrichment.values().all(|e| e["state"] != "pending")
        })
        .await;
        let before = state.updates.revisions.borrow().enrichment;
        let inspections = state.updates.inspections.load(Ordering::SeqCst);
        let mut record = metadata
            .try_read_revisioned_session("row-0")
            .unwrap()
            .unwrap()
            .metadata;
        record.label = "Renamed before reconnect".into();
        metadata.write_session(&record);
        let (_, _, mut second) =
            subscribe_shared(state.clone(), workspace, metadata.root_path()).unwrap();
        assert!(first.same_channel(&second));
        assert_eq!(state.updates.revisions.borrow().enrichment, before);
        tokio::time::advance(STATUS_INTERVAL).await;
        let refreshed = display_where_frozen(&mut second, |d| {
            d.status
                .iter()
                .any(|row| row["label"] == "Renamed before reconnect")
        })
        .await;
        assert_eq!(refreshed.enrichment, initial.enrichment);
        assert_eq!(
            state.updates.inspections.load(Ordering::SeqCst),
            inspections
        );
    }

    #[tokio::test]
    async fn subscribers_share_inspection_and_persisted_output_only_updates_status() {
        let (dir, mut state, metadata) = fixture();
        simulate_unavailable_native_watcher(&mut state);
        let root = metadata.root_path();
        tokio::time::pause();
        let (_, _, mut first) = subscribe_shared(
            state.clone(),
            dir.path().display().to_string(),
            root.clone(),
        )
        .unwrap();
        let (_, required, second) =
            subscribe_shared(state.clone(), dir.path().display().to_string(), root).unwrap();
        assert!(first.same_channel(&second));
        display_where_frozen(&mut first, |d| {
            d.captured_request == Some(required)
                && d.enrichment.values().all(|e| e["state"] != "pending")
        })
        .await;
        let before = state.updates.inspections.load(Ordering::SeqCst);
        let mut record = metadata
            .try_read_revisioned_session("row-0")
            .unwrap()
            .unwrap()
            .metadata;
        record.last_output_at = Some("2026-11-19T10:00:00Z".into());
        metadata.write_session(&record);
        for _ in 0..100 {
            state.updates.output_changed();
        }
        tokio::time::advance(STATUS_INTERVAL).await;
        let result = display_where_frozen(&mut first, |d| {
            d.status
                .iter()
                .any(|r| r["lastOutputAt"] == "2026-11-19T10:00:00Z")
        })
        .await;
        assert_eq!(result.status.len(), 32);
        assert_eq!(
            state.updates.inspections.load(Ordering::SeqCst),
            before,
            "output/persistence must not trigger repository inspection"
        );
        tokio::time::resume();
        drop(first);
        drop(second);
        tokio::time::timeout(Duration::from_secs(2), async {
            while state.updates.shared.lock().unwrap().is_some() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
    #[tokio::test]
    async fn blocked_inspection_does_not_block_status_or_input_admission() {
        let (dir, state, metadata) = fixture();
        let (_, _, mut rx) = subscribe_shared(
            state.clone(),
            dir.path().display().to_string(),
            metadata.root_path(),
        )
        .unwrap();
        display_where(&mut rx, |d| {
            d.enrichment.values().all(|e| e["state"] != "pending")
        })
        .await;
        let (entered_rx, release_tx) = block_inspection(&state);
        state.updates.sessions_changed();
        tokio::time::timeout(Duration::from_secs(10), entered_rx)
            .await
            .unwrap()
            .unwrap();
        let root = dir.path().to_str().unwrap();
        let binding = crate::session_location::WorktreeBinding::resolve(root, root).unwrap();
        metadata
            .mutate_session(
                "row-0",
                crate::metadata::session_transactions::WriteScope::ALL,
                |record| {
                    record.label = "Updated while blocked".into();
                    record.worktree_binding = Some(binding.clone());
                    Ok(())
                },
            )
            .unwrap();
        state.updates.sessions_changed();
        let (_, required, mut reconnect) = subscribe_shared(
            state.clone(),
            dir.path().display().to_string(),
            metadata.root_path(),
        )
        .unwrap();
        assert!(rx.same_channel(&reconnect));
        let result = display_where(&mut reconnect, |d| {
            d.captured_request
                .is_some_and(|revision| revision >= required)
                && d.status
                    .iter()
                    .any(|r| r["label"] == "Updated while blocked")
        })
        .await;
        let input_available = state.projection_lock.try_lock().is_ok();
        release_tx.send(()).unwrap();
        assert!(input_available);
        assert_eq!(result.status.len(), 32);
        assert_eq!(result.enrichment["row-0"]["state"], "pending");
        let recovered = display_where(&mut reconnect, |d| {
            d.enrichment["row-0"]["state"] != "pending"
        })
        .await;
        assert_eq!(
            recovered.enrichment["row-0"]["data"]["worktreeBinding"],
            json!(binding)
        );
    }

    #[tokio::test]
    async fn transient_pid_registration_during_inspection_retries_without_closing_stream() {
        let (dir, state, metadata) = fixture();
        let id = "creating-stream-session";
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut info = crate::test_support::test_session_info(
            id,
            "Creating",
            dir.path().display().to_string(),
            "creating",
            "now",
        );
        info.lifecycle_phase = "creating".into();
        info.lifecycle = "creating".into();
        let handle = crate::SessionHandle {
            info,
            active_work_hook: false,
            kill_tx,
            output_buffer: crate::peon::RingBuffer::new(200),
            scan_buf: String::new(),
            pending_work_signal: None,
            runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
            ),
            terminal_attached: false,
            resume_in_progress: false,
            capacity: crate::capacity_state::CapacityState::default(),
        };
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        let mutate_state = state.clone();
        *store.before_scan.lock().unwrap() = Some(Box::new(move || {
            mutate_state
                .session_pids
                .lock()
                .unwrap()
                .insert(id.into(), u32::MAX);
        }));

        let (_, required, mut rx) = subscribe_shared(
            state.clone(),
            dir.path().display().to_string(),
            metadata.root_path(),
        )
        .unwrap();
        let published = display_where(&mut rx, |d| {
            d.captured_request
                .is_some_and(|revision| revision >= required)
                && d.enrichment.get(id).is_some_and(|e| e["state"] == "ready")
        })
        .await;
        assert!(published.status.iter().any(|row| row["id"] == id));
        assert_eq!(published.enrichment[id]["state"], "ready");
        assert!(
            state.updates.inspections.load(Ordering::SeqCst) >= 2,
            "publisher must retry inspection after transient startup PID registration"
        );
    }

    #[tokio::test]
    async fn relentless_location_churn_closes_stream_after_bounded_retries() {
        let (dir, state, metadata) = fixture();
        let id = "churning-stream-session";
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let handle = crate::SessionHandle {
            info: crate::test_support::test_session_info(
                id,
                "Churning",
                dir.path().display().to_string(),
                "running",
                "now",
            ),
            active_work_hook: false,
            kill_tx,
            output_buffer: crate::peon::RingBuffer::new(200),
            scan_buf: String::new(),
            pending_work_signal: None,
            runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
            ),
            terminal_attached: false,
            resume_in_progress: false,
            capacity: crate::capacity_state::CapacityState::default(),
        };
        state.sessions.lock().unwrap().insert(id.into(), handle);

        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        let scans = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        fn install_churn(
            store: Arc<crate::branch_documents_store::Store>,
            state: Arc<AppState>,
            scans: Arc<std::sync::atomic::AtomicUsize>,
            id: &'static str,
        ) {
            let next_store = store.clone();
            *store.before_scan.lock().unwrap() = Some(Box::new(move || {
                let attempt = scans.fetch_add(1, Ordering::SeqCst) + 1;
                state
                    .session_pids
                    .lock()
                    .unwrap()
                    .insert(id.into(), u32::MAX - attempt as u32);
                if attempt < 10 {
                    install_churn(next_store, state, scans, id);
                }
            }));
        }
        install_churn(store, state.clone(), scans.clone(), id);

        let (_, _, mut rx) = subscribe_shared(
            state.clone(),
            dir.path().display().to_string(),
            metadata.root_path(),
        )
        .unwrap();
        let closed = tokio::time::timeout(Duration::from_secs(10), async {
            while rx.changed().await.is_ok() {}
        })
        .await;
        assert!(
            closed.is_ok(),
            "publisher must stop instead of looping forever under continuous location churn"
        );
        assert_eq!(
            state.updates.inspections.load(Ordering::SeqCst),
            MAX_CONSECUTIVE_STALE_INSPECTIONS + 1
        );
    }
    #[tokio::test]
    #[ignore = "manual 35-second socket workload; use an external process CPU timer"]
    async fn benchmark_stream_workload() {
        use futures_util::StreamExt;
        let mode = std::env::var("ORKWORKS_REFRESH_BENCH_STREAM")
            .expect("select legacy-idle, split-idle, legacy-busy or split-busy");
        assert!(["legacy-idle", "split-idle", "legacy-busy", "split-busy"].contains(&mode.as_str()));
        let split = mode.starts_with("split-");
        let busy = mode.ends_with("-busy");
        let (rows, repositories) =
            if std::env::var("ORKWORKS_REFRESH_BENCH_LAYOUT").as_deref() == Ok("populated") {
                (800, 19)
            } else {
                (32, 1)
            };
        let (dir, state, metadata) = fixture_with_layout(rows, repositories);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = crate::build_router(state.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let mut url = url::Url::parse(&format!("ws://{address}/workspace/updates")).unwrap();
        url.query_pairs_mut()
            .append_pair("workspace", &dir.path().display().to_string());
        if split {
            url.query_pairs_mut()
                .append_pair("capability", CAPABILITY)
                .append_pair("snapshot", STATUS_FIRST);
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(35);
        let writer = if busy {
            let (started, writing) = tokio::sync::oneshot::channel();
            let updates = state.updates.clone();
            let writer = tokio::spawn(async move {
                let mut record = metadata
                    .try_read_revisioned_session("row-0")
                    .unwrap()
                    .unwrap()
                    .metadata;
                let mut ticker = tokio::time::interval(Duration::from_millis(100));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                ticker.tick().await;
                record.last_output_at = Some(crate::workspace_runtime::iso_now());
                metadata.write_session(&record);
                updates.output_changed();
                let _ = started.send(());
                let mut writes = 1;
                loop {
                    tokio::select! {
                        _ = tokio::time::sleep_until(deadline) => return writes,
                        _ = ticker.tick() => {
                            record.last_output_at = Some(crate::workspace_runtime::iso_now());
                            metadata.write_session(&record);
                            updates.output_changed();
                            writes += 1;
                        }
                    }
                }
            });
            writing.await.unwrap();
            Some(writer)
        } else {
            None
        };
        let connect = || async {
            let start = std::time::Instant::now();
            let (mut socket, _) = tokio_tungstenite::connect_async(url.as_str())
                .await
                .unwrap();
            let initial = tokio::time::timeout(Duration::from_secs(20), async {
                loop {
                    let frame = socket.next().await.unwrap().unwrap();
                    let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
                    if value["type"] != "heartbeat" {
                        return value;
                    }
                }
            })
            .await
            .unwrap();
            let elapsed = start.elapsed().as_millis();
            assert_eq!(initial["type"], "snapshot");
            assert_eq!(initial["sessions"].as_array().unwrap().len(), rows);
            (socket, elapsed)
        };
        let ((mut first, first_ms), (mut second, second_ms)) = tokio::join!(connect(), connect());
        let mut messages = 0;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => break,
                message = first.next() => { assert!(message.unwrap().is_ok()); messages += 1; },
                message = second.next() => { assert!(message.unwrap().is_ok()); messages += 1; },
            }
        }
        let writes = match writer {
            Some(writer) => writer.await.unwrap(),
            None => 0,
        };
        eprintln!("STREAM_BENCH mode={mode} rows={rows} repositories={repositories} subscribers=2 first_snapshot_ms=[{first_ms}, {second_ms}] duration_seconds=35 writes={writes} messages={messages} shared_inspections={}", state.updates.inspections.load(Ordering::SeqCst));
        drop(first);
        drop(second);
        server.abort();
    }

    #[test]
    #[ignore = "manual controlled projection timing; no wall-time threshold"]
    fn benchmark_status_and_enrichment_projection() {
        use std::time::Instant;
        let (_dir, state, metadata) = fixture();
        let distinct = std::env::var("ORKWORKS_REFRESH_BENCH_ROOTS").as_deref() == Ok("distinct");
        let roots: Vec<_> = if distinct {
            (0..4).map(|_| tempfile::tempdir().unwrap()).collect()
        } else {
            vec![]
        };
        if distinct {
            for root in &roots {
                git2::Repository::init(root.path()).unwrap();
            }
            for n in 0..32 {
                let mut record = metadata
                    .try_read_revisioned_session(&format!("row-{n}"))
                    .unwrap()
                    .unwrap()
                    .metadata;
                record.cwd = roots[n % roots.len()].path().display().to_string();
                metadata.write_session(&record);
            }
        }
        let modes = match std::env::var("ORKWORKS_REFRESH_BENCH").as_deref() {
            Ok("status") => vec![false],
            Ok("full") => vec![true],
            Err(_) => vec![true, false],
            _ => panic!("benchmark mode must be status or full"),
        };
        crate::session_projection::SessionProjection::new(state.clone())
            .stream_projection(true)
            .unwrap();
        for round in 0..5 {
            for &enrich in &modes {
                let start = Instant::now();
                for _ in 0..20 {
                    assert_eq!(
                        crate::session_projection::SessionProjection::new(state.clone())
                            .stream_projection(enrich)
                            .unwrap()
                            .infos
                            .len(),
                        32
                    );
                }
                eprintln!("REFRESH_BENCH round={round} enrich={enrich} distinct={distinct} rows=32 calls=20 elapsed_us={}", start.elapsed().as_micros());
            }
        }
    }

    #[test]
    fn late_inspection_cannot_resurrect_deleted_rows_or_overwrite_status() {
        let (_dir, state, _) = fixture();
        let prepared = crate::session_projection::SessionProjection::new(state.clone())
            .stream_projection(true)
            .unwrap();
        let mut display = Display::default();
        display.status(&prepared, 0, &mut HashMap::new());
        display.inspect(&prepared, 0, 100);
        assert_eq!(
            display.rows(5_100)[0]["enrichment"],
            json!({"state":"stale","checkedAt":100})
        );
        let mut status = crate::session_projection::SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap();
        status.infos.remove(0);
        status.infos[0].label = "Newer".into();
        display.status(&status, 1, &mut HashMap::new());
        display.inspect(&prepared, 0, 200);
        assert_eq!(display.status.len(), 31);
        assert_eq!(display.status[0]["label"], "Newer");
        assert!(display.enrichment.values().all(|e| e["state"] == "pending"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn adaptive_status_publish_validates_aged_remembered_locations_without_rereading() {
        let (dir, state, metadata) = fixture_with_layout(4, 1);
        let old_time = std::time::SystemTime::now() - Duration::from_secs(10);
        for n in 0..4 {
            let path = metadata.sessions_dir().join(format!("row-{n}.json"));
            std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(old_time)
                .unwrap();
        }
        let (_, required, mut rx) = subscribe_shared(
            state.clone(),
            dir.path().display().to_string(),
            metadata.root_path(),
        )
        .unwrap();
        display_where(&mut rx, |d| {
            d.captured_request == Some(required)
                && d.enrichment.values().all(|e| e["state"] != "pending")
        })
        .await;

        // Add a live session whose output ticks while row-0 stays aged and untouched.
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut live = crate::test_support::test_session_info(
            "live-output",
            "Live",
            dir.path().display().to_string(),
            "running",
            "2026-11-28T00:00:00Z",
        );
        live.last_output_at = Some("2026-11-28T00:00:01Z".into());
        state.sessions.lock().unwrap().insert(
            "live-output".into(),
            crate::SessionHandle {
                info: live,
                active_work_hook: false,
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
            },
        );
        let aged_path = metadata.sessions_dir().join("row-0.json");
        let mut reread = crate::metadata::session_reader::testing::hold_nth_read(&aged_path, 1);
        state.updates.output_changed();
        let published = tokio::select! {
            _ = reread.entered() => None,
            display = display_where(&mut rx, |d| d.status.iter().any(|r| r["id"] == "live-output")) => Some(display),
        };
        drop(reread);
        assert!(
            published.is_some(),
            "status publish must not re-read untouched aged remembered sessions via SessionReader"
        );
    }

    #[test]
    fn unchanged_status_rows_share_arc_and_enrichment_data_matches_session_info() {
        let sparse = crate::test_support::test_session_info(
            "row-sparse",
            "Sparse",
            "/tmp/repo",
            "ended",
            "2026-11-28T00:00:00Z",
        );
        let mut rich = crate::test_support::test_session_info(
            "row-rich",
            "Rich",
            "/tmp/repo/sub",
            "running",
            "2026-11-28T00:01:00Z",
        );
        rich.worktree_binding = Some(crate::session_location::WorktreeBinding {
            root: "/tmp/repo".into(),
            common_dir: "/tmp/repo/.git".into(),
        });
        rich.git_context_source = Some(crate::session_location::GitLocationSource::Agent);
        rich.repo_root = Some("/tmp/repo".into());
        rich.branch = Some("feat/test".into());
        rich.dirty = Some(true);
        rich.changed_files = Some(3);
        rich.line_changes = Some(crate::git::LineChanges {
            additions: 12,
            deletions: 4,
        });
        rich.is_worktree = Some(true);
        rich.conflict_warning = Some("conflict".into());
        rich.recommendation = Some("review".into());
        rich.has_openable_plan = Some(true);
        rich.plan_documents = Some(crate::branch_documents::unavailable_projection(
            "notice".into(),
        ));

        for info in [&sparse, &rich] {
            let mut filtered = serde_json::to_value(info).unwrap();
            filtered
                .as_object_mut()
                .unwrap()
                .retain(|field, _| FIELDS.contains(&field.as_str()));
            let direct = serde_json::to_value(EnrichmentData::from_info(info)).unwrap();
            assert_eq!(
                direct, filtered,
                "EnrichmentData must match FIELDS-filtered SessionInfo for {}",
                info.id
            );
        }

        let mut prepared = StreamProjection {
            infos: vec![sparse.clone(), rich.clone()],
            locations: HashMap::new(),
            plans: HashMap::new(),
        };
        let mut display = Display::default();
        display.status(&prepared, 1, &mut HashMap::new());
        let first_snapshot = display.clone();
        assert!(Arc::ptr_eq(&first_snapshot.status[0], &display.status[0]));

        // Updating only row-rich must reuse the Arc for unchanged row-sparse.
        prepared.infos[1].label = "Rich Updated".into();
        display.status(&prepared, 1, &mut HashMap::new());
        assert!(Arc::ptr_eq(&first_snapshot.status[0], &display.status[0]));
        assert!(!Arc::ptr_eq(&first_snapshot.status[1], &display.status[1]));

        let delta_arcs = session_delta(&first_snapshot.status, &display.status).unwrap();
        let old_values: Vec<Value> = first_snapshot
            .status
            .iter()
            .map(|v| v.as_ref().clone())
            .collect();
        let next_values: Vec<Value> = display.status.iter().map(|v| v.as_ref().clone()).collect();
        let delta_values = session_delta(&old_values, &next_values).unwrap();
        assert_eq!(delta_arcs, delta_values);
        assert_eq!(delta_arcs["changed"].as_array().unwrap().len(), 1);
        assert_eq!(delta_arcs["changed"][0]["id"], "row-rich");
    }
}
