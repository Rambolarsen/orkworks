use crate::harness::definition::LaunchCapability;
use crate::harness::store::{HarnessDocumentRevision, HarnessSnapshot};
use crate::metadata::WorkspaceMemory;
use crate::runtime::quota::{parse_claude_rate_limits, AccountKey, QuotaObservation, QuotaWindow};
use crate::session_application::saved_record::{record_in, ReadFailure, SavedRecord};
use crate::workspace_runtime::WorkspaceIdentity;
use crate::AppState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

pub(crate) const MAX_RATE_LIMITS_BODY_BYTES: usize = 4 * 1024;

#[derive(Clone)]
struct ClaudeQuotaSnapshot {
    workspace: Arc<WorkspaceIdentity>,
    observed_at: String,
    windows: Vec<QuotaWindow>,
}

static REFRESH: tokio::sync::Mutex<Option<UsageCache>> = tokio::sync::Mutex::const_new(None);
static CLAUDE_QUOTA: Mutex<Option<ClaudeQuotaSnapshot>> = Mutex::new(None);

fn tool_enabled_with_command(
    store: &HarnessSnapshot,
    memory: &WorkspaceMemory,
    id: &str,
    expected_command: &str,
) -> bool {
    if !memory.active_harness_ids.iter().any(|active| active == id) {
        return false;
    }
    let Some(tool) = store.registry.get(id) else {
        return false;
    };
    matches!(
        &tool.definition.launch,
        LaunchCapability::CommandTemplate { command, .. } if command == expected_command
    )
}

struct Scope {
    workspace: Arc<WorkspaceIdentity>,
    active_revision: u64,
    config_revision: Option<HarnessDocumentRevision>,
    codex_enabled: bool,
    antigravity_enabled: bool,
    copilot_enabled: bool,
    claude_enabled: bool,
}

impl Scope {
    fn current(state: &AppState) -> Option<Self> {
        let store = state.harness_store.snapshot().ok()?;
        let guard = state.workspace.lock().ok()?;
        let workspace = guard.as_ref()?;
        let memory = workspace.metadata.read_workspace_memory()?;
        let codex_enabled = tool_enabled_with_command(&store, &memory, "codex", "codex");
        let antigravity_enabled = tool_enabled_with_command(&store, &memory, "antigravity", "agy");
        let copilot_enabled = tool_enabled_with_command(&store, &memory, "copilot", "copilot");
        let claude_enabled = tool_enabled_with_command(&store, &memory, "claude-code", "claude");
        if !codex_enabled && !antigravity_enabled && !copilot_enabled && !claude_enabled {
            return None;
        }
        Some(Self {
            workspace: workspace.adopted_identity.clone()?,
            active_revision: memory.active_harness_revision,
            config_revision: store.document_revision,
            codex_enabled,
            antigravity_enabled,
            copilot_enabled,
            claude_enabled,
        })
    }

    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.workspace, &other.workspace)
            && self.active_revision == other.active_revision
            && self.config_revision == other.config_revision
            && self.codex_enabled == other.codex_enabled
            && self.antigravity_enabled == other.antigravity_enabled
            && self.copilot_enabled == other.copilot_enabled
            && self.claude_enabled == other.claude_enabled
    }
}

// One cache for the currently checked workspace/configuration, not a map of
// accounts. Taking it before a probe means cancellation and scope conflicts
// drop the old readings even when the request never returns a response.
struct UsageCache {
    scope: Scope,
    codex: Option<CachedReading>,
    copilot: Option<CachedReading>,
}

struct CachedReading {
    account: AccountKey,
    observed_at: String,
    windows: Vec<QuotaWindow>,
}

impl CachedReading {
    fn response(&self, stale: bool) -> Value {
        json!({"observedAt": self.observed_at, "windows": self.windows, "stale": stale})
    }
}

