//! One volatile slot per sidecar router. The desktop owns the lease. A reporter
//! can reserve one position and fill only that ticket, never read or finish.
use crate::{
    runtime::{
        codex_diagnostics::{Clock, Delivery, Event, Fields, Kind, Owner, Run},
        terminal_runtime::with_report_generation,
    },
    AppState,
};
use axum::{
    body::Bytes,
    extract::{Extension, Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};
use uuid::Uuid;

type Result<T> = std::result::Result<T, StatusCode>;
const STOP: StatusCode = StatusCode::CONFLICT;
const LEASE: Duration = Duration::from_secs(6);

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "camelCase")]
enum Control {
    Check {
        created: String,
    },
    Start {
        created: String,
        generation: String,
        client: String,
    },
    Status {
        client: String,
    },
    Finish {
        client: String,
    },
    Dismiss {
        client: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    kind: Kind,
    fields: Fields,
    turn: Option<String>,
    tool: Option<String>,
    delivery: Delivery,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "camelCase")]
enum Report {
    Reserve { observed: i64 },
    Submit { ticket: String, sample: Sample },
    Lost { ticket: String },
}

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    session: String,
    created: String,
    workspace: u64,
    generation: Uuid,
}

#[derive(Default)]
pub(crate) struct Hub(Mutex<Option<Slot>>);

struct Slot {
    scope: Scope,
    owner: Owner,
    run: Run,
    renewed: Instant,
    wall: SystemTime,
    started: i64,
    last: Option<i64>,
    pending: Option<(Uuid, Instant)>,
    accepted: usize,
    draining: bool,
    finished: bool,
}
impl Slot {
    fn start(scope: Scope, client: Uuid) -> Self {
        // Account and workspace nonces are private to this slot. Every use
        // also checks the router, loaded workspace instance and live writer.
        let owner = Owner {
            account: Uuid::new_v4(),
            workspace: Uuid::new_v4(),
            writer: scope.generation,
            desktop: client,
        };
        Self {
            scope,
            owner,
            run: Run::start(owner, Clock::now()),
            renewed: Instant::now(),
            wall: SystemTime::now(),
            started: chrono::Utc::now().timestamp_micros(),
            last: None,
            pending: None,
            accepted: 0,
            draining: false,
            finished: false,
        }
    }
    fn current(&self, scope: &Scope) -> bool {
        self.scope == *scope && self.lease_live()
    }
    fn lease_live(&self) -> bool {
        self.renewed.elapsed() < LEASE && self.wall.elapsed().is_ok_and(|age| age < LEASE)
    }
    fn lost(&mut self) -> StatusCode {
        self.pending = None;
        self.run.lost_event();
        STOP
    }
    fn reserve(&mut self, observed: i64) -> Result<Uuid> {
        if self.draining || self.finished || self.run.incomplete() || observed < self.started {
            return Err(STOP);
        }
        if self.pending.is_some()
            || self.last.is_some_and(|last| observed <= last)
            || observed > chrono::Utc::now().timestamp_micros()
        {
            return Err(self.lost());
        }
        let ticket = Uuid::new_v4();
        self.pending = Some((ticket, Instant::now()));
        self.last = Some(observed);
        Ok(ticket)
    }
    fn submit(&mut self, ticket: Uuid, s: Sample) -> Result<()> {
        if self.pending.map(|t| t.0) != Some(ticket) {
            return Err(STOP);
        }
        self.pending = None;
        let event = Event {
            position: self.accepted + 1,
            kind: s.kind,
            fields: s.fields,
            turn: s.turn.as_deref(),
            tool_use: s.tool.as_deref(),
            delivery: s.delivery,
        };
        if !self
            .run
            .record(self.owner, self.run.id(), Clock::now(), event)
        {
            return Err(self.lost());
        }
        self.accepted += 1;
        if self.draining || self.run.admission_closed() {
            self.finish()?;
        }
        Ok(())
    }
    fn request_finish(&mut self) {
        // Freeze admission immediately. The only outstanding ticket either
        // commits before its deadline or invalidates the entire preview.
        self.draining = true;
        if self.pending.is_none() {
            let _ = self.finish();
        }
    }