fn resolve_reading(
    previous: Option<CachedReading>,
    observation: Option<QuotaObservation>,
    observed_at: &str,
) -> (Option<CachedReading>, Value) {
    let Some(observation) = observation else {
        return (None, Value::Null);
    };
    if let Some(windows) = observation.windows {
        let response = json!({"observedAt": observed_at, "windows": windows, "stale": false});
        let cached = observation.account.map(|account| CachedReading {
            account,
            observed_at: observed_at.into(),
            windows,
        });
        return (cached, response);
    }
    match previous.filter(|reading| Some(&reading.account) == observation.account.as_ref()) {
        Some(reading) => {
            let response = reading.response(true);
            (Some(reading), response)
        }
        None => (None, Value::Null),
    }
}

pub(crate) async fn report_claude_rate_limits(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(payload): Json<Value>,
) -> StatusCode {
    let saved = match SavedRecord::find(&state, &id).await {
        Ok(saved) => saved,
        Err(ReadFailure::Missing) => return StatusCode::NOT_FOUND,
        Err(ReadFailure::Unavailable) => return StatusCode::SERVICE_UNAVAILABLE,
    };
    report_claude_rate_limits_with(&state, &CLAUDE_QUOTA, &id, &payload, saved.as_ref())
}

fn report_claude_rate_limits_with(
    state: &AppState,
    slot: &Mutex<Option<ClaudeQuotaSnapshot>>,
    session_id: &str,
    payload: &Value,
    saved: Option<&SavedRecord>,
) -> StatusCode {
    let adopted_identity = {
        let Ok(guard) = state.workspace.lock() else {
            return StatusCode::INTERNAL_SERVER_ERROR;
        };
        let Some(workspace) = guard.as_ref() else {
            return StatusCode::CONFLICT;
        };
        let Some(identity) = workspace.adopted_identity.clone() else {
            return StatusCode::CONFLICT;
        };
        let Some(session) = record_in(workspace, saved, session_id) else {
            return StatusCode::NOT_FOUND;
        };
        if session.harness != "claude-code" {
            return StatusCode::BAD_REQUEST;
        }
        identity
    };
    let Some(windows) = parse_claude_rate_limits(payload) else {
        return StatusCode::BAD_REQUEST;
    };
    let snapshot = ClaudeQuotaSnapshot {
        workspace: adopted_identity,
        observed_at: chrono::Utc::now().to_rfc3339(),
        windows,
    };
    let Ok(mut guard) = slot.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR;
    };
    *guard = Some(snapshot);
    StatusCode::NO_CONTENT
}

pub(crate) async fn refresh(State(state): State<Arc<AppState>>) -> Result<Json<Value>, StatusCode> {
    refresh_with(
        &state,
        &REFRESH,
        &CLAUDE_QUOTA,
        crate::runtime::codex_native::read_installed_allowance,
        crate::runtime::quota::read_antigravity_allowance,
        crate::runtime::copilot_quota::read_copilot_allowance,
    )
    .await
}

async fn refresh_with<FCodex, FAntigravity, FCopilot, FutCodex, FutAntigravity, FutCopilot>(
    state: &AppState,
    refresh_lock: &tokio::sync::Mutex<Option<UsageCache>>,
    claude_slot: &Mutex<Option<ClaudeQuotaSnapshot>>,
    read_codex: FCodex,
    read_antigravity: FAntigravity,
    read_copilot: FCopilot,
) -> Result<Json<Value>, StatusCode>
where
    FCodex: FnOnce() -> FutCodex,
    FAntigravity: FnOnce() -> FutAntigravity,
    FCopilot: FnOnce() -> FutCopilot,
    FutCodex: std::future::Future<Output = Option<QuotaObservation>>,
    FutAntigravity: std::future::Future<Output = Option<Vec<QuotaWindow>>>,
    FutCopilot: std::future::Future<Output = Option<QuotaObservation>>,
{
    let mut cache = refresh_lock
        .try_lock()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let previous = cache.take();
    let Some(scope) = Scope::current(state) else {
        return Ok(Json(
            json!({"codex": null, "antigravity": null, "copilot": null, "claude-code": null}),
        ));
    };
    let (old_codex, old_copilot) = previous
        .filter(|previous| previous.scope.matches(&scope))
        .map(|previous| (previous.codex, previous.copilot))
        .unwrap_or_default();
    let (codex_observation, antigravity_windows, copilot_observation) = tokio::join!(
        async {
            if scope.codex_enabled {
                read_codex().await
            } else {
                None
            }
        },
        async {
            if scope.antigravity_enabled {
                read_antigravity().await
            } else {
                None
            }
        },
        async {
            if scope.copilot_enabled {
                read_copilot().await
            } else {
                None
            }
        },
    );
    if !Scope::current(state).is_some_and(|current| scope.matches(&current)) {
        return Err(StatusCode::CONFLICT);
    }
    let claude_reading = if scope.claude_enabled {
        claude_slot.lock().ok().and_then(|guard| {
            guard.as_ref().and_then(|snapshot| {
                Arc::ptr_eq(&snapshot.workspace, &scope.workspace).then(|| {
                    json!({
                        "observedAt": snapshot.observed_at,
                        "windows": snapshot.windows,
                    })
                })
            })
        })
    } else {
        None
    };
    let observed_at = chrono::Utc::now().to_rfc3339();
    let (codex, codex_reading) = resolve_reading(old_codex, codex_observation, &observed_at);
    let (copilot, copilot_reading) = resolve_reading(old_copilot, copilot_observation, &observed_at);
    *cache = Some(UsageCache {
        scope,
        codex,
        copilot,
    });
    Ok(Json(json!({
        "codex": codex_reading,
        "antigravity": antigravity_windows.map(|windows| json!({"observedAt": observed_at, "windows": windows})),
        "copilot": copilot_reading,
        "claude-code": claude_reading,
    })))
}