    fn finish(&mut self) -> Result<()> {
        if self.pending.is_some()
            || !self
                .run
                .finish(self.owner, self.run.id(), Clock::now(), self.accepted)
        {
            return Err(self.lost());
        }
        self.finished = true;
        Ok(())
    }
    fn tick(&mut self) {
        self.run.tick(self.owner, Clock::now());
        if self
            .pending
            .is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(2))
        {
            self.lost();
        }
        if !self.finished && self.run.admission_closed() {
            let _ = self.finish();
        }
    }
    fn view(&mut self) -> Result<Value> {
        if self.run.incomplete() {
            return Ok(json!({"state":"incomplete"}));
        }
        if !self.finished {
            return Ok(json!({"state":"recording","count":self.accepted}));
        }
        let remaining = self.run.remaining_ms(Clock::now()).ok_or(STOP)?;
        let data = self
            .run
            .preview(self.owner, self.run.id(), Clock::now())
            .ok_or(STOP)?;
        Ok(
            json!({"state":"preview","remainingMs":remaining,"rows":serde_json::from_str::<Value>(data).map_err(|_|STOP)?}),
        )
    }
}

// Only retry before entering an operation. A control or one-use ticket
// must never be replayed once a handler has acquired the live fences.
async fn when_live<T>(
    state: &AppState,
    id: &str,
    bearer: Option<&str>,
    op: impl FnOnce(Scope) -> Result<T>,
) -> Result<T> {
    let mut op = Some(op);
    let deadline = Instant::now() + Duration::from_millis(if bearer.is_some() { 60 } else { 900 });
    loop {
        let result = with_live(state, id, bearer, |scope| op.take().ok_or(STOP)?(scope));
        if !matches!(result, Err(StatusCode::SERVICE_UNAVAILABLE))
            || op.is_none()
            || Instant::now() >= deadline
        {
            return result;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn with_live<T>(
    state: &AppState,
    id: &str,
    bearer: Option<&str>,
    op: impl FnOnce(Scope) -> Result<T>,
) -> Result<T> {
    let workspace = state
        .workspace
        .try_lock()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let instance = workspace
        .as_ref()
        .ok_or(STOP)?
        .workflow_observations
        .instance_id();
    let sessions = state
        .sessions
        .try_lock()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let handle = sessions.get(id).ok_or(STOP)?;
    if handle
        .info
        .harness_id
        .as_deref()
        .or(handle.info.harness.as_deref())
        != Some("codex")
        || handle.info.lifecycle_phase != "active"
        || handle.runtime.commands_closed()
        || *handle.kill_tx.borrow()
        || handle.resume_in_progress
    {
        return Err(STOP);
    }
    with_report_generation(id, bearer, |generation| {
        op(Scope {
            session: id.into(),
            created: handle.info.created_at.clone(),
            workspace: instance,
            generation,
        })
    })
    .ok_or(StatusCode::UNAUTHORIZED)?
}

fn maintain(state: &Arc<AppState>, hub: &Arc<Hub>, id: String, run_id: Uuid) {
    let weak = Arc::downgrade(state);
    let slot = Arc::downgrade(hub);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let (Some(state), Some(hub)) = (weak.upgrade(), slot.upgrade()) else {
                break;
            };
            let checked = with_live(&state, &id, None, |scope| {
                let mut guard = hub.0.lock().map_err(|_| STOP)?;
                let s = guard
                    .as_mut()
                    .filter(|s| s.run.id() == run_id)
                    .ok_or(STOP)?;
                if !s.current(&scope) {
                    return Err(STOP);
                }
                s.tick();
                if s.run.closed() {
                    return Err(STOP);
                }
                Ok(())
            });
            // A contended application lock establishes neither authority nor
            // revocation. Keep time moving without granting a read or renewal.
            if checked == Err(StatusCode::SERVICE_UNAVAILABLE) {
                let Ok(mut guard) = hub.0.lock() else { break };
                let Some(s) = guard.as_mut().filter(|s| s.run.id() == run_id) else {
                    break;
                };
                s.tick();
                if !s.run.closed() && s.lease_live() {
                    continue;
                }
                *guard = None;
                break;
            }
            if checked.is_err() {
                let Ok(mut guard) = hub.0.lock() else { break };
                if guard.as_ref().is_some_and(|s| s.run.id() == run_id) {
                    *guard = None;
                }
                break;
            }
        }
    });
}