#[cfg(test)]
#[test]
fn allowance_scope_rejects_replacement_workspace_and_changed_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap());
    let initial = Scope {
        workspace: workspace.clone(),
        active_revision: 1,
        config_revision: None,
        codex_enabled: true,
        antigravity_enabled: true,
        copilot_enabled: true,
        claude_enabled: true,
    };
    let mut current = Scope {
        workspace,
        active_revision: 1,
        config_revision: None,
        codex_enabled: true,
        antigravity_enabled: true,
        copilot_enabled: true,
        claude_enabled: true,
    };
    assert!(initial.matches(&current));
    current.active_revision += 1;
    assert!(!initial.matches(&current));
    current.active_revision = 1;
    current.config_revision = Some(
        serde_json::from_value(json!(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        ))
        .unwrap(),
    );
    assert!(!initial.matches(&current));
    current.config_revision = None;
    current.antigravity_enabled = false;
    assert!(!initial.matches(&current));
    current.antigravity_enabled = true;
    current.codex_enabled = false;
    assert!(!initial.matches(&current));
    current.codex_enabled = true;
    current.copilot_enabled = false;
    assert!(!initial.matches(&current));
    current.copilot_enabled = true;
    current.claude_enabled = false;
    assert!(!initial.matches(&current));
    current.claude_enabled = true;
    current.workspace = Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap());
    assert!(!initial.matches(&current));
}

#[cfg(test)]
mod route_tests {
    use super::*;
    use crate::runtime::quota::QuotaWindow;
    use axum::{body::Body, http::Request, routing::post, Router};
    use http_body_util::BodyExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tower::ServiceExt;

    fn adopted_state(active_harness_ids: &[&str]) -> (tempfile::TempDir, Arc<AppState>) {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let mut guard = state.workspace.lock().unwrap();
        let workspace = guard.as_mut().unwrap();
        workspace.adopted_identity =
            Some(Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap()));
        let mut memory = workspace
            .metadata
            .read_workspace_memory()
            .unwrap_or_default();
        memory.active_harness_ids = active_harness_ids
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        memory.active_harness_revision = 1;
        workspace.metadata.write_workspace_memory(&memory);
        drop(guard);
        (dir, state)
    }

    async fn post_refresh(router: Router) -> (StatusCode, Value) {
        let response = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/harnesses/usage/refresh")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }

    #[tokio::test]
    async fn refresh_route_returns_null_readings_without_probing_when_no_supported_tools_enabled() {
        let (_dir, state) = adopted_state(&["opencode"]);
        let probes_called = Arc::new(AtomicUsize::new(0));
        let counter = probes_called.clone();
        let lock = Arc::new(tokio::sync::Mutex::new(None));
        let claude_slot = Arc::new(Mutex::new(None));
        let router = Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let counter = counter.clone();
                    let lock = lock.clone();
                    let claude_slot = claude_slot.clone();
                    async move {
                        refresh_with(
                            &st,
                            &lock,
                            &claude_slot,
                            || {
                                counter.fetch_add(1, Ordering::SeqCst);
                                async { None }
                            },
                            || {
                                counter.fetch_add(1, Ordering::SeqCst);
                                async { None }
                            },
                            || {
                                counter.fetch_add(1, Ordering::SeqCst);
                                async { None }
                            },
                        )
                        .await
                    }
                }),
            )
            .with_state(state);

        let (status, body) = post_refresh(router).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body,
            json!({"codex": null, "antigravity": null, "copilot": null, "claude-code": null})
        );
        assert_eq!(probes_called.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn refresh_route_combines_codex_antigravity_and_copilot_readings() {
        let (_dir, state) = adopted_state(&["codex", "antigravity", "copilot"]);
        let lock = Arc::new(tokio::sync::Mutex::new(None));
        let claude_slot = Arc::new(Mutex::new(None));
        let router = Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let lock = lock.clone();
                    let claude_slot = claude_slot.clone();
                    async move {
                        refresh_with(
                            &st,
                            &lock,
                            &claude_slot,
                            || async {
                                Some(QuotaObservation::fresh(
                                    None,
                                    vec![QuotaWindow {
                                        bucket: "codex".into(),
                                        remaining_percent: 75.0,
                                        minutes: Some(300),
                                        resets_at: Some(1_800_000_000),
                                        unlimited: None,
                                    }],
                                ))
                            },
                            || async {
                                Some(vec![QuotaWindow {
                                    bucket: "Gemini Models".into(),
                                    remaining_percent: 99.0,
                                    minutes: Some(10080),
                                    resets_at: None,
                                    unlimited: None,
                                }])
                            },
                            || async {
                                Some(QuotaObservation::fresh(
                                    None,
                                    vec![
                                        QuotaWindow {
                                            bucket: "Premium interactions".into(),
                                            remaining_percent: 39.7,
                                            minutes: None,
                                            resets_at: Some(1_800_000_000),
                                            unlimited: None,
                                        },
                                        QuotaWindow {
                                            bucket: "Chat".into(),
                                            remaining_percent: 100.0,
                                            minutes: None,
                                            resets_at: None,
                                            unlimited: Some(true),
                                        },
                                    ],
                                ))
                            },
                        )
                        .await
                    }
                }),
            )
            .with_state(state);

        let (status, body) = post_refresh(router).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["codex"]["observedAt"].as_str().is_some());
        assert_eq!(body["codex"]["windows"][0]["bucket"], "codex");
        assert_eq!(body["codex"]["windows"][0]["remainingPercent"], 75.0);
        assert!(body["codex"]["windows"][0].get("unlimited").is_none());
        assert_eq!(body["antigravity"]["windows"][0]["bucket"], "Gemini Models");
        assert_eq!(body["antigravity"]["windows"][0]["resetsAt"], Value::Null);
        assert_eq!(
            body["copilot"]["windows"][0]["bucket"],
            "Premium interactions"
        );
        assert_eq!(body["copilot"]["windows"][0]["minutes"], Value::Null);
        assert_eq!(body["copilot"]["windows"][1]["bucket"], "Chat");
        assert_eq!(body["copilot"]["windows"][1]["unlimited"], true);
    }

    fn fresh(provider: &str, account: &str, percent: f64) -> Option<QuotaObservation> {
        Some(QuotaObservation::fresh(
            AccountKey::derive(provider, &[account]),
            vec![QuotaWindow {
                bucket: provider.into(),
                remaining_percent: percent,
                minutes: Some(300),
                resets_at: None,
                unlimited: None,
            }],
        ))
    }

    fn failed(provider: &str, account: &str) -> Option<QuotaObservation> {
        QuotaObservation::verified_failure(AccountKey::derive(provider, &[account]))
    }

    async fn refresh_observations(
        state: &AppState,
        cache: &tokio::sync::Mutex<Option<UsageCache>>,
        codex: Option<QuotaObservation>,
        copilot: Option<QuotaObservation>,
    ) -> Value {
        refresh_with(
            state,
            cache,
            &Mutex::new(None),
            || async { codex },
            || async { None },
            || async { copilot },
        )
        .await
        .unwrap()
        .0
    }

    #[tokio::test]
    async fn gherkin_verified_failures_preserve_independent_readings_and_recover() {
        let (_dir, state) = adopted_state(&["codex", "copilot"]);
        let cache = tokio::sync::Mutex::new(None);
        // No reading has succeeded: a verified failure cannot invent one.
        let empty = refresh_observations(&state, &cache, failed("codex", "a"), None).await;
        assert_eq!(empty["codex"], Value::Null);
        let first = refresh_observations(
            &state,
            &cache,
            fresh("codex", "a", 75.0),
            fresh("copilot", "b", 60.0),
        )
        .await;
        let partial = refresh_observations(
            &state,
            &cache,
            failed("codex", "a"),
            fresh("copilot", "b", 50.0),
        )
        .await;
        assert_eq!(partial["codex"]["windows"][0]["remainingPercent"], 75.0);
        assert_eq!(partial["codex"]["observedAt"], first["codex"]["observedAt"]);
        assert_eq!(partial["codex"]["stale"], true);
        assert_eq!(partial["copilot"]["windows"][0]["remainingPercent"], 50.0);
        assert_eq!(partial["copilot"]["stale"], false);
        assert!(partial["copilot"]["observedAt"].is_string());

        let both_failed = refresh_observations(
            &state,
            &cache,
            failed("codex", "a"),
            failed("copilot", "b"),
        )
        .await;
        assert_eq!(both_failed["codex"], partial["codex"]);
        assert_eq!(
            both_failed["copilot"]["observedAt"],
            partial["copilot"]["observedAt"]
        );
        assert_eq!(both_failed["copilot"]["stale"], true);

        let recovered = refresh_observations(&state, &cache, fresh("codex", "a", 40.0), None).await;
        assert_eq!(recovered["codex"]["windows"][0]["remainingPercent"], 40.0);
        assert_eq!(recovered["codex"]["stale"], false);
        assert_eq!(recovered["copilot"], Value::Null);
        assert!(recovered["codex"].get("account").is_none());
    }

    #[tokio::test]
    async fn gherkin_unknown_or_changed_account_drops_previous_reading() {
        let (_dir, state) = adopted_state(&["codex", "copilot"]);
        let cache = tokio::sync::Mutex::new(None);
        for bad in [None, failed("codex", "different")] {
            refresh_observations(&state, &cache, fresh("codex", "a", 75.0), None).await;
            assert_eq!(
                refresh_observations(&state, &cache, bad, None).await["codex"],
                Value::Null
            );
            // Old account cannot resurrect a reading discarded on uncertainty.
            assert_eq!(
                refresh_observations(&state, &cache, failed("codex", "a"), None).await["codex"],
                Value::Null
            );
        }
        // Unscoped legacy Copilot success is displayed fresh, never cached.
        let unscoped = fresh("copilot", "b", 60.0)
            .map(|reading| QuotaObservation::fresh(None, reading.windows.unwrap()));
        let fresh_legacy = refresh_observations(&state, &cache, None, unscoped).await;
        assert_eq!(fresh_legacy["copilot"]["stale"], false);
        assert_eq!(
            refresh_observations(&state, &cache, None, failed("copilot", "b")).await["copilot"],
            Value::Null
        );
    }

    #[tokio::test]
    async fn gherkin_changed_workspace_or_tool_revision_invalidates_cached_readings() {
        let (dir, state) = adopted_state(&["codex"]);
        let cache = tokio::sync::Mutex::new(None);
        for workspace_changed in [true, false] {
            refresh_observations(&state, &cache, fresh("codex", "a", 75.0), None).await;
            {
                let mut guard = state.workspace.lock().unwrap();
                let workspace = guard.as_mut().unwrap();
                if workspace_changed {
                    workspace.adopted_identity =
                        Some(Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap()));
                } else {
                    let mut memory = workspace.metadata.read_workspace_memory().unwrap();
                    memory.active_harness_revision += 1;
                    workspace.metadata.write_workspace_memory(&memory);
                }
            }
            assert_eq!(
                refresh_observations(&state, &cache, failed("codex", "a"), None).await["codex"],
                Value::Null
            );
        }
    }

    #[tokio::test]
    async fn gherkin_mid_refresh_scope_change_cannot_restore_cached_reading() {
        let (_dir, state) = adopted_state(&["codex"]);
        let cache = tokio::sync::Mutex::new(None);
        refresh_observations(&state, &cache, fresh("codex", "a", 75.0), None).await;
        let result = refresh_with(
            &state,
            &cache,
            &Mutex::new(None),
            || async {
                let guard = state.workspace.lock().unwrap();
                let workspace = guard.as_ref().unwrap();
                let mut memory = workspace.metadata.read_workspace_memory().unwrap();
                memory.active_harness_revision += 1;
                workspace.metadata.write_workspace_memory(&memory);
                failed("codex", "a")
            },
            || async { None },
            || async { None },
        )
        .await;
        assert!(matches!(result, Err(StatusCode::CONFLICT)));
        assert!(cache.lock().await.is_none());
        assert_eq!(
            refresh_observations(&state, &cache, failed("codex", "a"), None).await["codex"],
            Value::Null
        );
    }

    #[tokio::test]
    async fn refresh_route_returns_429_when_refresh_is_already_in_flight() {
        let (_dir, state) = adopted_state(&["antigravity"]);
        let lock = Arc::new(tokio::sync::Mutex::new(None));
        let route_lock = lock.clone();
        let claude_slot = Arc::new(Mutex::new(None));
        let _held = lock.lock().await;
        let router = Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let lock = route_lock.clone();
                    let claude_slot = claude_slot.clone();
                    async move {
                        refresh_with(
                            &st,
                            &lock,
                            &claude_slot,
                            || async { None },
                            || async { None },
                            || async { None },
                        )
                        .await
                    }
                }),
            )
            .with_state(state);

        let (status, _) = post_refresh(router).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn refresh_route_returns_409_when_workspace_revision_changes_mid_refresh() {
        let (_dir, state) = adopted_state(&["antigravity"]);
        let lock = Arc::new(tokio::sync::Mutex::new(None));
        let claude_slot = Arc::new(Mutex::new(None));
        let router = Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let lock = lock.clone();
                    let claude_slot = claude_slot.clone();
                    async move {
                        let st_for_probe = st.clone();
                        refresh_with(
                            &st,
                            &lock,
                            &claude_slot,
                            || async { None },
                            move || async move {
                                let guard = st_for_probe.workspace.lock().unwrap();
                                let workspace = guard.as_ref().unwrap();
                                let mut memory =
                                    workspace.metadata.read_workspace_memory().unwrap();
                                memory.active_harness_revision += 1;
                                workspace.metadata.write_workspace_memory(&memory);
                                Some(vec![QuotaWindow {
                                    bucket: "Gemini Models".into(),
                                    remaining_percent: 95.0,
                                    minutes: Some(300),
                                    resets_at: None,
                                    unlimited: None,
                                }])
                            },
                            || async { None },
                        )
                        .await
                    }
                }),
            )
            .with_state(state);

        let (status, _) = post_refresh(router).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn claude_rate_limits_report_surfaces_in_refresh_and_is_scoped_to_workspace() {
        let (dir, state) = adopted_state(&["claude-code"]);
        let mut session = crate::test_support::test_session_metadata(
            "claude-session",
            "Claude session",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude-code".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);

        let claude_slot = Arc::new(Mutex::new(None));
        let status = report_claude_rate_limits_with(
            &state,
            &claude_slot,
            "claude-session",
            &json!({
                "fiveHour": { "usedPercentage": 12.5, "resetsAt": 1_800_000_000 },
                "sevenDay": { "usedPercentage": 24.0 }
            }),
            None,
        );
        assert_eq!(status, StatusCode::NO_CONTENT);

        let bad_status = report_claude_rate_limits_with(
            &state,
            &claude_slot,
            "missing-session",
            &json!({}),
            None,
        );
        assert_eq!(bad_status, StatusCode::NOT_FOUND);

        let lock = Arc::new(tokio::sync::Mutex::new(None));
        let slot_for_route = claude_slot.clone();
        let router = Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let lock = lock.clone();
                    let slot = slot_for_route.clone();
                    async move {
                        refresh_with(
                            &st,
                            &lock,
                            &slot,
                            || async { None },
                            || async { None },
                            || async { None },
                        )
                        .await
                    }
                }),
            )
            .with_state(state.clone());

        let (status, body) = post_refresh(router).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["claude-code"]["observedAt"].as_str().is_some());
        assert_eq!(body["claude-code"]["windows"][0]["remainingPercent"], 87.5);
        assert_eq!(body["claude-code"]["windows"][0]["minutes"], 300);
        assert_eq!(body["claude-code"]["windows"][1]["remainingPercent"], 76.0);
        assert_eq!(body["claude-code"]["windows"][1]["minutes"], 10080);

        // Replacing workspace identity hides the previous workspace's passive reading.
        state
            .workspace
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .adopted_identity = Some(Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap()));
        let lock2 = Arc::new(tokio::sync::Mutex::new(None));
        let router2 = Router::new()
            .route(
                "/harnesses/usage/refresh",
                post(move |State(st): State<Arc<AppState>>| {
                    let lock = lock2.clone();
                    let slot = claude_slot.clone();
                    async move {
                        refresh_with(
                            &st,
                            &lock,
                            &slot,
                            || async { None },
                            || async { None },
                            || async { None },
                        )
                        .await
                    }
                }),
            )
            .with_state(state);
        let (status, body) = post_refresh(router2).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["claude-code"], Value::Null);
    }

    #[tokio::test]
    async fn rate_limits_route_rejects_oversized_body_with_413() {
        use axum::extract::DefaultBodyLimit;

        let (dir, state) = adopted_state(&["claude-code"]);
        let mut session = crate::test_support::test_session_metadata(
            "claude-session",
            "Claude session",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        session.harness = "claude-code".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&session);

        let claude_slot = Arc::new(Mutex::new(None));
        let router =
            Router::new()
                .route(
                    "/sessions/:id/rate-limits",
                    post(
                        move |State(st): State<Arc<AppState>>,
                              Path(id): Path<String>,
                              Json(payload): Json<Value>| {
                            let slot = claude_slot.clone();
                            async move {
                                report_claude_rate_limits_with(&st, &slot, &id, &payload, None)
                            }
                        },
                    ),
                )
                .layer(DefaultBodyLimit::max(MAX_RATE_LIMITS_BODY_BYTES))
                .with_state(state);

        let oversized = format!(
            r#"{{"fiveHour":{{"usedPercentage":10}},"padding":"{}"}}"#,
            "x".repeat(MAX_RATE_LIMITS_BODY_BYTES + 64)
        );
        let response = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/sessions/claude-session/rate-limits")
                    .header("content-type", "application/json")
                    .body(Body::from(oversized))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn rate_limits_route_rejects_non_claude_session_and_invalid_payload_with_400() {
        let (dir, state) = adopted_state(&["claude-code", "codex"]);
        let mut codex_session = crate::test_support::test_session_metadata(
            "codex-session",
            "Codex session",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        codex_session.harness = "codex".into();
        let mut claude_session = crate::test_support::test_session_metadata(
            "claude-session",
            "Claude session",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        claude_session.harness = "claude-code".into();
        {
            let guard = state.workspace.lock().unwrap();
            let meta = &guard.as_ref().unwrap().metadata;
            meta.write_session(&codex_session);
            meta.write_session(&claude_session);
        }

        let claude_slot = Arc::new(Mutex::new(None));
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                &claude_slot,
                "codex-session",
                &json!({"fiveHour": {"usedPercentage": 25.0}}),
                None,
            ),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                &claude_slot,
                "claude-session",
                &json!({"fiveHour": {"usedPercentage": 101.0}}),
                None,
            ),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            report_claude_rate_limits_with(
                &state,
                &claude_slot,
                "claude-session",
                &json!({}),
                None
            ),
            StatusCode::BAD_REQUEST
        );
        assert!(claude_slot.lock().unwrap().is_none());
    }
}