fn reply(result: Result<Value>) -> Response {
    let mut res = match result {
        Ok(v) => Json(v).into_response(),
        Err(status) => status.into_response(),
    };
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    res
}

pub(crate) async fn control(
    State(state): State<Arc<AppState>>,
    Extension(hub): Extension<Arc<Hub>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !super::api_auth::desktop_token_matches(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(req) = crate::harness::definition::parse_strict_json::<Control>(&body, 2048) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    reply(
        when_live(&state, &id, None, |scope| {
            let mut guard = hub.0.lock().map_err(|_| STOP)?;
            match req {
                Control::Check { created } if created == scope.created => {
                    Ok(json!({"generation":scope.generation.to_string(),"format":Run::FORMAT}))
                }
                Control::Start {
                    created,
                    generation,
                    client,
                } if created == scope.created
                    && generation == scope.generation.to_string()
                    && guard.is_none() =>
                {
                    let s = Slot::start(scope, Uuid::parse_str(&client).map_err(|_| STOP)?);
                    maintain(&state, &hub, id.clone(), s.run.id());
                    *guard = Some(s);
                    Ok(json!({"state":"recording","count":0}))
                }
                Control::Check { .. } | Control::Start { .. } => Err(STOP),
                ref action => {
                    let client = match action {
                        Control::Status { client }
                        | Control::Finish { client }
                        | Control::Dismiss { client } => client,
                        _ => return Err(STOP),
                    };
                    let s = guard
                        .as_mut()
                        .filter(|s| s.owner.desktop.to_string() == *client && s.current(&scope))
                        .ok_or(STOP)?;
                    if matches!(action, Control::Dismiss { .. }) {
                        *guard = None;
                        return Ok(json!({}));
                    }
                    s.renewed = Instant::now();
                    s.wall = SystemTime::now();
                    s.tick();
                    if matches!(action, Control::Finish { .. }) && !s.finished {
                        s.request_finish();
                    }
                    s.view()
                }
            }
        })
        .await,
    )
}

pub(crate) async fn report(
    State(state): State<Arc<AppState>>,
    Extension(hub): Extension<Arc<Hub>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(token) = super::api_auth::bearer_token(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let req = crate::harness::definition::parse_strict_json::<Report>(&body, 2048);
    reply(
        when_live(&state, &id, Some(token), |scope| {
            let mut guard = hub.0.lock().map_err(|_| STOP)?;
            let s = guard.as_mut().filter(|s| s.current(&scope)).ok_or(STOP)?;
            s.tick();
            // After close the desktop alone decides when to drop the preview.
            if s.finished || s.run.closed() {
                return Err(STOP);
            }
            match req.map_err(|_| s.lost())? {
                Report::Reserve { observed } => {
                    Ok(json!({"ticket":s.reserve(observed)?.to_string()}))
                }
                Report::Submit { ticket, sample } => {
                    s.submit(Uuid::parse_str(&ticket).map_err(|_| STOP)?, sample)?;
                    Ok(json!({}))
                }
                Report::Lost { ticket } => {
                    if s.pending.is_some_and(|t| t.0.to_string() == ticket) {
                        s.lost();
                    }
                    Err(STOP)
                }
            }
        })
        .await,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn scope() -> Scope {
        Scope {
            session: "s".into(),
            workspace: 1,
            generation: Uuid::new_v4(),
            created: "c".into(),
        }
    }
    fn sample() -> Sample {
        serde_json::from_str(r#"{"kind":"PermissionRequest","turn":"private-turn","tool":"private-call","delivery":"Posted","fields":{"model":true,"permission_mode":false,"tool_response":false,"hook_event_name":true,"tool_name":true}}"#).unwrap()
    }
    #[test]
    fn admission_is_single_use_and_finish_requires_drained_work() {
        let mut slot = Slot::start(scope(), Uuid::new_v4());
        assert!(slot.finish().is_err());
        let mut slot = Slot::start(scope(), Uuid::new_v4());
        let ticket = slot.reserve(i64::MAX).unwrap_err();
        assert_eq!(ticket, StatusCode::CONFLICT);
        let mut slot = Slot::start(scope(), Uuid::new_v4());
        slot.reserve(slot.started).unwrap();
        assert!(slot.finish().is_err());
        assert!(slot.run.incomplete());
        let mut slot = Slot::start(scope(), Uuid::new_v4());
        let ticket = slot.reserve(slot.started).unwrap();
        slot.submit(ticket, sample()).unwrap();
        slot.finish().unwrap();
        let result = slot.view().unwrap().to_string();
        assert!(!result.contains("private"));
        assert!(result.contains("PermissionRequest"));
        assert!(slot.submit(ticket, sample()).is_err());
    }
    #[test]
    fn finish_freezes_admission_and_drains_an_existing_ticket() {
        let mut slot = Slot::start(scope(), Uuid::new_v4());
        let ticket = slot.reserve(slot.started).unwrap();
        slot.request_finish();
        assert!(slot.reserve(slot.started + 1).is_err());
        assert!(!slot.finished);
        slot.submit(ticket, sample()).unwrap();
        assert!(slot.finished);
        assert_eq!(slot.view().unwrap()["state"], "preview");
    }
    #[test]
    fn refused_generation_expired_lease_and_overlapping_admission() {
        let mut slot = Slot::start(scope(), Uuid::new_v4());
        let mut other = slot.scope.clone();
        other.generation = Uuid::new_v4();
        assert!(!slot.current(&other));
        slot.reserve(slot.started).unwrap();
        assert!(slot.reserve(slot.started + 1).is_err());
        assert!(slot.run.incomplete());
        slot.renewed -= Duration::from_secs(10);
        assert!(!slot.current(&slot.scope));
    }
    #[test]
    fn only_typed_records_cross_the_boundary() {
        for text in [
            r#"{"action":"reserve","observed":0,"output":"private"}"#,
            r#"{"action":"reserve","observed":1,"observed":2}"#,
            r#"{"action":"start"}"#,
        ] {
            assert!(
                crate::harness::definition::parse_strict_json::<Report>(text.as_bytes(), 2048)
                    .is_err()
            );
        }
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn real_reporter_and_desktop_are_separate_and_revoked_on_resume() {
        use crate::runtime::terminal_runtime::{
            clear_workflow_report_token, set_workflow_report_token,
        };
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let _token = crate::test_support::open_plan_token::set("hook-desktop").await;
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = Uuid::new_v4().to_string();
        let (runtime, _commands) = crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        let mut info =
            crate::test_support::test_session_info(&id, "fixture", "/tmp", "running", "now");
        info.harness_id = Some("codex".into());
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info,
                runtime,
                active_work_hook: false,
                kill_tx: tokio::sync::watch::channel(false).0,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: Default::default(),
            },
        );
        set_workflow_report_token(&id, "hook-session".into());
        let app = crate::build_router_with_access(
            state.clone(),
            crate::http::api_auth::ApiAccess::enforced("renderer".into()),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let base = format!("http://127.0.0.1:{port}/sessions/{id}/codex-diagnostic");
        let control = || client.post(format!("{base}-control"));
        let desktop = || control().header("x-orkworks-open-plan-token", "hook-desktop");
        let check = json!({"action":"check","created":"now"});
        for denied in [
            control().bearer_auth("hook-session"),
            control().header("x-orkworks-renderer-token", "renderer"),
        ] {
            assert_eq!(
                denied.json(&check).send().await.unwrap().status(),
                StatusCode::UNAUTHORIZED
            );
        }
        let reserve = json!({"action":"reserve","observed":chrono::Utc::now().timestamp_micros()});
        let report = || client.post(format!("{base}-report")).json(&reserve);
        assert_eq!(
            report()
                .bearer_auth("hook-session")
                .send()
                .await
                .unwrap()
                .status(),
            STOP
        );
        assert_eq!(
            report()
                .header("x-orkworks-open-plan-token", "hook-desktop")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let checked = desktop()
            .json(&check)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let owner = Uuid::new_v4().to_string();
        let start = json!({"action":"start","generation":checked["generation"],"created":"now","client":owner});
        desktop()
            .json(&start)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let home = dir.path().to_owned();
        let session = id.clone();
        tokio::task::spawn_blocking(move||{
            for event in ["PreToolUse","PostToolUse"] {
                let mut child=Command::new("bash")
                    .arg(concat!(env!("CARGO_MANIFEST_DIR"),"/scripts/report-harness-event.sh"))
                    .args(["--marker","orkworks:harness-integration:v2:codex","--event",event])
                    .env_clear().env("PATH",std::env::var_os("PATH").unwrap())
                    .env("HOME",&home).env("ORKWORKS_PORT",port.to_string()).env("ORKWORKS_SESSION_ID",&session)
                    .env("ORKWORKS_REPORT_TOKEN","hook-session").env("ORKWORKS_CODEX_DIAGNOSTIC_PROTOCOL","1")
                    .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
                child.stdin.take().unwrap().write_all(br#"{"tool_use_id":"private-call","tool_input":"private-command","turn_id":"private-turn"}"#).unwrap();
                let result=child.wait_with_output().unwrap();
                assert!(result.status.success() && result.stdout.is_empty() && result.stderr.is_empty());
            }
            assert!(!home.join(".orkworks/hook-scripts/report-harness-event-diagnostic.json").exists());
        }).await.unwrap();
        let status = json!({"action":"status","client":owner});
        let res = desktop()
            .json(&json!({"action":"finish","client":owner}))
            .send()
            .await
            .unwrap();
        assert_eq!(res.headers()["cache-control"], "no-store");
        let result = res.json::<Value>().await.unwrap();
        assert_eq!(result["state"], "preview");
        assert_eq!(result["rows"][1]["tool_use"], 1);
        assert_eq!(result["rows"][0]["kind"], "PreToolUse");
        assert!(!result.to_string().contains("private"));
        let invalid = client
            .post(format!("{base}-report"))
            .bearer_auth("hook-session")
            .body("{")
            .send()
            .await
            .unwrap();
        assert_eq!(invalid.status(), STOP);
        let after = desktop()
            .json(&status)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(after["state"], "preview");
        let contended = state.clone();
        tokio::task::spawn_blocking(move || {
            let _held = contended.workspace.lock().unwrap();
            std::thread::sleep(Duration::from_millis(620));
        })
        .await
        .unwrap();
        let after = desktop()
            .json(&status)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(after["state"], "preview");
        set_workflow_report_token(&id, "replacement".into());
        assert_eq!(desktop().json(&status).send().await.unwrap().status(), STOP);
        assert_eq!(
            report()
                .bearer_auth("hook-session")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        clear_workflow_report_token(&id);
        server.abort();
    }
}
