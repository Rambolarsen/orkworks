use crate::runtime::session_runtime::STARTUP_PENDING_INPUT_BYTES as QUEUED_INPUT_CAP_BYTES;
use crate::workspace_runtime::iso_now;
use crate::{metadata, peon, AppState};
use axum::extract::ws::{Message, WebSocket};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};

#[cfg(unix)]
use portable_pty::unix::UnixPtySystem;
#[cfg(windows)]
use portable_pty::win::conpty::ConPtySystem;

pub(crate) fn terminal_env_overrides() -> Vec<(String, String)> {
    vec![
        ("TERM".into(), "xterm-256color".into()),
        ("COLORTERM".into(), "truecolor".into()),
        ("FORCE_COLOR".into(), "1".into()),
        ("CLICOLOR".into(), "1".into()),
        ("TERM_PROGRAM".into(), "OrkWorks".into()),
    ]
}

/// `report_token` completes the reporting capability described by ADR 0042 /
/// the workflow-observation feedback loop design's "Explicit agent
/// reporting" section: every spawned session already receives
/// `ORKWORKS_SESSION_ID` and `ORKWORKS_PORT`, and this adds
/// `ORKWORKS_REPORT_TOKEN` so a coding agent inside the session can call
/// `POST /sessions/:id/workflow-observations` without a harness-specific
/// protocol.
#[cfg(test)]
pub(crate) fn session_env_overrides(
    session_id: &str,
    port: Option<u16>,
    report_token: &str,
) -> Vec<(String, String)> {
    session_env_overrides_with_prompt_generation(session_id, port, report_token, None)
}

pub(crate) fn session_env_overrides_with_prompt_generation(
    session_id: &str,
    port: Option<u16>,
    report_token: &str,
    prompt_hook_generation: Option<&str>,
) -> Vec<(String, String)> {
    let mut env = vec![
        ("ORKWORKS_SESSION_ID".into(), session_id.to_string()),
        ("ORKWORKS_REPORT_TOKEN".into(), report_token.to_string()),
    ];
    if let Some(port) = port {
        env.push(("ORKWORKS_PORT".into(), port.to_string()));
    }
    if let Some(generation) = prompt_hook_generation {
        env.push((
            "ORKWORKS_PROMPT_HOOK_GENERATION".into(),
            generation.to_string(),
        ));
    }
    env
}

// ---------------------------------------------------------------------------
// Workflow-observation reporting capability
// ---------------------------------------------------------------------------
//
// Every live session gets an independent 256-bit random reporting capability
// (ADR 0042). The token is generated here from OS randomness, handed to the
// spawned child as `ORKWORKS_REPORT_TOKEN` via `session_env_overrides`, and
// tracked in this process-local registry so the explicit-report HTTP
// adapter (`http::workflow_observation_handlers`) can authenticate a bearer
// token without the token ever being persisted to disk, serialized, or
// logged. The registry is intentionally *not* a field on `SessionHandle` or
// `AppState`: both of those structs are constructed via explicit field
// literals across several files outside this task's scope (session
// creation/resume handlers, Peon runtime tests, retention tests), so adding
// a required field there would force edits to files this task must not
// touch. A session-id-keyed process-local table gives the same per-session,
// in-memory-only, resume-replaced semantics without that footprint; entries
// are seeded by `start_session_runtime` (this module's only production
// caller) and removed by `clear_ended_session_tracking` alongside the other
// per-session side tables it already clears.

/// Number of authenticated report attempts a single session may make before
/// `record_report_attempt` starts returning `false`. This is an HTTP-layer,
/// pre-persistence cap, distinct from `workflow_observations`' own
/// 60-accepted-per-minute cap enforced after persistence.
pub(crate) const WORKFLOW_REPORT_RATE_LIMIT: usize = 30;
pub(crate) const WORKFLOW_REPORT_RATE_WINDOW: Duration = Duration::from_secs(60);

pub(crate) fn with_report_generation<T>(
    id: &str,
    bearer: Option<&str>,
    op: impl FnOnce(uuid::Uuid) -> T,
) -> Option<T> {
    let registry = report_capabilities().lock().ok()?;
    let live = registry.get(id)?;
    if bearer.is_some_and(|b| !constant_time_eq(&live.token, b)) {
        return None;
    }
    Some(op(live.generation))
}

struct ReportCapability {
    generation: uuid::Uuid,
    token: String,
    attempts: StdMutex<VecDeque<Instant>>,
}

fn report_capabilities() -> &'static StdMutex<HashMap<String, Arc<ReportCapability>>> {
    static REGISTRY: OnceLock<StdMutex<HashMap<String, Arc<ReportCapability>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| StdMutex::new(HashMap::new()))
}

/// Installs (or replaces, on resume) the live reporting capability for
/// `session_id`. Never logged; the token only ever travels into the child
/// process's environment and this in-memory table.
pub(crate) fn set_workflow_report_token(session_id: &str, token: String) {
    report_capabilities().lock().unwrap().insert(
        session_id.to_string(),
        Arc::new(ReportCapability {
            generation: uuid::Uuid::new_v4(),
            token,
            attempts: StdMutex::new(VecDeque::new()),
        }),
    );
}

#[cfg(test)]
pub(crate) fn has_workflow_report_capability(session_id: &str) -> bool {
    report_capabilities()
        .lock()
        .unwrap()
        .contains_key(session_id)
}

/// Removes `session_id`'s reporting capability, so a token issued to a
/// now-dead session can never authenticate a later request even if an
/// attacker captured it beforehand.
pub(crate) fn clear_workflow_report_token(session_id: &str) {
    report_capabilities().lock().unwrap().remove(session_id);
}

/// Removes a capability only when it is still the one issued by the caller.
/// A resumed runtime may have replaced the session's capability in the
/// meantime, and an older startup failure must not revoke the replacement.
pub(crate) fn clear_workflow_report_token_if_matches(session_id: &str, token: &str) {
    let mut registry = report_capabilities().lock().unwrap();
    if registry
        .get(session_id)
        .is_some_and(|capability| constant_time_eq(&capability.token, token))
    {
        registry.remove(session_id);
    }
}

/// Constant-time-compares `candidate` against the live token for
/// `session_id`. Returns `false` uniformly for an unknown session id or a
/// wrong token, so a caller cannot use response shape/timing to learn
/// whether a session id exists.
pub(crate) fn verify_workflow_report_token(session_id: &str, candidate: &str) -> bool {
    let registry = report_capabilities().lock().unwrap();
    match registry.get(session_id) {
        Some(capability) => constant_time_eq(&capability.token, candidate),
        None => false,
    }
}

/// Resolves a live report capability back to its owning session. Completion
/// callbacks authenticate with the capability only, so callers cannot claim
/// that another session performed the work.
pub(crate) fn workflow_report_session_for_token(candidate: &str) -> Option<String> {
    let registry = report_capabilities().lock().unwrap();
    registry.iter().find_map(|(session_id, capability)| {
        constant_time_eq(&capability.token, candidate).then(|| session_id.clone())
    })
}

use crate::http::api_auth::constant_time_eq;

/// Records one authenticated report attempt for `session_id` and reports
/// whether it is within `WORKFLOW_REPORT_RATE_LIMIT` attempts over the
/// trailing `WORKFLOW_REPORT_RATE_WINDOW`. Returns `false` (without
/// recording anything) for a session with no live capability, so this must
/// only be called after `verify_workflow_report_token` has already
/// succeeded.
pub(crate) fn record_report_attempt(session_id: &str) -> bool {
    let registry = report_capabilities().lock().unwrap();
    let Some(capability) = registry.get(session_id) else {
        return false;
    };
    let mut attempts = capability.attempts.lock().unwrap();
    let now = Instant::now();
    while let Some(&oldest) = attempts.front() {
        if now.duration_since(oldest) > WORKFLOW_REPORT_RATE_WINDOW {
            attempts.pop_front();
        } else {
            break;
        }
    }
    if attempts.len() >= WORKFLOW_REPORT_RATE_LIMIT {
        false
    } else {
        attempts.push_back(now);
        true
    }
}

#[cfg(test)]
thread_local! {
    // Thread-local, not a shared global: `#[tokio::test]` defaults to a
    // fresh single-threaded ("current_thread") runtime per test, so every
    // task the test itself spawns (including inside
    // `start_session_runtime`) stays on this same OS thread. Scoping the
    // flag per-thread means one test forcing a failure can never leak into
    // an unrelated test running concurrently on its own thread.
    static FORCE_TOKEN_GENERATION_FAILURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Test-only seam for "OS randomness fails, so session creation/resume must
/// fail before spawning a child" (ADR 0042).
#[cfg(test)]
pub(crate) struct ForceTokenGenerationFailure {
    _private: (),
}

#[cfg(test)]
impl ForceTokenGenerationFailure {
    pub(crate) fn enable() -> Self {
        FORCE_TOKEN_GENERATION_FAILURE.with(|flag| flag.set(true));
        Self { _private: () }
    }
}

#[cfg(test)]
impl Drop for ForceTokenGenerationFailure {
    fn drop(&mut self) {
        FORCE_TOKEN_GENERATION_FAILURE.with(|flag| flag.set(false));
    }
}

/// Generates a fresh 256-bit reporting capability token from OS randomness,
/// hex-encoded to 64 lowercase hex characters. Never predictable, never
/// empty: a `getrandom` failure is propagated so the caller aborts session
/// startup before spawning a child rather than starting a reportable
/// session with a weak token.
pub(crate) fn new_workflow_report_token() -> Result<String, getrandom::Error> {
    #[cfg(test)]
    if FORCE_TOKEN_GENERATION_FAILURE.with(|flag| flag.get()) {
        return Err(getrandom::Error::UNEXPECTED);
    }
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(hex::encode(bytes))
}

#[derive(Debug, PartialEq)]
pub(crate) enum TerminalAction {
    Input(String),
    Resize { rows: u16, cols: u16 },
    Kill,
    Noop,
}

/// Buffers terminal actions that arrive while a previous command is still being sent to
/// the PTY runtime, so the websocket read loop can keep polling for Close without silently
/// dropping keystrokes typed during that (normally sub-millisecond) window.
///
/// Input and Resize entries preserve arrival order (the PTY writer applies RuntimeCommands in
/// strict send order, and a full-screen app can misbehave if it sees keys/output at the wrong
/// size), while consecutive same-type pushes still coalesce into one entry. Kill always drains
/// last so nothing typed or resized before it is discarded in favor of ending the session.
#[derive(Debug, PartialEq)]
enum QueuedItem {
    Input(String),
    Resize { rows: u16, cols: u16 },
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct PendingActionQueue {
    items: std::collections::VecDeque<QueuedItem>,
    input_bytes: usize,
    kill: bool,
}

impl PendingActionQueue {
    /// Returns `true` if this action's input was dropped for exceeding the queue's cap.
    pub(crate) fn push(&mut self, action: TerminalAction) -> bool {
        match action {
            TerminalAction::Input(data) => {
                if self.input_bytes + data.len() > QUEUED_INPUT_CAP_BYTES {
                    return true;
                }
                self.input_bytes += data.len();
                if let Some(QueuedItem::Input(existing)) = self.items.back_mut() {
                    existing.push_str(&data);
                } else {
                    self.items.push_back(QueuedItem::Input(data));
                }
                false
            }
            TerminalAction::Resize { rows, cols } => {
                if let Some(QueuedItem::Resize { rows: r, cols: c }) = self.items.back_mut() {
                    *r = rows;
                    *c = cols;
                } else {
                    self.items.push_back(QueuedItem::Resize { rows, cols });
                }
                false
            }
            TerminalAction::Kill => {
                self.kill = true;
                false
            }
            TerminalAction::Noop => false,
        }
    }

    pub(crate) fn take_next(&mut self) -> Option<TerminalAction> {
        if let Some(item) = self.items.pop_front() {
            return Some(match item {
                QueuedItem::Input(data) => {
                    self.input_bytes -= data.len();
                    TerminalAction::Input(data)
                }
                QueuedItem::Resize { rows, cols } => TerminalAction::Resize { rows, cols },
            });
        }
        if self.kill {
            self.kill = false;
            return Some(TerminalAction::Kill);
        }
        None
    }
}

pub(crate) fn dispatch_terminal_message(msg: &serde_json::Value) -> TerminalAction {
    match msg["type"].as_str() {
        Some("input") => {
            let data = msg["data"].as_str().unwrap_or("").to_string();
            TerminalAction::Input(data)
        }
        Some("resize") => {
            let (Ok(rows), Ok(cols)) = (
                u16::try_from(msg["rows"].as_u64().unwrap_or(24)),
                u16::try_from(msg["cols"].as_u64().unwrap_or(80)),
            ) else {
                return TerminalAction::Noop;
            };
            if rows == 0 || cols == 0 {
                return TerminalAction::Noop;
            }
            TerminalAction::Resize { rows, cols }
        }
        Some("kill") => TerminalAction::Kill,
        _ => TerminalAction::Noop,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TerminalCommandFailure {
    Busy,
    Rejected,
}

type PendingCommandFuture =
    Pin<Box<dyn Future<Output = Result<(), TerminalCommandFailure>> + Send>>;

fn spawn_command_future(
    state: Arc<AppState>,
    id: String,
    action: TerminalAction,
    identity: &crate::runtime::session_runtime::RuntimeIdentity,
) -> Option<PendingCommandFuture> {
    match action {
        TerminalAction::Input(data) => {
            let identity = identity.clone();
            let sender = state
                .sessions
                .lock()
                .unwrap()
                .get(&id)
                .filter(|handle| handle.runtime.matches_identity(&identity))
                .map(|handle| handle.runtime.control_tx.clone());
            Some(Box::pin(async move {
                let sender = sender.ok_or(TerminalCommandFailure::Rejected)?;
                submit_input_with_admission(&state, &id, &identity, &sender, data, |send| send())
                    .await
            }))
        }
        TerminalAction::Resize { rows, cols } => Some(Box::pin(async move {
            crate::runtime::session_runtime::apply_runtime_size_without_waiting_for_persistence(
                &state, &id, rows, cols,
            )
            .await
            .map_err(|_| TerminalCommandFailure::Rejected)
        })),
        TerminalAction::Kill => {
            let identity = identity.clone();
            Some(Box::pin(async move {
                crate::runtime::session_runtime::send_runtime_kill(&state, &id, Some(&identity))
                    .map_err(|_| TerminalCommandFailure::Rejected)
            }))
        }
        TerminalAction::Noop => None,
    }
}

/// Whether the terminal currently looks like it's mid password-prompt. Must
/// be captured before an input is dispatched to the PTY, not after delivery
/// completes — by the time an async send resolves, the child may already
/// have echoed enough new output to scroll the prompt out of the detection
/// window, which would misclassify a submitted secret as safe to persist.
struct InputSensitivity {
    generation: u64,
    revision: u64,
    sensitive: bool,
}

fn prepare_input_sensitivity(state: &Arc<AppState>, id: &str) -> InputSensitivity {
    let captured = {
        let sessions = state.sessions.lock().unwrap();
        sessions.get(id).map(|handle| {
            (
                handle.runtime.run_generation(),
                handle.output_buffer.sensitivity_snapshot(),
            )
        })
    };
    let Some((generation, snapshot)) = captured else {
        return InputSensitivity {
            generation: 0,
            revision: 0,
            sensitive: true,
        };
    };
    // Shared text references and a strict byte budget bound first-key work.
    // Neither normalization nor classification runs under application locks.
    let sensitive = snapshot.classify();
    {
        let mut sessions = state.sessions.lock().unwrap();
        if let Some(handle) = sessions.get_mut(id) {
            if handle.runtime.run_generation() == generation {
                handle
                    .output_buffer
                    .cache_sensitivity(snapshot.revision, sensitive);
            }
        }
    }
    InputSensitivity {
        generation,
        revision: snapshot.revision,
        sensitive,
    }
}

impl InputSensitivity {
    fn current(&self, handle: &crate::SessionHandle) -> bool {
        self.generation == handle.runtime.run_generation()
            && self.revision == handle.output_buffer.revision()
    }
}

fn validate_input_sensitivity(
    state: &Arc<AppState>,
    id: &str,
    captured: &InputSensitivity,
) -> (bool, u64) {
    let sessions = state.sessions.lock().unwrap();
    sessions
        .get(id)
        .map(|handle| {
            (
                captured.sensitive || !captured.current(handle),
                handle.runtime.peon_output_revision,
            )
        })
        .unwrap_or((true, 0))
}

fn snapshot_input_context(state: &Arc<AppState>, id: &str) -> (bool, u64) {
    let captured = prepare_input_sensitivity(state, id);
    validate_input_sensitivity(state, id, &captured)
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
struct ClaudeEscape {
    request: (String, String, super::prompt_authority::Completion),
    review: Option<peon::SensitivitySnapshot>,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl ClaudeEscape {
    fn capture(state: &AppState, id: &str, data: &str, context: &InputSensitivity) -> Option<Self> {
        if data != "\x1b" {
            return None;
        }
        let review = {
            let sessions = state.sessions.lock().unwrap();
            let handle = sessions.get(id)?;
            if !context.current(handle) {
                return None;
            }
            context
                .sensitive
                .then(|| handle.output_buffer.sensitivity_snapshot())
                .filter(|s| s.oversized())
        };
        let request = super::prompt_authority::registry().claude_escape(
            id,
            data,
            context.sensitive && review.is_none(),
        )?;
        Some(Self { request, review })
    }

    fn checked(self) -> Option<(String, String, super::prompt_authority::Completion)> {
        self.review
            .is_none_or(|snapshot| snapshot.permits_claude_escape())
            .then_some(self.request)
    }
}

struct PendingTerminalInput {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    claude_escape: Option<(String, String, super::prompt_authority::Completion)>,
    data: String,
    is_sensitive: bool,
    output_boundary: u64,
    identity_reset_prepared: bool,
    summary: Option<metadata::SummaryWritePosition>,
}

/// The PTY control channel is the delivery authority. Only advance metadata
/// after its command future succeeds; a closed channel means the user input
/// was rejected and must leave any prompt state intact.
fn record_input_after_delivery(
    state: &Arc<AppState>,
    id: &str,
    pending: Option<&PendingTerminalInput>,
    result: &Result<(), ()>,
    allow_deferred_sync: bool,
    #[cfg(test)] diag: Option<&crate::runtime::session_runtime::InputOwnerDiagnostics>,
) -> Option<metadata::session_transactions::PlainInputDirectorySync> {
    if let Some(input) = pending {
        if result.is_ok() {
            let sync = record_terminal_input_impl(
                state,
                id,
                &input.data,
                Some(input.is_sensitive),
                Some(input.output_boundary),
                input.summary.as_ref(),
                allow_deferred_sync && !input.identity_reset_prepared,
                #[cfg(test)]
                diag,
            )
            .and_then(|recorded| recorded.deferred_sync);
            if input.identity_reset_prepared {
                #[cfg(test)]
                if let Some(diag) = diag {
                    diag.set_stage(crate::runtime::session_runtime::InputOwnerStage::BookkeepingFinalizingIdentityReset);
                }
                crate::session_application::SessionApplication::new(state.clone())
                    .commit_prompt_identity_reset_after_input(id);
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            if let Some((generation, native, event)) = &input.claude_escape {
                super::claude_inventory::schedule(state, id, generation, native, event.clone());
            }
            return sync;
        } else if input.identity_reset_prepared {
            #[cfg(test)]
            if let Some(diag) = diag {
                diag.set_stage(crate::runtime::session_runtime::InputOwnerStage::BookkeepingFinalizingIdentityReset);
            }
            let application = crate::session_application::SessionApplication::new(state.clone());
            application.cancel_codex_identity_reset(id);
            application.cancel_prompt_identity_reset(id);
        }
    }
    None
}

fn capture_pending_terminal_input(
    state: &Arc<AppState>,
    id: &str,
    data: String,
    context: &InputSensitivity,
) -> PendingTerminalInput {
    let (is_sensitive, output_boundary) = validate_input_sensitivity(state, id, context);
    let mut pending = PendingTerminalInput {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        claude_escape: None,
        data,
        is_sensitive,
        output_boundary,
        identity_reset_prepared: false,
        summary: None,
    };
    // Parse a copy only for a potentially submitted, non-sensitive line.
    if is_sensitive || !pending.data.contains(['\r', '\n']) {
        return pending;
    }
    let mut buffer = state
        .peon
        .input_buf
        .read()
        .unwrap()
        .get(id)
        .cloned()
        .unwrap_or_default();
    let (line, _) = collect_input_line(&mut buffer, &pending.data);
    let Some(line) = line else {
        return pending;
    };
    let application = crate::session_application::SessionApplication::new(state.clone());
    let reset = application.is_persisted_harness_label_reset(id, &line);
    if reset || peon::is_descriptive_input(&line.chars().take(100).collect::<String>()) {
        let workspace = state.workspace.lock().unwrap();
        let sessions = state.sessions.lock().unwrap();
        let handle = sessions.get(id);
        let clearable =
            handle.is_some_and(crate::runtime::observed_status::can_clear_input_summary);
        match workspace.as_ref() {
            // SQL decides in the session's lane whether the summary may go.
            Some(workspace) if workspace.metadata.sql_store().is_some() => {
                pending.summary = handle
                    .and_then(|handle| metadata::SummaryWritePosition::from_live(&handle.info));
            }
            Some(workspace) if clearable => {
                match workspace.metadata.capture_summary_write_position(id) {
                    Ok(position) => pending.summary = position,
                    Err(_) => {
                        tracing::warn!("could not capture summary before input")
                    }
                }
            }
            _ => {}
        }
    }
    if reset {
        pending.identity_reset_prepared = application.prepare_codex_identity_reset(id)
            || application.prepare_prompt_identity_reset(id, line.trim());
    }
    pending
}

/// Scans one raw PTY input frame for both the label-worthy completed line (if
/// any) and whether the frame contains a genuine outside-paste line
/// terminator. Answering both questions from a single pass is what keeps the
/// label path and the working-transition decision from disagreeing about
/// where bracketed paste (`ESC[200~ ... ESC[201~`) begins or ends: xterm
/// wraps a paste in those markers and delivers it as one frame, and embedded
/// newlines there are literal pasted text being inserted, not the user
/// pressing Enter to submit.
pub(crate) fn collect_input_line(buf: &mut String, data: &str) -> (Option<String>, bool) {
    let mut result: Option<String> = None;
    let mut line_completed = false;
    let mut in_paste = false;
    let mut chars = data.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' | '\n' if !in_paste => {
                // Full, untruncated line. The only caller (record_terminal_input)
                // truncates it to a display-bounded label before persisting —
                // the full line is not retained anywhere past this point.
                line_completed = true;
                let line = buf.trim().to_string();
                buf.clear();
                if !line.is_empty() && result.is_none() {
                    result = Some(line);
                }
            }
            '\r' | '\n' => {
                // Inside bracketed paste: literal pasted text, not a submit.
                buf.push(ch);
            }
            '\x7f' => {
                buf.pop();
            }
            '\x03' | '\x04' => {
                buf.clear();
            }
            '\x1b' => {
                match chars.peek().copied() {
                    Some('[') => {
                        // CSI: ESC [ params letter/~. Bracketed paste is the
                        // params "200"/"201" with final byte '~'.
                        chars.next();
                        let mut params = String::new();
                        let mut final_byte = None;
                        while let Some(&c) = chars.peek() {
                            chars.next();
                            if c.is_ascii_alphabetic() || c == '~' {
                                final_byte = Some(c);
                                break;
                            }
                            params.push(c);
                        }
                        if final_byte == Some('~') {
                            match params.as_str() {
                                "200" => in_paste = true,
                                "201" => in_paste = false,
                                _ => {}
                            }
                        }
                    }
                    Some('O') => {
                        // SS3: ESC O letter (arrows/F1-F4 in application cursor mode)
                        chars.next();
                        if chars
                            .peek()
                            .map(|c| c.is_ascii_alphabetic())
                            .unwrap_or(false)
                        {
                            chars.next();
                        }
                    }
                    Some(']') => {
                        // OSC: ESC ] ... BEL or ESC \
                        chars.next();
                        while let Some(c) = chars.next() {
                            if c == '\x07' {
                                break;
                            }
                            if c == '\x1b' {
                                if chars.peek() == Some(&'\\') {
                                    chars.next();
                                }
                                break;
                            }
                        }
                    }
                    Some(_) => {
                        chars.next();
                    } // alt-key: ESC + one char
                    None => {} // bare ESC at end of frame
                }
            }
            ch if !ch.is_ascii_control() => {
                buf.push(ch);
            }
            _ => {}
        }
    }
    (result, line_completed)
}

/// Returns whether a PTY input frame contains a mouse button report. SGR
/// reports are preferred by xterm.js; the legacy X10 form is retained for
/// terminals that still emit it. Mouse motion and wheel reports are excluded
/// so merely moving or scrolling over a Codex prompt cannot clear attention.
fn contains_mouse_button_event(data: &str) -> bool {
    data.match_indices("\x1b[").any(|(index, _)| {
        let report = &data[index + 2..];
        if let Some(sgr) = report.strip_prefix('<') {
            // Stop at the first non-digit, including malformed report prefixes.
            let Some(end) = sgr.find(|ch: char| !ch.is_ascii_digit()) else {
                return false;
            };
            let (code, tail) = sgr.split_at(end);
            let Some(coordinates) = tail.strip_prefix(';') else {
                return false;
            };
            return code.parse::<u16>().is_ok_and(|code| code < 32)
                && coordinates.contains(['M', 'm']);
        }
        if let Some(x10) = report.strip_prefix('M') {
            let mut chars = x10.chars();
            return chars.next().is_some_and(|code| (' '..'@').contains(&code))
                && chars.next().is_some()
                && chars.next().is_some();
        }
        false
    })
}

/// Records accepted terminal input for usage-limit rechecks, labels, and pending work signals.
/// Call only once delivery is actually accepted — never for input dropped by
/// `PendingActionQueue`.
#[cfg(test)]
fn record_peon_input_side_effects(
    state: &Arc<AppState>,
    id: &str,
    data: &str,
    is_sensitive: bool,
    output_boundary: u64,
) {
    let _ = record_terminal_input_impl(
        state,
        id,
        data,
        Some(is_sensitive),
        Some(output_boundary),
        None,
        false,
        None,
    );
}

/// Submits a sidecar-owned, user-approved prompt through the same accepted-input
/// bookkeeping used by the terminal transport.
#[cfg(test)]
pub(crate) async fn submit_approved_input(
    state: &Arc<AppState>,
    id: &str,
    data: String,
) -> Result<(), ()> {
    let (identity, control_tx) = {
        let sessions = state.sessions.lock().unwrap();
        let handle = sessions.get(id).ok_or(())?;
        (handle.runtime.identity(), handle.runtime.control_tx.clone())
    };
    submit_approved_input_to_runtime(state, id, &identity, &control_tx, data).await
}

/// Uses the runtime selected at approval, never a sender resolved after resume.
#[cfg(test)]
pub(crate) async fn submit_approved_input_to_runtime(
    state: &Arc<AppState>,
    id: &str,
    identity: &crate::runtime::session_runtime::RuntimeIdentity,
    control_tx: &tokio::sync::mpsc::Sender<crate::runtime::session_runtime::RuntimeCommand>,
    data: String,
) -> Result<(), ()> {
    submit_approved_input_to_runtime_with_admission(state, id, identity, control_tx, data, |send| {
        send()
    })
    .await
}

/// Owns prepare/enqueue, delivery and bookkeeping independently of its caller.
/// The two runtime slots bound detached owners before spawning; the async gate
/// keeps shared input parsing and reset reservations in delivery order.
pub(crate) async fn submit_approved_input_to_runtime_with_admission(
    state: &Arc<AppState>,
    id: &str,
    identity: &crate::runtime::session_runtime::RuntimeIdentity,
    control_tx: &tokio::sync::mpsc::Sender<crate::runtime::session_runtime::RuntimeCommand>,
    data: String,
    admit: impl FnOnce(&mut dyn FnMut() -> Result<(), ()>) -> Result<(), ()> + Send + 'static,
) -> Result<(), ()> {
    submit_input_with_admission(state, id, identity, control_tx, data, admit)
        .await
        .map_err(|_| ())
}

async fn submit_input_with_admission(
    state: &Arc<AppState>,
    id: &str,
    identity: &crate::runtime::session_runtime::RuntimeIdentity,
    control_tx: &tokio::sync::mpsc::Sender<crate::runtime::session_runtime::RuntimeCommand>,
    data: String,
    admit: impl FnOnce(&mut dyn FnMut() -> Result<(), ()>) -> Result<(), ()> + Send + 'static,
) -> Result<(), TerminalCommandFailure> {
    #[cfg(test)]
    struct InputOwnerDiagGuard(Arc<crate::runtime::session_runtime::InputOwnerDiagnostics>);
    #[cfg(test)]
    impl Drop for InputOwnerDiagGuard {
        fn drop(&mut self) {
            self.0.release_owner();
        }
    }
    #[cfg(test)]
    struct StageExitGuard {
        diag: Arc<crate::runtime::session_runtime::InputOwnerDiagnostics>,
        is_bookkeeping: bool,
    }
    #[cfg(test)]
    impl StageExitGuard {
        fn enter_preparation(
            diag: &Arc<crate::runtime::session_runtime::InputOwnerDiagnostics>,
        ) -> Self {
            diag.set_stage(crate::runtime::session_runtime::InputOwnerStage::PreparationEntered);
            Self {
                diag: diag.clone(),
                is_bookkeeping: false,
            }
        }
        fn enter_bookkeeping(
            diag: &Arc<crate::runtime::session_runtime::InputOwnerDiagnostics>,
        ) -> Self {
            diag.mark_bookkeeping_entered();
            Self {
                diag: diag.clone(),
                is_bookkeeping: true,
            }
        }
    }
    #[cfg(test)]
    impl Drop for StageExitGuard {
        fn drop(&mut self) {
            if self.is_bookkeeping {
                self.diag.mark_bookkeeping_exited();
            } else {
                self.diag
                    .set_stage(crate::runtime::session_runtime::InputOwnerStage::PreparationExited);
            }
        }
    }

    #[cfg(test)]
    let input_diag;
    let (gate, slots) = {
        let sessions = state.sessions.lock().unwrap();
        let runtime = &sessions
            .get(id)
            .ok_or(TerminalCommandFailure::Rejected)?
            .runtime;
        if !runtime.matches_identity(identity) || !runtime.control_tx.same_channel(control_tx) {
            return Err(TerminalCommandFailure::Rejected);
        }
        #[cfg(test)]
        {
            input_diag = runtime.input_owner_diagnostics.clone();
        }
        (runtime.input_gate.clone(), runtime.input_slots.clone())
    };
    let slot = slots
        .try_acquire_owned()
        .map_err(|_| TerminalCommandFailure::Busy)?;
    let state = state.clone();
    let id = id.to_string();
    let identity = identity.clone();
    let control_tx = control_tx.clone();
    // Dropping this JoinHandle only detaches the waiter. Once admitted, the
    // owner must finish/reset cleanup even if HTTP or the renderer goes away.
    tokio::spawn(async move {
        let _slot = slot;
        let _input = gate.lock_owned().await;
        #[cfg(test)]
        let _diag_guard = {
            input_diag.begin_owner();
            InputOwnerDiagGuard(input_diag.clone())
        };
        // No reset is reserved while waiting for channel capacity. Preparation,
        // final authority validation and enqueue share one fenced blocking job.
        let permit = control_tx.reserve_owned().await.map_err(|_| ())?;
        let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel();
        let worker_state = state.clone();
        let worker_id = id.clone();
        let worker_identity = identity.clone();
        #[cfg(test)]
        let prep_diag = input_diag.clone();
        let preparation = tokio::task::spawn_blocking(move || {
            #[cfg(test)]
            let _prep_guard = StageExitGuard::enter_preparation(&prep_diag);
            let context = prepare_input_sensitivity(&worker_state, &worker_id);
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            let mut escape = None;
            let pending = with_current_runtime_input(&worker_state, &worker_id, &worker_identity, || {
                let pending = capture_pending_terminal_input(&worker_state, &worker_id, data.clone(), &context);
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                {
                    escape = ClaudeEscape::capture(&worker_state, &worker_id, &data, &context);
                }
                let mut effect = Some((permit, crate::runtime::session_runtime::RuntimeCommand::Input {
                    data, accepted: Some(accepted_tx),
                }));
                let admitted = admit(&mut || {
                    let (permit, command) = effect.take().ok_or(())?;
                    permit.send(command);
                    Ok(())
                });
                // Once sent, even an erroneous callback result cannot prove
                // rejection. The writer remains the delivery authority.
                if effect.is_some() {
                    let _ = record_input_after_delivery(&worker_state, &worker_id, Some(&pending), &Err(()), false, #[cfg(test)] None);
                    return Err(());
                }
                if admitted.is_err() {
                    tracing::warn!("input admission returned failure after enqueue");
                }
                Ok(pending)
            }).ok_or(())??;
            // After enqueue, outside both locks. Only the ticket crosses the writer await.
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            let pending = PendingTerminalInput { claude_escape: escape.and_then(ClaudeEscape::checked), ..pending };
            Ok::<_, ()>(pending)
        }).await;
        let pending = match preparation {
            Ok(pending) => pending?,
            Err(_) => {
                tracing::warn!("input preparation task failed");
                // A callback could have panicked after enqueue. Its unwind is
                // not delivery rejection; retain the writer's acknowledgement.
                let res = accepted_rx.await.unwrap_or(Err(()));
                #[cfg(test)]
                input_diag.mark_writer_ack();
                return res;
            }
        };
        let result = accepted_rx.await.unwrap_or(Err(()));
        #[cfg(test)]
        input_diag.mark_writer_ack();
        let worker_state = state.clone();
        let worker_id = id.clone();
        #[cfg(test)]
        let bookkeeping_diag = input_diag.clone();
        if tokio::task::spawn_blocking(move || {
            #[cfg(test)]
            let _bookkeeping_guard = StageExitGuard::enter_bookkeeping(&bookkeeping_diag);
            let deferred_sync = with_current_runtime_input_fenced(
                &worker_state,
                &worker_id,
                &identity,
                crate::input_fence_metrics::FenceHolder::TerminalInputBookkeeping,
                || {
                    #[cfg(test)]
                    bookkeeping_diag.set_stage(
                        crate::runtime::session_runtime::InputOwnerStage::BookkeepingValidatingRuntime,
                    );
                },
                || {
                    #[cfg(test)]
                    bookkeeping_diag.set_stage(
                        crate::runtime::session_runtime::InputOwnerStage::BookkeepingApplyingEffects,
                    );
                    record_input_after_delivery(&worker_state, &worker_id, Some(&pending), &result, true, #[cfg(test)] Some(&bookkeeping_diag))
                },
            ).flatten();
            // The exact directory receipt is consumed only after all shared
            // guards have been released, while the original async input owner
            // still holds its per-runtime gate and slot.
            if let Some(sync) = deferred_sync {
                if sync.finish().is_err() {
                    tracing::warn!("plain input was published; directory durability uncertain");
                }
            }
        }).await.is_err() {
            // A bookkeeping failure must not turn a confirmed delivery into a
            // rejected prompt that callers might submit a second time.
            tracing::warn!("input bookkeeping task failed");
        }
        result
    }).await.map_err(|_| {
        tracing::warn!("input owner task failed");
        TerminalCommandFailure::Rejected
    })?.map_err(|_| TerminalCommandFailure::Rejected)
}

pub(crate) fn with_current_runtime_input<T>(
    state: &Arc<AppState>,
    id: &str,
    identity: &crate::runtime::session_runtime::RuntimeIdentity,
    apply: impl FnOnce() -> T,
) -> Option<T> {
    with_current_runtime_input_as(
        state,
        id,
        identity,
        crate::input_fence_metrics::FenceHolder::TerminalInputPrepare,
        apply,
    )
}

pub(crate) fn with_current_runtime_input_as<T>(
    state: &Arc<AppState>,
    id: &str,
    identity: &crate::runtime::session_runtime::RuntimeIdentity,
    holder: crate::input_fence_metrics::FenceHolder,
    apply: impl FnOnce() -> T,
) -> Option<T> {
    with_current_runtime_input_fenced(state, id, identity, holder, || {}, apply)
}

fn with_current_runtime_input_fenced<T>(
    state: &Arc<AppState>,
    id: &str,
    identity: &crate::runtime::session_runtime::RuntimeIdentity,
    holder: crate::input_fence_metrics::FenceHolder,
    projection_acquired: impl FnOnce(),
    apply: impl FnOnce() -> T,
) -> Option<T> {
    // Resume admission and workspace replacement share this projection gate.
    // Keep it across validation and all synchronous effect sinks, never await.
    let _projection = state.lock_projection_fence(holder);
    projection_acquired();
    let owns_runtime = state
        .sessions
        .lock()
        .unwrap()
        .get(id)
        .is_some_and(|handle| handle.runtime.matches_identity(identity));
    owns_runtime.then(apply)
}

/// Test-only convenience wrapper that live-checks sensitivity against the
/// current output buffer, bypassing the snapshot-before-dispatch that
/// production callers must use (see `record_peon_input_side_effects`) since
/// the buffer can move on during the real async PTY round-trip.
#[cfg(test)]
pub(crate) fn record_terminal_input(state: &Arc<AppState>, id: &str, data: &str) -> Option<()> {
    record_terminal_input_impl(state, id, data, None, None, None, false, None).map(|_| ())
}

struct RecordedTerminalInput {
    deferred_sync: Option<metadata::session_transactions::PlainInputDirectorySync>,
}

fn record_terminal_input_impl(
    state: &Arc<AppState>,
    id: &str,
    data: &str,
    sensitivity_override: Option<bool>,
    output_boundary: Option<u64>,
    summary: Option<&metadata::SummaryWritePosition>,
    allow_deferred_sync: bool,
    #[cfg(test)] diag: Option<&crate::runtime::session_runtime::InputOwnerDiagnostics>,
) -> Option<RecordedTerminalInput> {
    #[cfg(test)]
    use crate::runtime::session_runtime::InputOwnerStage;
    #[cfg(test)]
    let stage = |step| {
        if let Some(diag) = diag {
            diag.set_stage(step);
        }
    };
    // xterm emits focus in/out through the same channel as keystrokes.
    // Forward them to the PTY without treating selection as a quota retry.
    let focus_report = matches!(data, "\x1b[I" | "\x1b[O");

    #[cfg(test)]
    stage(InputOwnerStage::BookkeepingCollectingInput);
    let (collected_line, line_completed, buf_grew) = {
        let mut bufs = state.peon.input_buf.write().unwrap();
        let buf = bufs.entry(id.to_string()).or_default();
        let len_before = buf.len();
        let (line, completed) = collect_input_line(buf, data);
        // `buf_grew` distinguishes a frame that actually pushed a new
        // printable char into the in-progress line (a real keystroke) from
        // one parsed as pure control sequences (ESC[A arrow, OSC color,
        // bracketed-paste markers) — those consume printable bytes from the
        // raw frame but never touch `buf`, so checking the raw frame's
        // printability would falsely qualify on every arrow key. Empty after
        // Enter (`collect_input_line` clears `buf` on a line terminator), so
        // a completed line is never also flagged as a fresh keystroke.
        let grew = buf.len() > len_before;
        (line, completed, grew)
    };
    let submitted_line = line_completed || matches!(data, "\r" | "\n" | "\r\n");

    #[cfg(test)]
    stage(InputOwnerStage::BookkeepingArmingUsageRecheck);
    // Every non-focus terminal frame invalidates any in-flight projection
    // scan so stale capacity results cannot commit across real input, while
    // only an actually submitted line (an outside-paste Enter/Return) arms a
    // usage-limit recheck so draft keystrokes, cursor keys, and pastes cannot
    // prematurely clear or consume Capped.
    if !data.is_empty() && !focus_report {
        crate::session_application::SessionApplication::new(state.clone())
            .record_terminal_input_capacity(id, submitted_line);
    }

    #[cfg(test)]
    stage(InputOwnerStage::BookkeepingMarkingWorking);
    let input_outcome = if !data.is_empty() {
        // `line_completed`: whether this frame contains a line terminator
        // outside any bracketed paste, not whether the accumulated line was
        // non-empty — collect_input_line reports no completed line for a bare
        // Enter with nothing typed yet (a very common case: accepting a
        // prompt's default answer), which must still count as a submitted
        // line here. `buf_grew`: see `mark_committed_input_working`'s doc
        // comment for the narrow single-key commit it gates.
        crate::runtime::observed_status::mark_committed_terminal_frame(
            state,
            id,
            crate::runtime::observed_status::CommittedInput {
                output_boundary,
                line_completed: submitted_line,
                printable_keystroke: buf_grew,
                mouse_button_event: contains_mouse_button_event(data),
            },
            focus_report,
        )
    } else {
        crate::runtime::observed_status::CommittedInputOutcome::default()
    };
    let allow_deferred_sync =
        allow_deferred_sync && input_outcome.plain_working && summary.is_none();
    let summary = summary.filter(|_| input_outcome.can_clear_summary);

    let line = collected_line?;
    // Labels are display-bounded; echo-gating below uses the full `line`.
    let label_line: String = line.chars().take(100).collect();
    let is_sensitive = sensitivity_override.unwrap_or_else(|| snapshot_input_context(state, id).0);
    // A harness-declared fresh-conversation command (ADR 0040) ends the
    // current topic instead of describing one, so it is never itself a label
    // and is never recorded as the last user input.
    #[cfg(test)]
    stage(InputOwnerStage::BookkeepingCheckingLabelReset);
    if !is_sensitive && reset_label_for_declared_command(state, id, &line, summary) {
        return Some(RecordedTerminalInput {
            deferred_sync: None,
        });
    }
    let label_worthy = !is_sensitive && peon::is_descriptive_input(&label_line);

    // The label is a stable topic (ADR 0029), not a running log of whatever
    // was last typed. A descriptive terminal line may replace only the
    // placeholder or the one-time bootstrap-prompt fallback; after that later
    // lines leave it alone. Keep the epoch read guard across the complete
    // bookkeeping transaction, including queueing the refinement, so a reset
    // cannot clear the queue and have this old input reinserted under the new
    // epoch.
    #[cfg(test)]
    stage(InputOwnerStage::BookkeepingWaitingForLabelEpoch);
    let deferred_sync = if !is_sensitive {
        with_label_epoch_read(state, id, |epoch| {
            #[cfg(test)]
            stage(InputOwnerStage::BookkeepingRecordingTopic);
            let application = crate::session_application::SessionApplication::new(state.clone());
            if let Some(writes) = application.sql_writes() {
                application.record_user_input_topic_sql(
                    writes,
                    id,
                    crate::session_application::InputTopic {
                        line,
                        label_line: label_line.clone(),
                        label_worthy,
                        summary: summary
                            .filter(|_| label_worthy)
                            .map(metadata::SummaryWritePosition::seen),
                        epoch,
                    },
                );
                return None;
            }
            let (queue_topic_inference, sync) = application.record_user_input_topic_with_sync(
                id,
                &label_line,
                label_worthy,
                summary.filter(|_| label_worthy),
                allow_deferred_sync,
            );

            // Reuses the same decision as the metadata write above (rather
            // than re-checking the in-memory label independently) so the two
            // copies of the label can never disagree about whether this line
            // seeded it.
            if queue_topic_inference {
                #[cfg(test)]
                stage(InputOwnerStage::BookkeepingQueueingLabel);
                queue_label_hint_at_epoch(state, id, line, epoch, false);
            }
            sync
        })
    } else {
        None
    };

    Some(RecordedTerminalInput { deferred_sync })
}

/// Applies a harness-declared conversation reset (ADR 0040): both copies of
/// the label return to the ADR 0029 placeholder and queued label work is
/// discarded, so the placeholder stays visible until the next descriptive
/// line seeds a new topic. Returns whether `line` was such a command.
///
/// Call only for input that was actually delivered and classified
/// non-sensitive.
fn reset_label_for_declared_command(
    state: &Arc<AppState>,
    id: &str,
    line: &str,
    summary: Option<&metadata::SummaryWritePosition>,
) -> bool {
    let application = crate::session_application::SessionApplication::new(state.clone());
    if !application.is_persisted_harness_label_reset(id, line) {
        return false;
    }
    application.reset_session_topic(id, summary)
}

/// Queues Peon's `InputLabel` refinement for `line`, tagged with the
/// session's current label epoch. The epoch read guard spans both the capture
/// and the insert so a reset cannot land in between and leave work from the
/// previous conversation queued under the new epoch.
fn with_label_epoch_read<T>(state: &Arc<AppState>, id: &str, f: impl FnOnce(u64) -> T) -> T {
    let epochs = state.peon.label_epochs.read().unwrap();
    let epoch = epochs.get(id).copied().unwrap_or(0);
    f(epoch)
}

fn queue_label_hint_at_epoch(
    state: &Arc<AppState>,
    id: &str,
    line: String,
    epoch: u64,
    from_initial_prompt: bool,
) {
    state.peon.label_hint.write().unwrap().insert(
        id.to_string(),
        crate::LabelHint {
            text: line,
            epoch,
            from_initial_prompt,
            context: Vec::new(),
        },
    );
    state
        .peon
        .label_pending
        .write()
        .unwrap()
        .insert(id.to_string());
}

/// Queues the hint only while `epoch` is still current. A reset in between has
/// already dropped this line's topic.
pub(crate) fn queue_input_label_hint(state: &Arc<AppState>, id: &str, line: String, epoch: u64) {
    with_label_epoch_read(state, id, |current| {
        if current == epoch {
            queue_label_hint_at_epoch(state, id, line, epoch, false);
        }
    });
}

pub(crate) fn queue_initial_prompt_label_hint(state: &Arc<AppState>, id: &str, line: String) {
    with_label_epoch_read(state, id, |epoch| {
        queue_label_hint_at_epoch(state, id, line, epoch, true)
    });
}

#[cfg(test)]
#[test]
fn metadata_protocol_marker_cannot_be_inherited_from_the_parent() {
    assert!(!should_forward_terminal_env(
        "orkworks_codex_diagnostic_protocol"
    ));
    assert!(!should_forward_terminal_env(
        "ORKWORKS_SESSION_METADATA_API_VERSION"
    ));
    assert!(!should_forward_terminal_env(
        "ORKWORKS_SESSION_STORAGE_PROTOCOL"
    ));
    assert!(!should_forward_terminal_env(
        "orkworks_session_storage_protocol"
    ));
    assert!(!should_forward_terminal_env(
        "orkworks_session_metadata_api_version"
    ));
}

pub(crate) fn should_forward_terminal_env(key: &str) -> bool {
    !key.eq_ignore_ascii_case("ORKWORKS_WORKTREE_INSTRUCTION_PROTOCOL")
        && !key.eq_ignore_ascii_case("ORKWORKS_WORKTREE_INSTRUCTION_ROOT_ID")
        && !key.eq_ignore_ascii_case("ORKWORKS_WORKTREE_INSTRUCTION_HELPER")
        && key != "NODE_OPTIONS"
        && key != "VSCODE_INSPECTOR_OPTIONS"
        && !key.starts_with("VSCODE_")
        && !key.starts_with("ELECTRON_")
        && key != "ORKWORKS_OPEN_PLAN_TOKEN"
        && key != crate::http::api_auth::RENDERER_TOKEN_ENV
        && key != "ORKWORKS_CODEX_SESSION_REPORT_DIR"
        && !key.eq_ignore_ascii_case("ORKWORKS_CODEX_DIAGNOSTIC_PROTOCOL")
        && !key.eq_ignore_ascii_case("ORKWORKS_CODEX_NATIVE_APPROVAL")
        && !key.eq_ignore_ascii_case("ORKWORKS_SESSION_METADATA_API_VERSION")
        && !key.eq_ignore_ascii_case("ORKWORKS_SESSION_STORAGE_PROTOCOL")
        && !key.eq_ignore_ascii_case("ORKWORKS_MANAGED_WORKTREE")
        && !key.eq_ignore_ascii_case("ORKWORKS_MANAGED_WORKTREE_ROOT")
        && key != "ORKWORKS_PROMPT_HOOK_GENERATION"
}

#[cfg(unix)]
pub(crate) fn make_pty_system() -> UnixPtySystem {
    UnixPtySystem {}
}
#[cfg(windows)]
pub(crate) fn make_pty_system() -> ConPtySystem {
    ConPtySystem {}
}

/// Resolves a bare launch command (e.g. `"codex"`) to an absolute path on
/// Windows before handing it to `portable_pty`. `portable_pty`'s own Windows
/// `CommandBuilder::search_path` checks each `PATH` dir for the *exact* bare
/// filename before ever trying a `PATHEXT` extension — so when an npm-style
/// global install drops both an extensionless POSIX shell shim (`codex`) and
/// a `codex.cmd` batch shim in the same directory (the normal `npm install
/// -g` layout), it resolves to the POSIX script. `CreateProcessW` cannot
/// execute that file (it's not a recognized Win32/batch image) and fails
/// with `ERROR_BAD_EXE_FORMAT` (193) — confirmed by direct `CreateProcessW`
/// experiment against a real npm-installed Codex CLI. Delegating to
/// `probe_installed_tool`'s `PATHEXT`-only candidate search (already used
/// for harness detection) skips the bare-name check entirely and finds
/// `codex.cmd`, which `CreateProcessW` launches directly without needing a
/// `cmd.exe` wrapper (also confirmed empirically).
#[cfg(windows)]
pub(crate) fn resolve_windows_program(program: &str) -> String {
    match crate::harness::detect::probe_installed_tool(program) {
        Some(tool) => tool.executable.to_string_lossy().into_owned(),
        None => program.to_string(),
    }
}

/// Applies a status transition to the in-memory handle and persisted metadata.
///
/// Terminal statuses ("killed"/"ended"/"error") transition the session into the
/// "ending" lifecycle phase. That transition is applied at most once: repeated
/// terminal calls for a session already in "ending" or "ended" are no-ops, so
/// racing exit paths (e.g. DELETE handler + kill-signal branch) cannot clobber
/// the captured ending snapshot or re-open a finalized session. Returns whether
/// the transition was applied — callers schedule finalization only on `true`.
#[cfg(test)]
pub(crate) async fn set_session_status(state: &Arc<AppState>, id: &str, status: &str) -> bool {
    set_session_status_inner(state, id, None, status).await
}

pub(crate) async fn set_session_status_for_generation(
    state: &Arc<AppState>,
    id: &str,
    generation: crate::runtime::session_runtime::RuntimeGeneration,
    status: &str,
) -> bool {
    set_session_status_inner(state, id, Some(generation), status).await
}

/// The entire body below — the in-memory `sessions`-lock decision, the
/// `state.peon.last_output` bookkeeping, and the `MetadataStore` read/write/append
/// tail — runs inside one `tokio::task::spawn_blocking` closure, matching the
/// pattern already used for multi-step `MetadataStore` sequences elsewhere in
/// this crate (see `select_terminal_plan`/`report_session_plan_path` in
/// `http/session_handlers.rs`). Keeping the whole thing in one closure (rather
/// than deciding synchronously and only deferring the write) matters for
/// correctness, not just style: the `sessions` lock is still released before
/// the `workspace` lock is acquired (same as before any of this file's
/// spawn_blocking work), so this does *not* give two concurrent calls for the
/// same session id an ordering guarantee that never existed — that race
/// predates this whole refactor and is unchanged by it. What bundling both
/// steps into one closure *does* restore is the original, OS-preemption-sized
/// window for that pre-existing race: a split closer to `update_runtime_size`'s
/// (decide synchronously, defer only the write to a separately spawned
/// `spawn_blocking`) would instead widen it to a Tokio-blocking-pool-queueing-
/// sized window, since the two steps would then run as two independently
/// scheduled tasks instead of back-to-back on one thread.
async fn set_session_status_inner(
    state: &Arc<AppState>,
    id: &str,
    expected_generation: Option<crate::runtime::session_runtime::RuntimeGeneration>,
    status: &str,
) -> bool {
    crate::session_application::SessionApplication::new(state.clone())
        .transition_session_status(id, expected_generation, status)
        .await
}

fn final_snapshot_from_inference(
    inference: Option<&peon::PeonInference>,
    observed_at: &str,
) -> Option<metadata::ObservedStatusSnapshotMetadata> {
    inference.and_then(|inf| {
        let value = inf.observed_status.clone()?;
        Some(metadata::ObservedStatusSnapshotMetadata {
            attention_origin: None,
            value: Some(value),
            source: "peon".into(),
            confidence: Some(inf.confidence),
            observed_at: Some(observed_at.to_string()),
        })
    })
}

pub(crate) fn fallback_final_snapshot(
    meta: &metadata::SessionMetadata,
    observed_at: &str,
) -> metadata::ObservedStatusSnapshotMetadata {
    meta.ending_observed_status_snapshot
        .clone()
        .or_else(|| {
            if meta.lifecycle_phase != "ended" {
                meta.observed_status
                    .clone()
                    .map(|value| metadata::ObservedStatusSnapshotMetadata {
                        attention_origin: Some(meta.attention_origin().to_string()),
                        value: Some(value),
                        source: meta.attention_source().to_string(),
                        confidence: Some(meta.attention_confidence()),
                        observed_at: Some(observed_at.to_string()),
                    })
            } else {
                None
            }
        })
        .or_else(|| meta.final_observed_status_snapshot.clone())
        .unwrap_or_else(|| {
            metadata::canonical_null_snapshot("recovery", Some(observed_at.to_string()))
        })
}

pub(crate) async fn finalize_session_ending(
    state: Arc<AppState>,
    id: String,
    generation: crate::runtime::session_runtime::RuntimeGeneration,
    fallback_terminal_status: String,
) {
    let lookup = crate::session_application::SessionApplication::new(state.clone());
    let writes = if crate::session_application::is_saved_in_sql(&state, &id) {
        let writes = tokio::task::spawn_blocking(move || lookup.sql_writes());
        writes.await.ok().flatten()
    } else {
        None
    };
    if let Some(writes) = writes {
        let application = crate::session_application::SessionApplication::new(state.clone());
        // Saves accepted before the end are done once the lane is free.
        let _ =
            tokio::time::timeout(crate::session_application::EXIT_GRACE, writes.turn(&id)).await;
        if final_scan_session_is_current(&state, &id, generation) {
            let status = fallback_terminal_status.clone();
            let (scan_writes, scan_id) = (writes.clone(), id.clone());
            let scanned =
                finalize_session_ending_sql(state, scan_writes, scan_id, generation, status).await;
            if scanned.is_err() {
                tracing::warn!("final scan did not start");
            }
        }
        application
            .settle_ending_sql(writes, &id, generation, &fallback_terminal_status)
            .await;
        return;
    }
    let provider_state = state.clone();
    let provider_id = id.clone();
    let completed = final_scan::FinalScanPersistence::json(state, id.clone(), generation)
        .run_guarded(fallback_terminal_status, move |output| {
            run_final_inference(provider_state, provider_id, generation, output)
        })
        .await;
    completed.log_failures();
}

/// The final scan of a session in an activated SQL workspace.
pub(crate) async fn finalize_session_ending_sql(
    state: Arc<AppState>,
    writes: Arc<crate::session_application::sql_writes::SessionWrites>,
    id: String,
    generation: u64,
    fallback_terminal_status: String,
) -> Result<final_scan::FinalScanCompletion, crate::session_store::StoreError> {
    let persistence =
        final_scan::FinalScanPersistence::sql(state.clone(), writes, id.clone(), generation)
            .await?;
    let provider_id = id.clone();
    let completed = persistence
        .run_guarded(fallback_terminal_status, move |output| {
            run_final_inference(state, provider_id, generation, output)
        })
        .await;
    completed.log_failures();
    Ok(completed)
}

fn final_scan_session_is_current(
    state: &AppState,
    id: &str,
    generation: crate::runtime::session_runtime::RuntimeGeneration,
) -> bool {
    state.sessions.lock().unwrap().get(id).is_some_and(|h| {
        h.runtime.run_generation() == generation && h.info.lifecycle_phase == "ending"
    })
}

struct FinalScanCancelOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for FinalScanCancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

async fn run_final_inference(
    state: Arc<AppState>,
    id: String,
    generation: crate::runtime::session_runtime::RuntimeGeneration,
    output: Vec<String>,
) -> Option<final_scan::FinalScanOutput> {
    let timeout_secs = state.peon.config.final_scan_timeout_secs;
    let task_id = id.clone();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _cancel_guard = FinalScanCancelOnDrop(cancel.clone());
    match tokio::task::spawn_blocking(move || {
        let applied = state.providers.get_applied();
        let control = crate::providers::InferenceControl::new(
            std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs.max(1)),
            cancel,
        );
        let caller_state = state.clone();
        let caller_id = task_id.clone();
        crate::privacy_authority::run_peon_output_for_caller(
            &state,
            &output,
            applied,
            Some(timeout_secs),
            Some(control),
            move || final_scan_session_is_current(&caller_state, &caller_id, generation),
        )
    })
    .await
    {
        Ok(outcome) => {
            if outcome.cancelled {
                return None;
            }
            if let Some(reason) = outcome.blocked {
                tracing::info!(
                    reason = reason.code(),
                    "final peon scan blocked by privacy authority"
                );
                return None;
            }
            Some(final_scan::FinalScanOutput {
                result: outcome.run_result,
                admission: outcome.admission,
            })
        }
        Err(_) => {
            tracing::warn!("final peon scan task failed");
            None
        }
    }
}

pub(crate) fn schedule_session_ending_finalization(
    state: Arc<AppState>,
    id: String,
    generation: crate::runtime::session_runtime::RuntimeGeneration,
    fallback_terminal_status: String,
) {
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(0)).await;
        finalize_session_ending(state, id, generation, fallback_terminal_status).await;
    });
}

const TERMINAL_WS_WRITE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SocketWriteOutcome {
    Sent,
    Failed,
    TimedOut,
}

trait TerminalSocket: Send {
    fn send_msg(&mut self, msg: Message) -> impl Future<Output = Result<(), ()>> + Send;
    fn recv_msg(&mut self) -> impl Future<Output = Option<Result<Message, ()>>> + Send;
    fn close_socket(self) -> impl Future<Output = Result<(), ()>> + Send;
}

impl TerminalSocket for WebSocket {
    async fn send_msg(&mut self, msg: Message) -> Result<(), ()> {
        self.send(msg).await.map_err(|_| ())
    }

    async fn recv_msg(&mut self) -> Option<Result<Message, ()>> {
        self.recv().await.map(|res| res.map_err(|_| ()))
    }

    async fn close_socket(self) -> Result<(), ()> {
        self.close().await.map_err(|_| ())
    }
}

/// Releases an attachment claim unconditionally on normal exit, write failure,
/// timeout, or future cancellation, without disturbing the running PTY.
struct AttachmentGuard {
    state: Arc<AppState>,
    id: String,
    runtime_identity: crate::runtime::session_runtime::RuntimeIdentity,
    generation: u64,
    released: bool,
}

impl AttachmentGuard {
    fn new(
        state: Arc<AppState>,
        id: String,
        runtime_identity: crate::runtime::session_runtime::RuntimeIdentity,
        generation: u64,
    ) -> Self {
        Self {
            state,
            id,
            runtime_identity,
            generation,
            released: false,
        }
    }

    fn release(&mut self) {
        if !self.released {
            self.released = true;
            crate::runtime::session_runtime::release_attachment(
                &self.state,
                &self.id,
                &self.runtime_identity,
                self.generation,
            );
        }
    }
}

impl Drop for AttachmentGuard {
    fn drop(&mut self) {
        self.release();
    }
}

async fn send_with_deadline<S: TerminalSocket>(
    ws: &mut S,
    msg: Message,
    deadline: tokio::time::Instant,
) -> SocketWriteOutcome {
    if tokio::time::Instant::now() >= deadline {
        return SocketWriteOutcome::TimedOut;
    }
    match tokio::time::timeout_at(deadline, ws.send_msg(msg)).await {
        Ok(Ok(())) => SocketWriteOutcome::Sent,
        Ok(Err(())) => SocketWriteOutcome::Failed,
        Err(_) => SocketWriteOutcome::TimedOut,
    }
}

async fn send_bounded<S: TerminalSocket>(
    ws: &mut S,
    msg: Message,
    timeout: Duration,
) -> SocketWriteOutcome {
    send_with_deadline(ws, msg, tokio::time::Instant::now() + timeout).await
}

async fn close_bounded<S: TerminalSocket>(ws: S, timeout: Duration) {
    let _ = tokio::time::timeout(timeout, ws.close_socket()).await;
}

async fn send_live_msg<S: TerminalSocket>(
    ws: &mut S,
    msg: Message,
    timeout: Duration,
    generation: u64,
    phase: &'static str,
) -> bool {
    let outcome = send_bounded(ws, msg, timeout).await;
    if outcome == SocketWriteOutcome::TimedOut {
        tracing::warn!(
            generation,
            phase,
            "terminal WebSocket write timed out; releasing stalled attachment"
        );
    }
    outcome == SocketWriteOutcome::Sent
}

async fn send_replay<S: TerminalSocket>(
    ws: &mut S,
    attachment: &crate::runtime::session_runtime::AttachmentClaim,
    deadline: tokio::time::Instant,
) -> SocketWriteOutcome {
    let mut start_frame = serde_json::json!({
        "type": "replay-start",
        "cursor": attachment.replay_from,
    });
    if let Some(color) = attachment.terminal_color {
        start_frame["terminalColorMode"] = serde_json::json!(color.mode);
        if let Some(palette) = color.reply_palette {
            start_frame["terminalColorReplyPalette"] = serde_json::json!(palette);
        }
    }
    let start_outcome =
        send_with_deadline(ws, Message::Text(start_frame.to_string()), deadline).await;
    if start_outcome != SocketWriteOutcome::Sent {
        return start_outcome;
    }
    for (_, chunk) in &attachment.replay_chunks {
        let chunk_outcome = send_with_deadline(ws, Message::Binary(chunk.clone()), deadline).await;
        if chunk_outcome != SocketWriteOutcome::Sent {
            return chunk_outcome;
        }
    }
    send_with_deadline(
        ws,
        Message::Text(
            serde_json::json!({
                "type": "replay-end",
                "cursor": attachment.replay_to,
            })
            .to_string(),
        ),
        deadline,
    )
    .await
}

async fn send_output_recovery<S: TerminalSocket>(
    ws: &mut S,
    expected: u64,
    recovery: crate::runtime::session_runtime::OutputRecovery,
    deadline: tokio::time::Instant,
) -> SocketWriteOutcome {
    if let Some(checkpoint) = recovery.checkpoint {
        let outcome = send_with_deadline(
            ws,
            Message::Text(
                serde_json::json!({
                    "type": "terminal-output-gap",
                    "fromCursor": expected,
                    "toCursor": recovery.retained_from,
                    "checkpoint": checkpoint,
                })
                .to_string(),
            ),
            deadline,
        )
        .await;
        if outcome != SocketWriteOutcome::Sent {
            return outcome;
        }
    }
    for chunk in recovery.chunks {
        let outcome = send_with_deadline(ws, Message::Binary(chunk), deadline).await;
        if outcome != SocketWriteOutcome::Sent {
            return outcome;
        }
    }
    SocketWriteOutcome::Sent
}

pub(crate) async fn handle_session_terminal(
    ws: WebSocket,
    id: String,
    state: Arc<AppState>,
    supports_managed_color_replies: bool,
) {
    handle_session_terminal_socket(
        ws,
        id,
        state,
        TERMINAL_WS_WRITE_TIMEOUT,
        supports_managed_color_replies,
    )
    .await;
}

#[cfg(test)]
async fn handle_session_terminal_with_timeout<S: TerminalSocket>(
    ws: S,
    id: String,
    state: Arc<AppState>,
    write_timeout: Duration,
) {
    handle_session_terminal_socket(ws, id, state, write_timeout, false).await;
}

async fn handle_session_terminal_socket<S: TerminalSocket>(
    mut ws: S,
    id: String,
    state: Arc<AppState>,
    write_timeout: Duration,
    supports_managed_color_replies: bool,
) {
    use super::session_runtime::{claim_renderer_attachment, AttachmentRefusal};
    let attachment = match claim_renderer_attachment(&state, &id, supports_managed_color_replies) {
        Ok(claim) => claim,
        Err(refusal) => {
            let reason = match refusal {
                AttachmentRefusal::Unavailable => "already-attached",
                AttachmentRefusal::IncompatibleColorReply => "terminal-color-reply-version",
            };
            tracing::warn!("rejected terminal WebSocket: session unavailable for attach");
            let outcome = send_bounded(
                &mut ws,
                Message::Text(
                    serde_json::json!({
                        "type": "terminal-unavailable",
                        "reason": reason,
                    })
                    .to_string(),
                ),
                write_timeout,
            )
            .await;
            if outcome == SocketWriteOutcome::Sent {
                close_bounded(ws, write_timeout).await;
            }
            return;
        }
    };

    let generation = attachment.generation;
    let mut attachment_guard = AttachmentGuard::new(
        state.clone(),
        id.clone(),
        attachment.runtime_identity.clone(),
        generation,
    );

    let replay_deadline = tokio::time::Instant::now() + write_timeout;
    let replay_outcome = send_replay(&mut ws, &attachment, replay_deadline).await;
    if replay_outcome != SocketWriteOutcome::Sent {
        if replay_outcome == SocketWriteOutcome::TimedOut {
            tracing::warn!(
                generation,
                "terminal WebSocket replay write timed out; releasing stalled attachment"
            );
        }
        attachment_guard.release();
        return;
    }

    let mut next_cursor = attachment.replay_to;
    let runtime_identity = attachment.runtime_identity;
    let mut events = attachment.events;
    let mut pending_command: Option<PendingCommandFuture> = None;
    let mut pending_is_input = false;
    let mut queue = PendingActionQueue::default();
    let mut draining = false;
    let mut close_cleanly = true;

    loop {
        tokio::select! {
            result = async {
                pending_command
                    .as_mut()
                    .expect("pending command branch requires a command")
                    .await
            }, if pending_command.is_some() => {
                // This future has already been polled to completion — clear it
                // before any await or break so detach cleanup never re-polls it.
                let was_input = pending_is_input;
                pending_command = None;
                pending_is_input = false;

                if result == Err(TerminalCommandFailure::Busy) {
                    // Admission overload rejects only this input. Keep the
                    // healthy attachment draining output and future commands.
                    if !send_live_msg(
                        &mut ws,
                        Message::Text(
                            serde_json::json!({ "type": "input-dropped" }).to_string(),
                        ),
                        write_timeout,
                        generation,
                        "input-dropped",
                    )
                    .await
                    {
                        close_cleanly = false;
                        break;
                    }
                }
                if result == Err(TerminalCommandFailure::Rejected) {
                    // Rejected commands can precede trailing output and the
                    // final runtime event. Discard queued actions and reject
                    // new ones without closing this attachment prematurely.
                    if was_input
                        && !send_live_msg(
                            &mut ws,
                            Message::Text(
                                serde_json::json!({ "type": "input-dropped" }).to_string(),
                            ),
                            write_timeout,
                            generation,
                            "input-dropped",
                        )
                        .await
                    {
                        close_cleanly = false;
                        break;
                    }
                    let runtime_exiting = state.sessions.lock().unwrap().get(&id).is_some_and(|handle| {
                        handle.runtime.commands_closed()
                            || matches!(handle.info.lifecycle_phase.as_str(), "ending" | "ended")
                    });
                    if !runtime_exiting {
                        break;
                    }
                    queue = PendingActionQueue::default();
                    draining = true;
                    continue;
                }
                let next_action = queue.take_next();
                if let Some(action) = next_action {
                    // The command owner captures sensitivity/output revision
                    // inside preflight immediately before the fenced enqueue.
                    pending_is_input = matches!(&action, TerminalAction::Input(_));
                    pending_command = spawn_command_future(state.clone(), id.clone(), action, &runtime_identity);
                }
            }
            event = events.recv() => {
                use crate::runtime::session_runtime::RuntimeEvent;
                use tokio::sync::broadcast::error::RecvError;

                let jumped_to = match event {
                    Ok(RuntimeEvent::Output { cursor, .. }) if cursor < next_cursor => continue,
                    Ok(RuntimeEvent::Output { cursor, chunk }) if cursor == next_cursor => {
                        if !send_live_msg(
                            &mut ws,
                            Message::Binary(chunk),
                            write_timeout,
                            generation,
                            "output",
                        )
                        .await
                        {
                            close_cleanly = false;
                            break;
                        }
                        next_cursor += 1;
                        continue;
                    }
                    Ok(RuntimeEvent::Output { cursor, .. }) => Some(cursor),
                    Ok(RuntimeEvent::Ended { status }) => {
                        if !send_live_msg(
                            &mut ws,
                            Message::Text(
                                serde_json::json!({
                                    "type": "ended",
                                    "status": status,
                                })
                                .to_string(),
                            ),
                            write_timeout,
                            generation,
                            "ended",
                        )
                        .await
                        {
                            close_cleanly = false;
                        }
                        break;
                    }
                    Ok(RuntimeEvent::Error { code, message }) => {
                        if !send_live_msg(
                            &mut ws,
                            Message::Text(
                                serde_json::json!({
                                    "type": "error",
                                    "code": code,
                                    "message": message,
                                })
                                .to_string(),
                            ),
                            write_timeout,
                            generation,
                            "error",
                        )
                        .await
                        {
                            close_cleanly = false;
                        }
                        break;
                    }
                    Err(RecvError::Lagged(_)) => None,
                    Err(RecvError::Closed) => break,
                };

                let Some(recovery) = crate::runtime::session_runtime::recover_attachment_output(
                    &state, &id, &runtime_identity, generation, next_cursor,
                ) else {
                    break;
                };
                let recovered_to = recovery.to;
                // The producer appends to replay before broadcast while holding
                // the same lock. A forward event must be in that snapshot's range.
                if jumped_to.is_some_and(|cursor| cursor >= recovered_to) {
                    break;
                }
                let outcome = send_output_recovery(
                    &mut ws, next_cursor, recovery, tokio::time::Instant::now() + write_timeout,
                )
                .await;
                if outcome != SocketWriteOutcome::Sent {
                    if outcome == SocketWriteOutcome::TimedOut {
                        tracing::warn!(
                            generation,
                            phase = "output-recovery",
                            "terminal WebSocket write timed out; releasing stalled attachment"
                        );
                    }
                    close_cleanly = false;
                    break;
                }
                // Keep the original receiver for Ended/Error and skip any output
                // it still holds from the recovered range.
                next_cursor = recovered_to;
            }
            msg = ws.recv_msg() => {
                match msg {
                    Some(Ok(Message::Text(text))) if !draining => {
                        let val: serde_json::Value = match serde_json::from_str(&text) {
                            Ok(v) => v,
                            Err(_) => continue,
                        };
                        let action = dispatch_terminal_message(&val);

                        if pending_command.is_some() {
                            // A command is already in flight (normally resolves in well under
                            // a millisecond); queue this one instead of dropping it so
                            // keystrokes typed during that window aren't silently lost. See
                            // #159 review finding on terminal_runtime.rs re: parking Close
                            // detection, which is why we don't just `.await` inline here. Peon
                            // side effects for queued input are recorded later, when the
                            // queued action is actually dispatched to the PTY (see the
                            // pending_command resolution branch above) — not here, so
                            // metadata doesn't claim input the PTY never received.
                            if queue.push(action) {
                                tracing::warn!("dropped terminal input: queue cap exceeded");
                                if !send_live_msg(
                                    &mut ws,
                                    Message::Text(
                                        serde_json::json!({ "type": "input-dropped" })
                                            .to_string(),
                                    ),
                                    write_timeout,
                                    generation,
                                    "input-dropped",
                                )
                                .await
                                {
                                    close_cleanly = false;
                                    break;
                                }
                            }
                        } else {
                            // The owner snapshots context before enqueue, not
                            // after the asynchronous delivery acknowledgement.
                            pending_is_input = matches!(&action, TerminalAction::Input(_));
                            pending_command = spawn_command_future(state.clone(), id.clone(), action, &runtime_identity);
                        }
                    }
                    Some(Ok(Message::Text(_))) => {}
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(())) => {
                        close_cleanly = false;
                        break;
                    }
                    _ => break,
                }
            }
        }
    }

    // A pending PTY write can block indefinitely if the child stops reading
    // stdin. Keep observing its accepted-input side effects detached, but do
    // not let it retain this renderer attachment after the socket is gone.
    if let Some(cmd) = pending_command.take() {
        tokio::spawn(async move {
            let _ = cmd.await;
        });
    }

    attachment_guard.release();
    if close_cleanly {
        close_bounded(ws, write_timeout).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use crate::{metadata, providers};
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::AtomicU16;
    use std::sync::{Arc, Mutex, RwLock};

    // Use a real blocked metadata read, rather than a sleep inside the input
    // implementation. The independent OS thread provides a bounded escape if
    // input bookkeeping parks the only async worker before it can release I/O.
    #[cfg(unix)]
    async fn assert_input_metadata_read_keeps_executor_responsive(data: &str) {
        use crate::runtime::session_runtime::{RuntimeCommand, SessionRuntime};
        use std::io::Write;
        use std::os::unix::ffi::OsStrExt;

        let id = "input-metadata-responsiveness";
        let (state, dir) = prompted_session_state(id);
        let (runtime, mut commands) = SessionRuntime::live(24, 80);
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let path = dir
            .path()
            .join(".orkworks/sessions")
            .join(format!("{id}.json"));
        let saved = path.with_extension("saved");
        let bytes = std::fs::read(&path).unwrap();
        std::fs::rename(&path, &saved).unwrap();
        let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: c_path is a live, NUL-terminated path inside the test tempdir.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let (reading_tx, reading_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || {
            let mut fifo = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            reading_tx.send(()).unwrap();
            let released_by_executor = release_rx.recv_timeout(Duration::from_secs(2)).is_ok();
            // Restore the ordinary file before unblocking its first reader so
            // later reads and transactional writes can proceed normally.
            std::fs::rename(saved, path).unwrap();
            fifo.write_all(&bytes).unwrap();
            released_by_executor
        });
        let started = std::time::Instant::now();
        let ((), (), delivery) = tokio::join!(
            async {
                reading_rx.await.unwrap();
                let _ = release_tx.send(());
            },
            async {
                match commands.recv().await.unwrap() {
                    RuntimeCommand::Input {
                        accepted: Some(accepted),
                        ..
                    } => {
                        accepted.send(Ok(())).unwrap();
                    }
                    other => panic!("unexpected command: {other:?}"),
                }
            },
            submit_approved_input(&state, id, data.to_string()),
        );
        assert_eq!(delivery, Ok(()));
        let released_by_executor = writer.join().unwrap();
        eprintln!("input metadata probe {data:?}: {:?}", started.elapsed());
        assert!(
            released_by_executor,
            "metadata I/O blocked the async executor until the OS watchdog released it"
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn input_metadata_preflight_keeps_executor_responsive() {
        assert_input_metadata_read_keeps_executor_responsive("a submitted request\r").await;
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn accepted_input_metadata_keeps_executor_responsive() {
        assert_input_metadata_read_keeps_executor_responsive("y").await;
    }

    #[tokio::test(flavor = "current_thread")]
    #[ignore = "manual scheduling-cost probe for issue #334"]
    async fn input_metadata_handoff_cost_probe() {
        for offloaded in [false, true] {
            let id = "input-handoff-cost";
            let (state, _dir) = prompted_session_state(id);
            let (runtime, mut commands) =
                crate::runtime::session_runtime::SessionRuntime::live(24, 80);
            state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
            let acknowledgements = tokio::spawn(async move {
                while let Some(crate::runtime::session_runtime::RuntimeCommand::Input {
                    accepted: Some(accepted),
                    ..
                }) = commands.recv().await
                {
                    let _ = accepted.send(Ok(()));
                }
            });
            record_peon_input_side_effects(&state, id, "y", false, 0);
            let started = std::time::Instant::now();
            for _ in 0..2000 {
                if offloaded {
                    submit_approved_input(&state, id, "a".into()).await.unwrap();
                } else {
                    capture_pending_terminal_input(
                        &state,
                        id,
                        "a".into(),
                        &prepare_input_sensitivity(&state, id),
                    );
                    record_peon_input_side_effects(&state, id, "a", false, 0);
                }
            }
            eprintln!(
                "2000 ordinary input frames, actual_owner={offloaded}: {:?}",
                started.elapsed()
            );
            acknowledgements.abort();
        }
    }

    #[cfg(unix)]
    fn leased_input_state(
        id: &str,
        adopted: bool,
        working: bool,
    ) -> (
        Arc<AppState>,
        tempfile::TempDir,
        tokio::sync::mpsc::Receiver<crate::runtime::session_runtime::RuntimeCommand>,
    ) {
        use crate::runtime::session_runtime::SessionRuntime;
        use crate::workspace_runtime::{WorkspaceIdentity, WorkspaceLease};
        let (state, dir) = prompted_session_state(id);
        {
            let mut ws = state.workspace.lock().unwrap();
            let ws = ws.as_mut().unwrap();
            ws.adopted_identity =
                adopted.then(|| Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap()));
            ws.lease = Some(Arc::new(
                WorkspaceLease::acquire(&dir.path().join(".orkworks")).unwrap(),
            ));
        }
        let (runtime, commands) = SessionRuntime::live(24, 80);
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        if working {
            record_peon_input_side_effects(&state, id, "\r", false, 0);
            assert_prompt_is_cleared_as_working(&state, id);
        }
        (state, dir, commands)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn plain_input_parent_sync_does_not_block_other_runtime() {
        use crate::runtime::session_runtime::{RuntimeCommand, SessionRuntime};
        let a = "plain-input-sync-a";
        let b = "plain-input-sync-b";
        let (state, dir, mut commands_a) = leased_input_state(a, true, true);
        let root = dir.path().join(".orkworks");
        let (runtime_b, mut commands_b) = SessionRuntime::live(24, 80);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let mut info = sessions[a].info.clone();
            info.id = b.to_owned();
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            sessions.insert(
                b.to_owned(),
                crate::SessionHandle {
                    info,
                    kill_tx,
                    runtime: runtime_b,
                    active_work_hook: false,
                    output_buffer: crate::peon::RingBuffer::new(200),
                    scan_buf: String::new(),
                    pending_work_signal: None,
                    terminal_attached: false,
                    resume_in_progress: false,
                    capacity: crate::capacity_state::CapacityState::default(),
                },
            );
        }
        let (before_revision, before_label) = {
            let ws = state.workspace.lock().unwrap();
            let store = &ws.as_ref().unwrap().metadata;
            let record = store.try_read_revisioned_session(a).unwrap().unwrap();
            let mut other = record.metadata.clone();
            other.id = b.to_owned();
            store.write_session(&other);
            (record.revision, record.metadata.label)
        };
        let path = root.join("sessions").join(format!("{a}.json"));
        let mut pause = metadata::atomic_write::testing::pause_next_parent_sync(path);
        let worker = state.clone();
        let first = tokio::spawn(async move {
            submit_approved_input(&worker, a, "follow up request\r".into()).await
        });
        let RuntimeCommand::Input {
            accepted: Some(accepted),
            ..
        } = tokio::time::timeout(Duration::from_secs(3), commands_a.recv())
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("expected first input");
        };
        accepted.send(Ok(())).unwrap();
        tokio::time::timeout(Duration::from_secs(3), pause.entered())
            .await
            .unwrap();
        assert!(!first.is_finished(), "original owner must still await sync");
        assert!(state.projection_lock.try_lock().is_ok());
        assert!(state.workspace.try_lock().is_ok());
        assert!(state.peon.label_epochs.try_write().is_ok());
        assert!(state.sessions.try_lock().unwrap()[a]
            .runtime
            .input_gate
            .try_lock()
            .is_err());
        let visible = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .try_read_revisioned_session(a)
            .unwrap()
            .unwrap();
        assert_eq!(visible.revision, before_revision.next().unwrap());
        assert_eq!(
            visible.metadata.last_user_input.as_deref(),
            Some("follow up request")
        );
        assert_eq!(visible.metadata.label, before_label);
        assert!(state.peon.label_hint.read().unwrap().get(a).is_none());
        let worker = state.clone();
        let mut second =
            tokio::spawn(async move { submit_approved_input(&worker, b, "x".into()).await });
        let ack_b = tokio::spawn(async move {
            let RuntimeCommand::Input {
                accepted: Some(accepted),
                ..
            } = commands_b.recv().await.unwrap()
            else {
                panic!("expected B input");
            };
            accepted.send(Ok(())).unwrap();
        });
        let b_before_release = tokio::time::timeout(Duration::from_secs(2), &mut second).await;
        let worker = state.clone();
        let next_a =
            tokio::spawn(async move { submit_approved_input(&worker, a, "z".into()).await });
        tokio::task::yield_now().await;
        assert!(
            commands_a.try_recv().is_err(),
            "same runtime may not overtake sync"
        );
        pause.release();
        assert_eq!(first.await.unwrap(), Ok(()));
        let RuntimeCommand::Input {
            accepted: Some(accepted),
            ..
        } = tokio::time::timeout(Duration::from_secs(3), commands_a.recv())
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("expected next A input");
        };
        accepted.send(Ok(())).unwrap();
        assert_eq!(next_a.await.unwrap(), Ok(()));
        ack_b.await.unwrap();
        assert_eq!(
            b_before_release
                .expect("unrelated input blocked by parent sync")
                .unwrap(),
            Ok(())
        );
        let ws = state.workspace.lock().unwrap();
        let record = ws
            .as_ref()
            .unwrap()
            .metadata
            .try_read_revisioned_session(a)
            .unwrap()
            .unwrap();
        assert_eq!(record.revision, before_revision.next().unwrap());
        assert_eq!(record.metadata.label, before_label);
        assert_eq!(
            record.metadata.last_user_input.as_deref(),
            Some("follow up request")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn plain_input_parent_sync_error_retains_ack_and_visible_record() {
        use crate::runtime::session_runtime::RuntimeCommand;
        let id = "plain-input-sync-error";
        let (state, dir, mut commands) = leased_input_state(id, true, true);
        let before = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .try_read_revisioned_session(id)
            .unwrap()
            .unwrap()
            .revision;
        let mut pause = metadata::atomic_write::testing::pause_next_parent_sync(
            dir.path()
                .join(".orkworks/sessions")
                .join(format!("{id}.json")),
        );
        let worker = state.clone();
        let delivery = tokio::spawn(async move {
            submit_approved_input(&worker, id, "follow up request\r".into()).await
        });
        let RuntimeCommand::Input {
            accepted: Some(accepted),
            ..
        } = tokio::time::timeout(Duration::from_secs(3), commands.recv())
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("expected input");
        };
        accepted.send(Ok(())).unwrap();
        tokio::time::timeout(Duration::from_secs(3), pause.entered())
            .await
            .unwrap();
        assert!(state.projection_lock.try_lock().is_ok());
        assert!(!delivery.is_finished());
        // A cooperating writer can now observe the already published revision
        // and finish without waiting on A's writer lane or epoch guard.
        let expected_workspace = dir
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        crate::session_application::SessionApplication::new(state.clone())
            .session_title(
                id,
                &expected_workspace,
                crate::session_application::TitleAction::Set,
                Some("Explicit title after publish".into()),
            )
            .unwrap();
        pause.fail();
        assert_eq!(delivery.await.unwrap(), Ok(()));
        assert!(
            commands.try_recv().is_err(),
            "never resend a confirmed frame"
        );
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .try_read_revisioned_session(id)
            .unwrap()
            .unwrap();
        assert_eq!(saved.revision, before.next().unwrap().next().unwrap());
        assert_eq!(saved.metadata.label, "Explicit title after publish");
        assert_eq!(
            saved.metadata.last_user_input.as_deref(),
            Some("follow up request")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn plain_input_sync_ineligible_cases_retain_shared_fence() {
        use crate::runtime::session_runtime::RuntimeCommand;
        for case in [
            "unadopted",
            "unleased",
            "waiting",
            "label",
            "summary",
            "reset",
            "persisted_waiting",
        ] {
            let id = "plain-input-sync-fallback";
            let (state, dir, mut commands) =
                leased_input_state(id, case != "unadopted", case != "waiting");
            if case == "unleased" {
                state.workspace.lock().unwrap().as_mut().unwrap().lease = None;
            }
            if case == "label" {
                set_label(&state, id, &crate::session_types::placeholder_label(id));
                let ws = state.workspace.lock().unwrap();
                let store = &ws.as_ref().unwrap().metadata;
                let mut meta = store.read_session(id).unwrap();
                meta.label_source = metadata::LabelSource::Placeholder;
                store.write_session(&meta);
            }
            if case == "persisted_waiting" {
                let ws = state.workspace.lock().unwrap();
                let store = &ws.as_ref().unwrap().metadata;
                let mut meta = store.read_session(id).unwrap();
                meta.attention = Some("needs_you".into());
                meta.observed_status = Some("waiting_for_input".into());
                store.write_session(&meta);
            }
            if case == "summary" {
                let ws = state.workspace.lock().unwrap();
                let store = &ws.as_ref().unwrap().metadata;
                let mut meta = store.read_session(id).unwrap();
                meta.summary = Some("earlier synthetic summary".into());
                store.write_session(&meta);
            }
            if case == "reset" {
                set_harness(&state, id, "claude-code");
            }
            let mut pause = metadata::atomic_write::testing::pause_next_parent_sync(
                dir.path()
                    .join(".orkworks/sessions")
                    .join(format!("{id}.json")),
            );
            let worker = state.clone();
            let input = if case == "reset" {
                "/new\r"
            } else {
                "follow up request\r"
            };
            let delivery =
                tokio::spawn(async move { submit_approved_input(&worker, id, input.into()).await });
            let RuntimeCommand::Input {
                accepted: Some(accepted),
                ..
            } = tokio::time::timeout(Duration::from_secs(3), commands.recv())
                .await
                .unwrap()
                .unwrap()
            else {
                panic!("expected input");
            };
            accepted.send(Ok(())).unwrap();
            tokio::time::timeout(Duration::from_secs(3), pause.entered())
                .await
                .unwrap_or_else(|_| panic!("no sync for {case}"));
            assert!(
                state.projection_lock.try_lock().is_err(),
                "{case}: must retain original fence"
            );
            pause.release();
            assert_eq!(delivery.await.unwrap(), Ok(()), "{case}");
            let saved = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            if case == "label" {
                assert_eq!(saved.label, "follow up request");
            }
            if case == "summary" {
                assert!(saved.summary.is_none());
            }
            if case == "reset" {
                assert!(saved.last_user_input.is_none());
            } else {
                assert_eq!(saved.last_user_input.as_deref(), Some("follow up request"));
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn plain_input_sync_ineligible_or_failed_input_never_publishes() {
        use crate::runtime::session_runtime::{RuntimeCommand, SessionRuntime};
        for case in ["rejected", "sensitive", "retired", "write_blocked"] {
            let id = "plain-input-no-publication";
            let (state, dir, mut commands) = leased_input_state(id, true, true);
            if case == "write_blocked" {
                std::fs::create_dir(
                    dir.path()
                        .join(".orkworks/sessions")
                        .join(format!("{id}.json.write-blocked")),
                )
                .unwrap();
            }
            if case == "sensitive" {
                state
                    .sessions
                    .lock()
                    .unwrap()
                    .get_mut(id)
                    .unwrap()
                    .output_buffer
                    .push("Password:".into());
            }
            let before = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .try_read_revisioned_session(id)
                .unwrap()
                .unwrap()
                .revision;
            let worker = state.clone();
            let delivery = tokio::spawn(async move {
                submit_approved_input(&worker, id, "synthetic private response\r".into()).await
            });
            let RuntimeCommand::Input {
                accepted: Some(accepted),
                ..
            } = tokio::time::timeout(Duration::from_secs(3), commands.recv())
                .await
                .unwrap()
                .unwrap()
            else {
                panic!("expected input");
            };
            if case == "retired" {
                let _projection = state.projection_lock.lock().unwrap();
                let (runtime, _replacement_commands) = SessionRuntime::live(24, 80);
                state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
            }
            let result = if case == "rejected" { Err(()) } else { Ok(()) };
            accepted.send(result).unwrap();
            assert_eq!(delivery.await.unwrap(), result);
            let saved = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .try_read_revisioned_session(id)
                .unwrap()
                .unwrap();
            assert_eq!(saved.revision, before);
            assert!(saved.metadata.last_user_input.is_none());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn plain_input_deferred_completion_cannot_modify_a_reopened_or_replaced_store() {
        use crate::runtime::session_runtime::{RuntimeCommand, SessionRuntime};
        for replace_workspace in [false, true] {
            let id = "plain-input-sync-reopen";
            let (state, dir, mut commands) = leased_input_state(id, true, true);
            let mut pause = metadata::atomic_write::testing::pause_next_parent_sync(
                dir.path()
                    .join(".orkworks/sessions")
                    .join(format!("{id}.json")),
            );
            let worker = state.clone();
            let delivery = tokio::spawn(async move {
                submit_approved_input(&worker, id, "follow up request\r".into()).await
            });
            let RuntimeCommand::Input {
                accepted: Some(accepted),
                ..
            } = tokio::time::timeout(Duration::from_secs(3), commands.recv())
                .await
                .unwrap()
                .unwrap()
            else {
                panic!("expected input");
            };
            accepted.send(Ok(())).unwrap();
            tokio::time::timeout(Duration::from_secs(3), pause.entered())
                .await
                .unwrap();
            let (replacement_state, _replacement_dir, _replacement_commands) =
                leased_input_state(id, true, true);
            let (path, bytes) = {
                let _projection = state
                    .projection_lock
                    .try_lock()
                    .expect("deferred sync holds no projection lock");
                let mut ws = state.workspace.lock().unwrap();
                if replace_workspace {
                    *ws = replacement_state.workspace.lock().unwrap().take();
                    let (runtime, _) = SessionRuntime::live(24, 80);
                    state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
                } else {
                    let ws = ws.as_mut().unwrap();
                    ws.metadata = ws.metadata.reopen_with_shared_workspace_memory();
                }
                let store = &ws.as_ref().unwrap().metadata;
                let mut meta = store.read_session(id).unwrap();
                meta.last_user_input = Some("new owner input".into());
                store.write_session(&meta);
                let path = store.sessions_dir().join(format!("{id}.json"));
                let bytes = std::fs::read(&path).unwrap();
                (path, bytes)
            };
            pause.release();
            assert_eq!(delivery.await.unwrap(), Ok(()));
            assert_eq!(
                std::fs::read(path).unwrap(),
                bytes,
                "old receipt cannot mutate current store"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "manual paired synthetic fence/settlement timing for #1222"]
    async fn plain_input_sync_timing_probe() {
        use crate::runtime::session_runtime::RuntimeCommand;
        const CASES: [(&str, bool, bool); 4] = [
            ("working_printable", false, false),
            ("working_line", false, true),
            ("waiting_printable", true, false),
            ("waiting_line", true, true),
        ];
        let mut holds = [const { Vec::<u64>::new() }; 8];
        let mut elapsed = [const { Vec::<u64>::new() }; 8];
        let mut deferred = [0_usize; 8];
        for round in 0..20 {
            for offset in 0..8 {
                let arm = (offset + round) % 8;
                let adopted = arm % 2 == 1;
                let (_, waiting, line) = CASES[arm / 2];
                let id = "plain-input-timing";
                let (state, dir, mut commands) = leased_input_state(id, adopted, !waiting);
                let before = state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .try_read_revisioned_session(id)
                    .unwrap()
                    .unwrap()
                    .revision;
                let probe = metadata::session_transactions::observe_deferred_sync(
                    dir.path()
                        .join(".orkworks/sessions")
                        .join(format!("{id}.json")),
                );
                let data = if line { "follow up request\r" } else { "y" };
                let start = std::time::Instant::now();
                let ((), result) = tokio::time::timeout(Duration::from_secs(10), async {
                    tokio::join!(
                        async {
                            let RuntimeCommand::Input {
                                data: actual,
                                accepted: Some(accepted),
                            } = commands.recv().await.unwrap()
                            else {
                                panic!("expected input");
                            };
                            assert_eq!(actual, data);
                            accepted.send(Ok(())).unwrap();
                        },
                        submit_approved_input(&state, id, data.to_owned())
                    )
                })
                .await
                .unwrap();
                elapsed[arm].push(u64::try_from(start.elapsed().as_micros()).unwrap());
                assert_eq!(result, Ok(()));
                let revision = state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .try_read_revisioned_session(id)
                    .unwrap()
                    .unwrap()
                    .revision;
                assert_eq!(
                    revision,
                    (0..usize::from(waiting) + usize::from(line))
                        .fold(before, |r, _| r.next().unwrap())
                );
                assert_prompt_is_cleared_as_working(&state, id);
                let metrics = state.input_fence_metrics.snapshot();
                let summary = &metrics
                    .holders
                    .iter()
                    .find(|item| item.holder == "terminal_input_bookkeeping")
                    .unwrap()
                    .summary;
                assert_eq!(summary.acquisitions, 1);
                holds[arm].push(summary.total_hold_us);
                let count = probe.count();
                assert_eq!(count, usize::from(adopted && !waiting && line));
                deferred[arm] += count;
            }
        }
        for arm in 0..8 {
            holds[arm].sort_unstable();
            elapsed[arm].sort_unstable();
            assert_eq!(holds[arm].len(), 20);
            eprintln!("{} adopted={} n=20 receipts={} hold-p50={} hold-p95={} settlement-p50={} settlement-p95={} us", CASES[arm/2].0, arm%2==1, deferred[arm], holds[arm][9], holds[arm][18], elapsed[arm][9], elapsed[arm][18]);
        }
    }

    #[tokio::test]
    async fn summary_clear_after_delivered_input_respects_summary_writes_and_keeps_activity() {
        use crate::runtime::session_runtime::{RuntimeCommand, SessionRuntime};

        #[derive(Debug)]
        enum DuringDelivery {
            NoWrite,
            WorkOnly,
            IdenticalSummary,
            Ending,
            Replacement,
            Sensitive,
            PermissionWithBufferedText,
        }

        for (line, acknowledged, during_delivery, cleared) in [
            (
                "implement the retry logic\r",
                true,
                DuringDelivery::NoWrite,
                true,
            ),
            (
                "implement the retry logic\r",
                true,
                DuringDelivery::WorkOnly,
                true,
            ),
            (
                "implement the retry logic\r",
                true,
                DuringDelivery::IdenticalSummary,
                false,
            ),
            (
                "implement the retry logic\r",
                false,
                DuringDelivery::NoWrite,
                false,
            ),
            ("/clear\r", true, DuringDelivery::NoWrite, true),
            ("y\r", true, DuringDelivery::NoWrite, false),
            (
                "implement the retry logic\r",
                true,
                DuringDelivery::Replacement,
                false,
            ),
            (
                "implement the retry logic\r",
                true,
                DuringDelivery::Sensitive,
                false,
            ),
            (
                "implement the retry logic\r",
                true,
                DuringDelivery::Ending,
                false,
            ),
            (
                "\r",
                true,
                DuringDelivery::PermissionWithBufferedText,
                false,
            ),
        ] {
            let id = "input-summary";
            let (state, _root) = prompted_session_state(id);
            set_harness(&state, id, "codex");
            let (runtime, mut commands) = SessionRuntime::live(24, 80);
            state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;

            let write_summary = |store: &metadata::MetadataStore| {
                assert_eq!(
                    store.merge_agent_attention_signal_with_plan(
                        id,
                        "working",
                        Some("Earlier summary"),
                        &metadata::PlanPathUpdate::Unchanged,
                        "2026-11-30T00:00:00Z",
                        "agent",
                        1.0,
                        false,
                    ),
                    metadata::AttentionMergeResult::Accepted
                );
            };
            let events_path = {
                let workspace = state.workspace.lock().unwrap();
                let store = &workspace.as_ref().unwrap().metadata;
                store
                    .mutate_session(
                        id,
                        metadata::session_transactions::WriteScope::NONE,
                        |meta| {
                            meta.label = "My title".into();
                            meta.label_source = metadata::LabelSource::User;
                            Ok(())
                        },
                    )
                    .unwrap();
                write_summary(store);
                let saved = store.read_session(id).unwrap();
                let mut sessions = state.sessions.lock().unwrap();
                let info = &mut sessions.get_mut(id).unwrap().info;
                info.label = saved.label;
                info.summary = saved.summary;
                info.provenance = saved.provenance;
                store.events_dir().join(format!("{id}.ndjson"))
            };
            if matches!(during_delivery, DuringDelivery::PermissionWithBufferedText) {
                state
                    .peon
                    .input_buf
                    .write()
                    .unwrap()
                    .insert(id.into(), "implement the retry logic".into());
                bind_validated_codex_permission(&state, id);
                let workspace = state.workspace.lock().unwrap();
                workspace
                    .as_ref()
                    .unwrap()
                    .metadata
                    .mutate_session(
                        id,
                        metadata::session_transactions::WriteScope::ATTENTION,
                        |meta| {
                            meta.observed_status = Some("waiting_for_input".into());
                            meta.attention = Some("needs_you".into());
                            Ok(())
                        },
                    )
                    .unwrap();
            }
            if matches!(during_delivery, DuringDelivery::Sensitive) {
                state
                    .sessions
                    .lock()
                    .unwrap()
                    .get_mut(id)
                    .unwrap()
                    .output_buffer
                    .push("Password:".into());
            }
            let history_before = std::fs::read(&events_path).unwrap();

            let worker = state.clone();
            let pending =
                tokio::spawn(async move { submit_approved_input(&worker, id, line.into()).await });
            let RuntimeCommand::Input {
                accepted: Some(acknowledge),
                ..
            } = tokio::time::timeout(Duration::from_secs(2), commands.recv())
                .await
                .unwrap()
                .unwrap()
            else {
                panic!("expected an owned input command");
            };

            {
                let workspace = state.workspace.lock().unwrap();
                let store = &workspace.as_ref().unwrap().metadata;
                match during_delivery {
                    DuringDelivery::NoWrite
                    | DuringDelivery::PermissionWithBufferedText
                    | DuringDelivery::Sensitive => {}
                    DuringDelivery::Replacement => {
                        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime =
                            SessionRuntime::detached(24, 80);
                    }
                    DuringDelivery::Ending => {
                        let mut sessions = state.sessions.lock().unwrap();
                        crate::runtime::observed_status::mark_handle_ending(
                            sessions.get_mut(id).unwrap(),
                            crate::workspace_runtime::iso_now(),
                        );
                    }
                    DuringDelivery::WorkOnly => {
                        store
                            .mutate_session(
                                id,
                                metadata::session_transactions::WriteScope::NONE,
                                |meta| {
                                    meta.next_action = Some("Unrelated update".into());
                                    Ok(())
                                },
                            )
                            .unwrap();
                    }
                    DuringDelivery::IdenticalSummary => write_summary(store),
                }
            }
            acknowledge
                .send(if acknowledged { Ok(()) } else { Err(()) })
                .unwrap();
            assert_eq!(pending.await.unwrap().is_ok(), acknowledged);

            let workspace = state.workspace.lock().unwrap();
            let saved = workspace
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            let sessions = state.sessions.lock().unwrap();
            let info = &sessions[id].info;
            let expected = (!cleared).then_some("Earlier summary");
            assert_eq!(
                saved.summary.as_deref(),
                expected,
                "{line:?} during {during_delivery:?}"
            );
            assert_eq!(
                info.summary.as_deref(),
                expected,
                "{line:?} during {during_delivery:?}"
            );
            for provenance in [&saved.provenance, &info.provenance] {
                assert_eq!(
                    provenance.summary_source.as_deref(),
                    (!cleared).then_some("agent")
                );
                assert_eq!(provenance.summary_confidence, (!cleared).then_some(1.0));
                assert_eq!(
                    provenance.summary_observed_at.as_deref(),
                    (!cleared).then_some("2026-11-30T00:00:00Z")
                );
            }
            if matches!(during_delivery, DuringDelivery::WorkOnly) {
                assert_eq!(saved.next_action.as_deref(), Some("Unrelated update"));
            }
            assert_eq!(saved.label, "My title");
            assert_eq!(info.label, "My title");
            assert!(std::fs::read(&events_path)
                .unwrap()
                .starts_with(&history_before));
        }
    }

    #[tokio::test]
    async fn accepted_input_finishes_after_caller_cancellation() {
        use crate::runtime::session_runtime::{RuntimeCommand, SessionRuntime};
        let id = "canceled-input-owner";
        let (state, _dir) = prompted_session_state(id);
        let (runtime, mut commands) = SessionRuntime::live(24, 80);
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let worker = state.clone();
        let caller = tokio::spawn(async move {
            submit_approved_input(&worker, id, "finish this request\r".into()).await
        });
        let RuntimeCommand::Input {
            accepted: Some(accepted),
            ..
        } = commands.recv().await.unwrap()
        else {
            panic!("expected input");
        };
        caller.abort();
        let _ = caller.await;
        accepted.send(Ok(())).unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_session(id)
                    .unwrap()
                    .last_user_input
                    .as_deref()
                    == Some("finish this request")
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("accepted input must finish after caller cancellation");
    }

    #[tokio::test]
    async fn input_owners_are_bounded_and_serialize_bookkeeping() {
        use crate::runtime::session_runtime::{RuntimeCommand, SessionRuntime};
        let id = "bounded-input-owner";
        let (state, _dir) = prompted_session_state(id);
        let (runtime, mut commands) = SessionRuntime::live(24, 80);
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let worker = state.clone();
        let first =
            tokio::spawn(async move { submit_approved_input(&worker, id, "first\r".into()).await });
        let RuntimeCommand::Input {
            accepted: Some(accepted),
            ..
        } = commands.recv().await.unwrap()
        else {
            panic!("expected first input");
        };
        let second = submit_approved_input(&state, id, "second\r".into());
        tokio::pin!(second);
        assert!(
            std::future::poll_fn(|cx| std::task::Poll::Ready(second.as_mut().poll(cx)))
                .await
                .is_pending()
        );
        let excess = submit_approved_input(&state, id, "excess\r".into());
        tokio::pin!(excess);
        assert_eq!(
            std::future::poll_fn(|cx| std::task::Poll::Ready(excess.as_mut().poll(cx))).await,
            std::task::Poll::Ready(Err(()))
        );
        assert!(
            commands.try_recv().is_err(),
            "second input cannot overtake first bookkeeping"
        );
        accepted.send(Ok(())).unwrap();
        assert_eq!(first.await.unwrap(), Ok(()));
        let RuntimeCommand::Input {
            data,
            accepted: Some(accepted),
        } = commands.recv().await.unwrap()
        else {
            panic!("expected second input");
        };
        assert_eq!(data, "second\r");
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .last_user_input
                .as_deref(),
            Some("first")
        );
        accepted.send(Ok(())).unwrap();
        assert_eq!(second.await, Ok(()));
    }

    #[test]
    fn input_queued_on_blocking_pool_rechecks_runtime() {
        use crate::runtime::session_runtime::SessionRuntime;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            let id = "queued-input-stale-runtime";
            let (state, _dir) = prompted_session_state(id);
            let (session_runtime, mut commands) = SessionRuntime::live(24, 80);
            let sender = session_runtime.control_tx.clone();
            let capacity = sender.capacity();
            state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = session_runtime;
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let blocker = tokio::task::spawn_blocking(move || {
                let _ = started_tx.send(());
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            });
            started_rx.await.unwrap();
            let worker = state.clone();
            let input = tokio::spawn(async move {
                submit_approved_input(&worker, id, "stale request\r".into()).await
            });
            tokio::time::timeout(Duration::from_secs(2), async {
                while sender.capacity() == capacity {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            {
                let _projection = state.projection_lock.lock().unwrap();
                state.sessions.lock().unwrap().get_mut(id).unwrap().runtime =
                    SessionRuntime::detached_test();
            }
            release_tx.send(()).unwrap();
            blocker.await.unwrap();
            assert_eq!(input.await.unwrap(), Err(()));
            assert!(commands.try_recv().is_err());
            assert!(state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap()
                .last_user_input
                .is_none());
        });
    }

    #[tokio::test]
    async fn old_attachment_input_never_targets_a_replacement_runtime() {
        use crate::runtime::session_runtime::SessionRuntime;
        let id = "stale-attachment-input";
        let (state, _dir) = prompted_session_state(id);
        let identity = state.sessions.lock().unwrap()[id].runtime.identity();
        let (replacement, mut commands) = SessionRuntime::live(24, 80);
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = replacement;
        let command = spawn_command_future(
            state,
            id.into(),
            TerminalAction::Input("old input".into()),
            &identity,
        )
        .unwrap();
        assert_eq!(command.await, Err(TerminalCommandFailure::Rejected));
        assert!(commands.try_recv().is_err());
    }

    #[tokio::test]
    async fn saturated_input_owners_do_not_close_the_terminal_attachment() {
        use crate::runtime::session_runtime::{RuntimeCommand, RuntimeEvent, SessionRuntime};
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message as ClientMessage;
        let id = "saturated-input-attachment";
        let (state, _dir) = prompted_session_state(id);
        let (runtime, mut commands) = SessionRuntime::live(24, 80);
        let output = runtime.output_tx.clone();
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let worker = state.clone();
        let first =
            tokio::spawn(async move { submit_approved_input(&worker, id, "first\r".into()).await });
        let RuntimeCommand::Input {
            accepted: Some(first_ack),
            ..
        } = commands.recv().await.unwrap()
        else {
            panic!("expected first input");
        };
        let second = submit_approved_input(&state, id, "second\r".into());
        tokio::pin!(second);
        assert!(
            std::future::poll_fn(|cx| std::task::Poll::Ready(second.as_mut().poll(cx)))
                .await
                .is_pending()
        );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let router = crate::build_router(state.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("ws://{address}/sessions/{id}/terminal"))
                .await
                .unwrap();
        for _ in 0..2 {
            socket.next().await.unwrap().unwrap();
        }
        socket
            .send(ClientMessage::Text(
                serde_json::json!({"type":"input", "data":"third"}).to_string(),
            ))
            .await
            .unwrap();
        let notice = socket.next().await.unwrap().unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(notice.to_text().unwrap()).unwrap()["type"],
            "input-dropped"
        );
        output
            .send(RuntimeEvent::Output {
                cursor: 0,
                chunk: b"still attached".to_vec(),
            })
            .unwrap();
        let message = tokio::time::timeout(Duration::from_secs(2), socket.next())
            .await
            .unwrap();
        assert_eq!(message.unwrap().unwrap().into_data(), b"still attached");
        first_ack.send(Ok(())).unwrap();
        assert_eq!(first.await.unwrap(), Ok(()));
        let RuntimeCommand::Input {
            accepted: Some(second_ack),
            ..
        } = commands.recv().await.unwrap()
        else {
            panic!("expected second input");
        };
        second_ack.send(Ok(())).unwrap();
        assert_eq!(second.await, Ok(()));
        socket.close(None).await.unwrap();
        server.abort();
    }

    #[test]
    fn mouse_button_scan_preserves_sgr_and_x10_classification() {
        for (input, expected) in [
            ("", false),
            ("普通の入力", false),
            ("\x1b[<0;12;34M", true),
            ("\x1b[<3;12;34m", true),
            ("text\x1b[<31;1;1Mtail", true),
            ("\x1b[<32;12;34M", false),
            ("\x1b[<64;12;34M", false),
            ("\x1b[<;1;1M", false),
            ("\x1b[<+0;1;1M", false),
            ("\x1b[<65536;1;1M", false),
            ("\x1b[<0;1;1", false),
            ("\x1b[<0", false),
            ("\x1b[M !!", true),
            ("\x1b[M?界🙂", true),
            ("\x1b[M@!!", false),
            ("\x1b[M`!!", false),
            ("\x1b[M 界", false),
            ("\x1b[M界!!", false),
            ("\x1b[<64;1;1M\x1b[<0;1;1m", true),
            ("\x1b[<broken\x1b[M !!", true),
        ] {
            assert_eq!(contains_mouse_button_event(input), expected, "{input:?}");
        }
    }

    #[test]
    fn reset_preflight_waits_for_submission_of_buffered_command() {
        let id = "buffered-reset-preflight";
        let (state, _dir) = prompted_session_state(id);
        set_harness(&state, id, "codex");
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            let mut meta = store.read_session(id).unwrap();
            meta.resume = Some(crate::harness::ResumeMemory {
                state: crate::harness::ResumeState::Available,
                preferred_strategy: crate::harness::ResumeStrategy::Exact,
                harness_session_id: Some("buffered-native-id".into()),
                latest_fallback: false,
                last_seen_at: Some("before".into()),
            });
            store.write_session(&meta);
        }
        state
            .peon
            .input_buf
            .write()
            .unwrap()
            .insert(id.into(), "/clea".into());

        let typing = capture_pending_terminal_input(
            &state,
            id,
            "r".into(),
            &prepare_input_sensitivity(&state, id),
        );
        assert!(!typing.identity_reset_prepared);
        assert_eq!(state.peon.input_buf.read().unwrap()[id], "/clea");

        // Preflight parses a copy; only accepted delivery changes the real buffer.
        let submitted = capture_pending_terminal_input(
            &state,
            id,
            "r\r".into(),
            &prepare_input_sensitivity(&state, id),
        );
        assert!(submitted.identity_reset_prepared);
        assert_eq!(state.peon.input_buf.read().unwrap()[id], "/clea");
        let _ = record_input_after_delivery(&state, id, Some(&submitted), &Err(()), false, None);
    }

    #[tokio::test]
    async fn rejected_resize_preserves_trailing_output_and_terminal_event() {
        use crate::runtime::session_runtime::{RuntimeCommand, RuntimeEvent, SessionRuntime};
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message as ClientMessage;

        for terminal_event in [
            RuntimeEvent::Ended {
                status: "ended".into(),
            },
            RuntimeEvent::Error {
                code: "pty-error".into(),
                message: "wait failed".into(),
            },
        ] {
            let id = "resize-during-exit";
            let (state, _root) = prompted_session_state(id);
            let (runtime, mut commands) = SessionRuntime::live(24, 80);
            let output = runtime.output_tx.clone();
            state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let addr = listener.local_addr().unwrap();
            let router = crate::build_router(state.clone());
            let server = tokio::spawn(async move {
                axum::serve(listener, router).await.unwrap();
            });
            let (mut socket, _) =
                tokio_tungstenite::connect_async(format!("ws://{addr}/sessions/{id}/terminal"))
                    .await
                    .unwrap();

            // Establish the attachment and consume replay before the exit race.
            for expected in ["replay-start", "replay-end"] {
                let message = socket.next().await.unwrap().unwrap();
                let payload: serde_json::Value =
                    serde_json::from_str(message.to_text().unwrap()).unwrap();
                assert_eq!(payload["type"], expected);
            }
            output
                .send(RuntimeEvent::Output {
                    cursor: 0,
                    chunk: b"initial output".to_vec(),
                })
                .unwrap();
            assert_eq!(
                socket.next().await.unwrap().unwrap(),
                ClientMessage::Binary(b"initial output".to_vec())
            );
            socket
                .send(ClientMessage::Text(
                    r#"{"type":"resize","rows":30,"cols":100}"#.into(),
                ))
                .await
                .unwrap();
            let command = tokio::time::timeout(Duration::from_secs(2), commands.recv())
                .await
                .unwrap()
                .unwrap();
            let RuntimeCommand::Resize {
                accepted: Some(accepted),
                ..
            } = command
            else {
                panic!("expected acknowledged resize");
            };

            // Queue input and kill while resize is pending. The overflow
            // notification is a barrier proving the socket consumed both.
            for action in [
                serde_json::json!({"type":"input", "data":"queued input"}),
                serde_json::json!({"type":"kill"}),
                serde_json::json!({"type":"input", "data":"x".repeat(QUEUED_INPUT_CAP_BYTES + 1)}),
            ] {
                socket
                    .send(ClientMessage::Text(action.to_string()))
                    .await
                    .unwrap();
            }
            let message = tokio::time::timeout(Duration::from_secs(2), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let payload: serde_json::Value =
                serde_json::from_str(message.to_text().unwrap()).unwrap();
            assert_eq!(payload["type"], "input-dropped");

            state
                .sessions
                .lock()
                .unwrap()
                .get_mut(id)
                .unwrap()
                .info
                .lifecycle_phase = "ending".into();
            accepted.send(Err(())).unwrap();

            socket
                .send(ClientMessage::Text(
                    r#"{"type":"input","data":"input during drain"}"#.into(),
                ))
                .await
                .unwrap();
            assert!(
                tokio::time::timeout(Duration::from_millis(100), commands.recv())
                    .await
                    .is_err(),
                "rejected resize must discard queued commands while draining output"
            );

            output
                .send(RuntimeEvent::Output {
                    cursor: 1,
                    chunk: b"final output".to_vec(),
                })
                .unwrap();
            output.send(terminal_event.clone()).unwrap();
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(2), socket.next())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap(),
                ClientMessage::Binary(b"final output".to_vec())
            );
            let message = tokio::time::timeout(Duration::from_secs(2), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let payload: serde_json::Value =
                serde_json::from_str(message.to_text().unwrap()).unwrap();
            match terminal_event {
                RuntimeEvent::Ended { .. } => {
                    assert_eq!(
                        payload,
                        serde_json::json!({"type":"ended","status":"ended"})
                    );
                }
                RuntimeEvent::Error { .. } => {
                    assert_eq!(
                        payload,
                        serde_json::json!({
                            "type":"error", "code":"pty-error", "message":"wait failed"
                        })
                    );
                }
                _ => unreachable!(),
            }
            server.abort();
            let _ = server.await;
        }
    }

    #[test]
    fn pty_delivery_bookkeeping_finishes_before_resume_replaces_generation() {
        let id = "bookkeeping-resume";
        let (state, _root) = prompted_session_state(id);
        let (identity, replacement) = {
            let mut sessions = state.sessions.lock().unwrap();
            let original = sessions.get_mut(id).unwrap();
            original.info.lifecycle_phase = "ended".into();
            let identity = original.runtime.identity();
            let (kill_tx, _) = tokio::sync::watch::channel(false);
            let replacement = crate::SessionHandle {
                info: original.info.clone(),
                kill_tx,
                output_buffer: peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(24, 80),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            };
            (identity, replacement)
        };
        let (entered, entered_rx) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        let input_state = state.clone();
        let input_identity = identity.clone();
        let input = std::thread::spawn(move || {
            with_current_runtime_input(&input_state, id, &input_identity, || {
                entered.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(2)).unwrap();
                // The identity validated for accepted-input effects must still
                // own the session when those synchronous effects are applied.
                input_state.sessions.lock().unwrap()[id].runtime.identity()
            })
        });
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let (resumed, resumed_rx) = std::sync::mpsc::channel();
        let resume_state = state.clone();
        let generation = identity.run_generation;
        let resume = std::thread::spawn(move || {
            let admission = crate::session_application::try_install_claimed_resume_handle(
                &resume_state,
                id,
                replacement,
                true,
                Some(generation),
            )
            .unwrap();
            admission.commit();
            resumed.send(()).unwrap();
        });
        let replaced_during_effects = resumed_rx.recv_timeout(Duration::from_millis(100)).is_ok();
        release.send(()).unwrap();
        let effect_identity = input.join().unwrap().unwrap();
        resume.join().unwrap();
        assert!(
            !replaced_during_effects,
            "resume replaced the checked runtime during input effects"
        );
        assert_eq!(effect_identity, identity);
        assert!(with_current_runtime_input(&state, id, &identity, || ()).is_none());
    }

    #[test]
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn claude_escape_rechecks_only_current_oversized_snapshots() {
        use std::process::{Command, Stdio};
        let id = "claude-escape-redraw";
        let (state, _dir) = prompted_session_state(id);
        let registry = crate::runtime::prompt_authority::registry();
        registry.issue_with_native_id(id, "claude-code", "gen", Some("native"));
        let mut child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let _owner = registry.attach_claude_root(id, "gen", &child).unwrap();
        let push = |line| {
            state
                .sessions
                .lock()
                .unwrap()
                .get_mut(id)
                .unwrap()
                .output_buffer
                .push(line)
        };
        let capture = |context| ClaudeEscape::capture(&state, id, "\x1b", context);
        push("x".repeat(64 * 1024));
        push("redraw".into());
        let context = prepare_input_sensitivity(&state, id);
        assert!(context.sensitive);
        let escape = capture(&context).unwrap();
        assert!(ClaudeEscape::capture(&state, id, "\x1b[A", &context).is_none());
        push("Password:".into());
        assert!(capture(&context).is_none());
        assert!(escape.checked().is_some());
        let protected = capture(&prepare_input_sensitivity(&state, id)).unwrap();
        for _ in 0..5 {
            push("ordinary".into());
        }
        assert!(protected.checked().is_none());
        registry.revoke(id, "gen");
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn changing_output_or_runtime_invalidates_prepared_sensitivity_without_rescanning() {
        let (state, _dir) = prompted_session_state("sensitivity-race");
        let prepared = prepare_input_sensitivity(&state, "sensitivity-race");
        assert!(!prepared.sensitive);
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut("sensitivity-race")
            .unwrap()
            .output_buffer
            .push("Password:".into());
        assert!(validate_input_sensitivity(&state, "sensitivity-race", &prepared).0);
        let prepared = prepare_input_sensitivity(&state, "sensitivity-race");
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut("sensitivity-race")
            .unwrap()
            .runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
        assert!(validate_input_sensitivity(&state, "sensitivity-race", &prepared).0);
    }

    #[test]
    fn trailing_output_after_password_prompt_cannot_record_a_secret() {
        for trailing in [3, 4] {
            let (state, _dir) = prompted_session_state("trailing-sensitive");
            {
                let mut sessions = state.sessions.lock().unwrap();
                let handle = sessions.get_mut("trailing-sensitive").unwrap();
                handle.output_buffer.push("Password:".into());
                for _ in 0..trailing {
                    handle
                        .output_buffer
                        .push("ordinary background output".into());
                }
            }
            let context = snapshot_input_context(&state, "trailing-sensitive");
            assert!(context.0, "prompt followed by {trailing} lines");
            let read = || {
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_session("trailing-sensitive")
                    .unwrap()
            };
            let original = read();
            record_peon_input_side_effects(
                &state,
                "trailing-sensitive",
                "my protected response\r",
                context.0,
                context.1,
            );
            let after = read();
            assert_eq!(after.last_user_input, original.last_user_input);
            assert_eq!(after.label, original.label);
        }
    }

    #[test]
    fn oversized_observation_is_sensitive_before_input_and_cannot_record_a_topic() {
        let (state, _dir) = prompted_session_state("oversized-sensitive");
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut("oversized-sensitive")
            .unwrap()
            .output_buffer
            .push("ordinary terminal redraw ".repeat(4000));
        let context = snapshot_input_context(&state, "oversized-sensitive");
        assert!(
            context.0,
            "oversized observations must fail closed before dispatch"
        );
        let read = || {
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session("oversized-sensitive")
                .unwrap()
        };
        let original = read();
        record_peon_input_side_effects(
            &state,
            "oversized-sensitive",
            "my protected response\r",
            context.0,
            context.1,
        );
        let after = read();
        assert_eq!(after.last_user_input, original.last_user_input);
        assert_eq!(after.label, original.label);
    }

    fn prompted_session_state(session_id: &str) -> (Arc<crate::AppState>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: crate::peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        let mut info = test_session_info(
            session_id.to_string(),
            "Prompted session",
            dir.path().display().to_string(),
            "running",
            "now",
        );
        info.attention = Some("needs_you".into());
        info.observed_status = Some("waiting_for_input".into());
        info.metadata_source = Some("agent".into());
        info.metadata_confidence = Some(1.0);
        info.provenance.attention_source = Some("process".into());
        info.provenance.attention_confidence = Some(1.0);
        info.provenance.attention_origin = Some("process".into());
        info.needs_user_input = Some(true);
        info.detected_question = Some("Proceed?".into());
        info.suggested_options = Some(vec!["yes".into(), "no".into()]);
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            session_id.into(),
            crate::SessionHandle {
                info,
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
                active_work_hook: false,
            },
        );

        let mut meta = test_session_metadata(
            session_id,
            "Prompted session",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.lifecycle_phase = "active".into();
        meta.lifecycle = "alive".into();
        meta.connectivity = "online".into();
        meta.terminal_outcome = None;
        meta.attention = Some("needs_you".into());
        meta.observed_status = Some("waiting_for_input".into());
        meta.metadata_source = "agent".into();
        meta.metadata_confidence = 1.0;
        meta.provenance.attention_source = Some("process".into());
        meta.provenance.attention_confidence = Some(1.0);
        meta.provenance.attention_origin = Some("process".into());
        meta.needs_user_input = Some(true);
        meta.detected_question = Some("Proceed?".into());
        meta.suggested_options = Some(vec!["yes".into(), "no".into()]);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        (state, dir)
    }

    fn assert_prompt_is_cleared_as_working(state: &Arc<crate::AppState>, session_id: &str) {
        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_eq!(info.attention.as_deref(), Some("working"));
        assert_eq!(info.observed_status.as_deref(), Some("working"));
        assert_eq!(info.provenance.attention_source.as_deref(), Some("process"));
        assert_eq!(info.provenance.attention_confidence, Some(1.0));
        assert_eq!(info.needs_user_input, None);
        assert_eq!(info.detected_question, None);
        assert_eq!(info.suggested_options, None);

        let meta = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(meta.attention.as_deref(), Some("working"));
        assert_eq!(meta.observed_status.as_deref(), Some("working"));
        assert_eq!(meta.provenance.attention_source.as_deref(), Some("process"));
        assert_eq!(meta.provenance.attention_confidence, Some(1.0));
        assert_eq!(meta.needs_user_input, None);
        assert_eq!(meta.detected_question, None);
        assert_eq!(meta.suggested_options, None);
    }

    fn bind_validated_codex_permission(state: &Arc<crate::AppState>, session_id: &str) {
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.active_work_hook = true;
            handle.info.provenance.attention_source = Some("agent".into());
            handle.info.provenance.attention_confidence = Some(1.0);
            handle.info.provenance.attention_origin = Some("harness_hook".into());
            handle.info.needs_user_input = None;
            handle.info.detected_question = None;
            handle.info.suggested_options = None;
            let mut tracker = crate::runtime::codex_approval_application::NativeApprovalState::new(
                handle.runtime.run_generation(),
            );
            tracker.record_validated_permission(&handle.runtime.attention_owner);
            handle.runtime.native_approval = Some(tracker);
        }
        let ws = state.workspace.lock().unwrap();
        let store = &ws.as_ref().unwrap().metadata;
        let mut meta = store.read_session(session_id).unwrap();
        meta.provenance.attention_source = Some("agent".into());
        meta.provenance.attention_confidence = Some(1.0);
        meta.provenance.attention_origin = Some("harness_hook".into());
        meta.needs_user_input = None;
        meta.detected_question = None;
        meta.suggested_options = None;
        store.write_session(&meta);
    }

    #[test]
    fn bare_keystroke_preserves_idle_session_status_while_refreshing_bookkeeping() {
        let session_id = "bare-keystroke-idle";
        let (state, _dir) = prompted_session_state(session_id);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.info.attention = Some("idle".into());
            handle.info.observed_status = Some("idle".into());
            handle.info.needs_user_input = None;
            handle.info.detected_question = None;
            handle.info.suggested_options = None;
            handle.runtime.peon_output_revision = 7;
        }
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = ws
                .as_ref()
                .unwrap()
                .metadata
                .read_session(session_id)
                .unwrap();
            meta.attention = Some("idle".into());
            meta.observed_status = Some("idle".into());
            meta.needs_user_input = None;
            meta.detected_question = None;
            meta.suggested_options = None;
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }
        let stale = tokio::time::Instant::now() - std::time::Duration::from_secs(600);
        state
            .peon
            .last_output
            .write()
            .unwrap()
            .insert(session_id.to_string(), stale);
        let prior_generation = state.sessions.lock().unwrap()[session_id]
            .runtime
            .input_generation;

        assert_eq!(record_terminal_input(&state, session_id, "y"), None);

        let sessions = state.sessions.lock().unwrap();
        let handle = &sessions[session_id];
        assert_eq!(handle.info.attention.as_deref(), Some("idle"));
        assert_eq!(handle.info.observed_status.as_deref(), Some("idle"));
        assert_eq!(handle.runtime.input_generation, prior_generation + 1);
        assert!(handle.runtime.accepted_input_at.is_some());
        assert_eq!(handle.runtime.min_peon_output_revision, 7);
        drop(sessions);
        assert!(
            *state
                .peon
                .last_output
                .read()
                .unwrap()
                .get(session_id)
                .unwrap()
                > stale,
            "accepted bare input must refresh the idle baseline"
        );
        let meta = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(meta.attention.as_deref(), Some("idle"));
        assert_eq!(meta.observed_status.as_deref(), Some("idle"));
    }

    #[test]
    fn committed_newline_terminated_input_immediately_clears_prompt_to_working() {
        let session_id = "committed-newline";
        let (state, _dir) = prompted_session_state(session_id);

        assert_eq!(record_terminal_input(&state, session_id, "yes\r"), Some(()));

        assert_prompt_is_cleared_as_working(&state, session_id);
    }

    #[test]
    fn committed_bare_enter_with_empty_buffer_still_clears_prompt_to_working() {
        // collect_input_line reports no completed line for a bare Enter with
        // nothing typed first (e.g. accepting a prompt's default answer) —
        // that must still count as a submitted line, even for a hook-capable,
        // Peon-sourced session that would otherwise defer.
        let session_id = "committed-bare-enter";
        let (state, _dir) = prompted_session_state(session_id);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.active_work_hook = true;
        }
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = ws
                .as_ref()
                .unwrap()
                .metadata
                .read_session(session_id)
                .unwrap();
            meta.metadata_source = "peon".into();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        assert_eq!(record_terminal_input(&state, session_id, "\r"), None);

        assert_prompt_is_cleared_as_working(&state, session_id);
    }

    #[test]
    fn pasted_multiline_content_does_not_clear_a_hook_managed_prompt() {
        // xterm wraps a paste in ESC[200~ ... ESC[201~ and delivers it as one
        // frame; embedded newlines in the pasted text are literal content
        // being inserted, not the user pressing Enter to submit. A hook-
        // managed or Peon-sourced session must not treat this as a completed
        // line the way an actually-typed "text\r" is.
        let session_id = "committed-pasted-multiline";
        let (state, _dir) = prompted_session_state(session_id);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.active_work_hook = true;
        }

        // collect_input_line now shares the same paste-aware scan as the
        // attention gate: the embedded newlines are literal pasted text, not
        // line terminators, so the buffer retains the full paste intact
        // rather than fragmenting it into a premature label line.
        record_terminal_input(
            &state,
            session_id,
            "\x1b[200~line one\nline two\nline three\x1b[201~",
        );

        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_eq!(info.attention.as_deref(), Some("needs_you"));
        assert_eq!(
            state.peon.input_buf.read().unwrap()[session_id],
            "line one\nline two\nline three"
        );
    }

    #[test]
    fn bare_keystroke_commits_working_without_waiting_for_output() {
        let session_id = "bare-keystroke-prompt";
        let (state, _dir) = prompted_session_state(session_id);

        assert_eq!(record_terminal_input(&state, session_id, "y"), None);

        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_eq!(
            info.attention.as_deref(),
            Some("working"),
            "a bare keystroke at a hook-sourced needs_you commits working immediately, \
             matching the Enter-terminated path — no PTY output confirmation needed"
        );
        assert_eq!(info.observed_status.as_deref(), Some("working"));
        assert_eq!(info.metadata_source.as_deref(), Some("agent"));
        assert_eq!(info.provenance.attention_source.as_deref(), Some("process"));
    }

    #[test]
    fn committed_input_refreshes_idle_baseline() {
        let session_id = "committed-idle-baseline";
        let (state, _dir) = prompted_session_state(session_id);
        // Simulate a stale baseline, as if the session had been silent for a
        // while before the user's response arrived.
        state.peon.last_output.write().unwrap().insert(
            session_id.to_string(),
            tokio::time::Instant::now() - std::time::Duration::from_secs(600),
        );
        let stale = *state
            .peon
            .last_output
            .read()
            .unwrap()
            .get(session_id)
            .unwrap();

        record_terminal_input(&state, session_id, "y\r");

        let refreshed = *state
            .peon
            .last_output
            .read()
            .unwrap()
            .get(session_id)
            .unwrap();
        assert!(
            refreshed > stale,
            "accepted input must refresh the idle baseline, or the next Peon tick can flag a \
             just-resumed hookless session idle before its command produces output"
        );
    }

    #[test]
    fn already_working_input_advances_the_invalidation_boundary_without_rewriting_metadata() {
        let session_id = "already-working-skip";
        let (state, _dir) = prompted_session_state(session_id);
        // First input performs the real transition to working.
        record_terminal_input(&state, session_id, "y\r");
        assert_prompt_is_cleared_as_working(&state, session_id);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.runtime.peon_output_revision = 7;
        }
        let (generation, accepted_at) = {
            let sessions = state.sessions.lock().unwrap();
            let runtime = &sessions[session_id].runtime;
            (runtime.input_generation, runtime.accepted_input_at)
        };

        // Diverge the on-disk record from memory with a canary value that
        // the "already working" fast path does not check against — if the
        // fix regresses to unconditionally rewriting metadata, this canary
        // gets clobbered back to "working" by the second input below.
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = ws
                .as_ref()
                .unwrap()
                .metadata
                .read_session(session_id)
                .unwrap();
            meta.attention = Some("idle-canary".into());
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        record_terminal_input(&state, session_id, "z");

        let sessions = state.sessions.lock().unwrap();
        let runtime = &sessions[session_id].runtime;
        assert_eq!(runtime.input_generation, generation + 1);
        assert!(runtime.accepted_input_at > accepted_at);
        assert_eq!(runtime.min_peon_output_revision, 7);
        drop(sessions);

        let meta = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(
            meta.attention.as_deref(),
            Some("idle-canary"),
            "input arriving while the in-memory handle already reads \"working\" must not \
             re-read and rewrite persisted metadata"
        );
    }

    #[test]
    fn committed_single_key_with_active_work_hook_defers_to_the_hook() {
        // A hook-capable harness's own event is the source of truth for when
        // it starts working; a bare keystroke must not preempt it, or the
        // prompt could clear before the harness has actually reacted.
        let session_id = "committed-hook-defers";
        let (state, _dir) = prompted_session_state(session_id);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.info.metadata_source = Some("user".into());
            handle.active_work_hook = true;
        }
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = ws
                .as_ref()
                .unwrap()
                .metadata
                .read_session(session_id)
                .unwrap();
            meta.metadata_source = "user".into();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        assert_eq!(record_terminal_input(&state, session_id, "1"), None);

        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_eq!(info.attention.as_deref(), Some("needs_you"));
        assert_eq!(info.metadata_source.as_deref(), Some("user"));
    }

    #[test]
    fn codex_permission_approval_keystroke_clears_hook_prompt_to_working() {
        let session_id = "codex-permission-approval";
        let (state, _dir) = prompted_session_state(session_id);
        bind_validated_codex_permission(&state, session_id);

        assert_eq!(record_terminal_input(&state, session_id, "y"), None);

        assert_prompt_is_cleared_as_working(&state, session_id);
    }

    #[test]
    fn codex_permission_mouse_click_clears_hook_prompt_to_working() {
        let session_id = "codex-permission-mouse-click";
        let (state, _dir) = prompted_session_state(session_id);
        bind_validated_codex_permission(&state, session_id);

        assert_eq!(
            record_terminal_input(&state, session_id, "\x1b[<0;10;5M"),
            None
        );

        assert_prompt_is_cleared_as_working(&state, session_id);
    }

    #[test]
    fn codex_permission_mouse_motion_does_not_clear_hook_prompt() {
        let session_id = "codex-permission-mouse-motion";
        let (state, _dir) = prompted_session_state(session_id);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.info.metadata_source = Some("codex_hook".into());
            handle.active_work_hook = true;
        }

        record_terminal_input(&state, session_id, "\x1b[<35;10;5M");

        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_eq!(info.attention.as_deref(), Some("needs_you"));
        assert_eq!(info.observed_status.as_deref(), Some("waiting_for_input"));
    }

    #[test]
    fn committed_line_preserves_user_attention_override() {
        let session_id = "committed-line-overrides";
        let (state, _dir) = prompted_session_state(session_id);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.info.metadata_source = Some("user".into());
            handle.info.provenance.attention_source = Some("user".into());
            handle.info.provenance.attention_origin = Some("user".into());
            handle.active_work_hook = true;
        }
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = ws
                .as_ref()
                .unwrap()
                .metadata
                .read_session(session_id)
                .unwrap();
            meta.metadata_source = "user".into();
            meta.provenance.attention_source = Some("user".into());
            meta.provenance.attention_origin = Some("user".into());
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        assert_eq!(record_terminal_input(&state, session_id, "1\r"), Some(()));

        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_eq!(info.attention.as_deref(), Some("needs_you"));
        let meta = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(meta.attention.as_deref(), Some("needs_you"));
    }

    #[test]
    fn committed_input_does_not_clear_a_different_persisted_agent_wait() {
        let session_id = "input-different-persisted-wait";
        let (state, _dir) = prompted_session_state(session_id);
        {
            let ws = state.workspace.lock().unwrap();
            let store = &ws.as_ref().unwrap().metadata;
            let mut meta = store.read_session(session_id).unwrap();
            meta.observed_status = Some("blocked".into());
            meta.attention = Some("blocked".into());
            meta.provenance.attention_source = Some("agent".into());
            meta.provenance.attention_origin = Some("harness_hook".into());
            store.write_session(&meta);
        }

        record_terminal_input(&state, session_id, "yes\r");

        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_eq!(info.observed_status.as_deref(), Some("waiting_for_input"));
        let meta = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(meta.observed_status.as_deref(), Some("blocked"));
    }

    #[test]
    fn committed_line_does_not_clear_an_unrelated_elicitation() {
        let session_id = "input-unrelated-elicitation";
        let (state, _dir) = prompted_session_state(session_id);
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(session_id)
            .unwrap()
            .runtime
            .active_prompt_kind =
            Some(crate::runtime::session_runtime::RuntimePromptKind::Elicitation);

        record_terminal_input(&state, session_id, "yes\r");

        assert_eq!(
            state.sessions.lock().unwrap()[session_id]
                .info
                .observed_status
                .as_deref(),
            Some("waiting_for_input")
        );
        let meta = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(meta.observed_status.as_deref(), Some("waiting_for_input"));
    }

    #[test]
    fn validated_harness_elicitation_needs_submitted_input_and_process_authority() {
        for (harness, source, expected) in [
            ("claude-code", "process", "working"),
            ("copilot", "process", "working"),
            ("claude-code", "agent", "waiting_for_input"),
            ("copilot", "agent", "waiting_for_input"),
        ] {
            let session_id = format!("elicitation-{harness}-{source}");
            let (state, _dir) = prompted_session_state(&session_id);
            {
                let mut sessions = state.sessions.lock().unwrap();
                let handle = sessions.get_mut(&session_id).unwrap();
                handle.info.harness = Some(harness.into());
                handle.info.harness_id = Some(harness.into());
                handle.info.provenance.attention_source = Some(source.into());
                handle.runtime.active_prompt_kind =
                    Some(crate::runtime::session_runtime::RuntimePromptKind::Elicitation);
                handle.active_work_hook = true;
            }
            {
                let ws = state.workspace.lock().unwrap();
                let store = &ws.as_ref().unwrap().metadata;
                let mut meta = store.read_session(&session_id).unwrap();
                meta.provenance.attention_source = Some(source.into());
                meta.provenance.attention_origin = Some(if source == "agent" {
                    "harness_hook".into()
                } else {
                    "process".into()
                });
                store.write_session(&meta);
            }
            let authority = crate::runtime::prompt_authority::registry();
            authority.issue(&session_id, harness, "generation");
            assert_eq!(
                authority.register_native_id(
                    &session_id,
                    harness,
                    "generation",
                    "native-id",
                    false,
                    None,
                ),
                crate::runtime::prompt_authority::BindResult::Bound
            );
            assert!(authority.activate(&session_id, harness, "generation", "native-id"));

            record_terminal_input(&state, &session_id, "x");
            assert_eq!(
                state.sessions.lock().unwrap()[&session_id]
                    .info
                    .observed_status
                    .as_deref(),
                Some("waiting_for_input"),
                "bare key must not clear {harness} {source} elicitation"
            );
            record_terminal_input(&state, &session_id, "\r");
            assert_eq!(
                state.sessions.lock().unwrap()[&session_id]
                    .info
                    .observed_status
                    .as_deref(),
                Some(expected),
                "submitted input at {harness} {source} elicitation"
            );
            assert_eq!(
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_session(&session_id)
                    .unwrap()
                    .observed_status
                    .as_deref(),
                Some(expected),
            );
            authority.remove(&session_id);
        }
    }

    #[test]
    fn committed_single_key_leaves_peon_sourced_prompt_for_the_next_poll() {
        // Peon's own guess is the least certain source — an ordinary shell
        // session echoes every keystroke, so a bare key can't be trusted as
        // submission evidence here the way it can for a harness-reported
        // prompt. Leave it for Peon's next real poll to confirm.
        let session_id = "committed-peon-sourced";
        let (state, _dir) = prompted_session_state(session_id);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.info.metadata_source = Some("peon".into());
            handle.info.provenance.attention_source = Some("peon".into());
            handle.info.provenance.attention_origin = Some("peon".into());
        }
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = ws
                .as_ref()
                .unwrap()
                .metadata
                .read_session(session_id)
                .unwrap();
            meta.metadata_source = "peon".into();
            meta.provenance.attention_source = Some("peon".into());
            meta.provenance.attention_origin = Some("peon".into());
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        assert_eq!(record_terminal_input(&state, session_id, "y"), None);

        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_eq!(info.attention.as_deref(), Some("needs_you"));
        assert_eq!(info.metadata_source.as_deref(), Some("peon"));
    }

    #[test]
    fn empty_input_does_not_clear_a_prompt() {
        let session_id = "empty-input";
        let (state, _dir) = prompted_session_state(session_id);

        assert_eq!(record_terminal_input(&state, session_id, ""), None);

        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_eq!(info.attention.as_deref(), Some("needs_you"));
        assert_eq!(info.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(info.metadata_source.as_deref(), Some("agent"));
    }

    #[test]
    fn rejected_input_does_not_clear_a_prompt() {
        let session_id = "rejected-input";
        let (state, _dir) = prompted_session_state(session_id);

        let _ = record_input_after_delivery(
            &state,
            session_id,
            Some(&PendingTerminalInput {
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                claude_escape: None,
                data: "y".into(),
                is_sensitive: false,
                output_boundary: 0,
                identity_reset_prepared: false,
                summary: None,
            }),
            &Err(()),
            false,
            None,
        );

        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_eq!(info.attention.as_deref(), Some("needs_you"));
        assert_eq!(info.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(info.metadata_source.as_deref(), Some("agent"));
    }

    #[test]
    fn sensitivity_snapshot_survives_a_moved_on_output_buffer() {
        // Regression for the race this snapshot-before-dispatch design fixes:
        // if a captured pre-dispatch `is_sensitive=true` decision were
        // ignored in favor of re-checking the *current* buffer, a password
        // that already scrolled out of the detection window would be
        // misclassified as safe and persisted in plaintext.
        let session_id = "password-race";
        let (state, _dir) = prompted_session_state(session_id);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            // The live buffer no longer shows the password prompt — it has
            // already scrolled past by the time this bookkeeping runs.
            handle.output_buffer.push("Login successful".to_string());
            handle.output_buffer.push("$ ".to_string());
        }

        record_peon_input_side_effects(&state, session_id, "hunter2\r", true, 0);

        let ws = state.workspace.lock().unwrap();
        let meta = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_ne!(
            meta.last_user_input.as_deref(),
            Some("hunter2"),
            "a pre-dispatch sensitive decision must not be overridden by a moved-on live buffer"
        );
        assert_ne!(meta.label, "hunter2");
        drop(ws);

        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_ne!(info.label, "hunter2");
    }

    #[test]
    fn non_sensitive_snapshot_still_records_label_and_hint() {
        let session_id = "non-sensitive-input";
        let (state, _dir) = prompted_session_state(session_id);

        record_peon_input_side_effects(&state, session_id, "add retry logic\r", false, 0);

        let ws = state.workspace.lock().unwrap();
        let meta = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(meta.last_user_input.as_deref(), Some("add retry logic"));
    }

    #[test]
    fn first_descriptive_line_seeds_placeholder_label_and_queues_topic_inference() {
        // ADR 0029: the placeholder label is a one-shot seed, immediately
        // replaced with the typed line as a synchronous fallback while Peon's
        // InputLabel inference (queued here) produces the real topic later.
        let session_id = "fresh-session-seed";
        let (state, _dir) = prompted_session_state(session_id);
        let placeholder = crate::session_types::placeholder_label(session_id);
        {
            let mut sessions = state.sessions.lock().unwrap();
            sessions.get_mut(session_id).unwrap().info.label = placeholder.clone();
        }
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = ws
                .as_ref()
                .unwrap()
                .metadata
                .read_session(session_id)
                .unwrap();
            meta.label = placeholder.clone();
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        record_terminal_input(&state, session_id, "fix the login redirect bug\r");

        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_eq!(info.label, "fix the login redirect bug");
        let meta = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(meta.label, "fix the login redirect bug");
        assert_eq!(
            state.peon.label_hint.read().unwrap().get(session_id),
            Some(&crate::LabelHint {
                text: "fix the login redirect bug".into(),
                epoch: 0,
                from_initial_prompt: false,
                context: Vec::new(),
            })
        );
        assert!(state
            .peon
            .label_pending
            .read()
            .unwrap()
            .contains(session_id));
    }

    #[test]
    fn terminal_input_keeps_full_hint_when_pr_is_after_display_limit() {
        let session_id = "long-terminal-input";
        let (state, _dir) = prompted_session_state(session_id);
        let placeholder = crate::session_types::placeholder_label(session_id);
        {
            let mut sessions = state.sessions.lock().unwrap();
            sessions.get_mut(session_id).unwrap().info.label = placeholder.clone();
        }
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = ws
                .as_ref()
                .unwrap()
                .metadata
                .read_session(session_id)
                .unwrap();
            meta.label = placeholder;
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }
        let input = format!("review {} PR #249", "important changes ".repeat(6));
        let display: String = input.chars().take(100).collect();

        record_terminal_input(&state, session_id, &format!("{input}\r"));

        let meta = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(meta.label, display);
        assert_eq!(meta.last_user_input.as_deref(), Some(display.as_str()));
        assert_eq!(
            state.peon.label_hint.read().unwrap().get(session_id),
            Some(&crate::LabelHint {
                text: input.clone(),
                epoch: 0,
                from_initial_prompt: false,
                context: Vec::new(),
            })
        );
    }

    #[test]
    fn subsequent_descriptive_line_does_not_change_an_already_seeded_label() {
        // `prompted_session_state` starts with a non-placeholder label
        // ("Prompted session"), simulating a session whose label has already
        // been seeded — further keystrokes must not churn it (ADR 0029).
        let session_id = "already-seeded-label";
        let (state, _dir) = prompted_session_state(session_id);

        record_terminal_input(&state, session_id, "now do something unrelated\r");

        let info = state.sessions.lock().unwrap()[session_id].info.clone();
        assert_eq!(info.label, "Prompted session");
        let meta = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(meta.label, "Prompted session");
        assert!(state
            .peon
            .label_hint
            .read()
            .unwrap()
            .get(session_id)
            .is_none());
        assert!(!state
            .peon
            .label_pending
            .read()
            .unwrap()
            .contains(session_id));
    }

    /// Persists `harness` as the session's durable harness ID — the only ID a
    /// declared reset command is matched against (ADR 0040).
    fn set_harness(state: &Arc<crate::AppState>, session_id: &str, harness: &str) {
        let ws = state.workspace.lock().unwrap();
        let store = &ws.as_ref().unwrap().metadata;
        let mut meta = store.read_session(session_id).unwrap();
        meta.harness = harness.into();
        store.write_session(&meta);
    }

    /// Seeds both copies of an already-established topic label.
    fn set_label(state: &Arc<crate::AppState>, session_id: &str, label: &str) {
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(session_id)
            .unwrap()
            .info
            .label = label.into();
        let ws = state.workspace.lock().unwrap();
        let store = &ws.as_ref().unwrap().metadata;
        let mut meta = store.read_session(session_id).unwrap();
        meta.label = label.into();
        store.write_session(&meta);
    }

    /// Plants the queued label work a reset must clear: a hint at `epoch`, the
    /// pending-inference flag, and the matching per-session epoch.
    fn seed_label_hint(state: &Arc<crate::AppState>, session_id: &str, text: &str, epoch: u64) {
        state.peon.label_hint.write().unwrap().insert(
            session_id.to_string(),
            crate::LabelHint {
                text: text.to_string(),
                epoch,
                from_initial_prompt: false,
                context: Vec::new(),
            },
        );
        state
            .peon
            .label_pending
            .write()
            .unwrap()
            .insert(session_id.to_string());
        state
            .peon
            .label_epochs
            .write()
            .unwrap()
            .insert(session_id.to_string(), epoch);
    }

    #[test]
    fn label_bookkeeping_epoch_serializes_hint_seeding_with_reset() {
        let id = "label-reset-race";
        let (state, _dir) = prompted_session_state(id);
        set_harness(&state, id, "claude-code");
        set_label(&state, id, "Old conversation title");

        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let worker_state = state.clone();
        let worker_id = id.to_string();
        let worker = std::thread::spawn(move || {
            with_label_epoch_read(&worker_state, &worker_id, |epoch| {
                queue_label_hint_at_epoch(
                    &worker_state,
                    &worker_id,
                    "old topic".into(),
                    epoch,
                    false,
                );
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            });
        });
        entered_rx.recv().unwrap();

        let reset_state = state.clone();
        let reset_id = id.to_string();
        let (reset_done_tx, reset_done_rx) = std::sync::mpsc::channel();
        let reset = std::thread::spawn(move || {
            let reset = reset_label_for_declared_command(&reset_state, &reset_id, "/new", None);
            reset_done_tx.send(reset).unwrap();
        });

        assert!(reset_done_rx
            .recv_timeout(std::time::Duration::from_millis(500))
            .is_err());
        release_tx.send(()).unwrap();
        worker.join().unwrap();
        assert!(reset_done_rx.recv().unwrap());
        reset.join().unwrap();

        assert!(state.peon.label_hint.read().unwrap().get(id).is_none());
        assert_eq!(label_epoch(&state, id), 1);
    }

    #[test]
    fn application_reset_lookup_uses_persisted_harness_and_exact_trimmed_match() {
        let id = "application-reset-lookup";
        let (state, _dir) = prompted_session_state(id);
        set_harness(&state, id, "claude-code");
        let application = crate::session_application::SessionApplication::new(state.clone());

        assert!(application.is_persisted_harness_label_reset(id, "  /new\r\n"));
        assert!(!application.is_persisted_harness_label_reset(id, "/NEW"));
        assert!(!application.is_persisted_harness_label_reset(id, "/new extra"));

        set_harness(&state, id, "unknown-harness");
        assert!(!application.is_persisted_harness_label_reset(id, "/new"));

        *state.workspace.lock().unwrap() = None;
        assert!(!application.is_persisted_harness_label_reset(id, "/new"));
    }

    #[test]
    fn codex_clear_grant_precedes_delivery_and_is_rolled_back_on_rejection() {
        let id = "codex-reset-preflight";
        let (state, _dir) = prompted_session_state(id);
        set_harness(&state, id, "codex");
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            let mut metadata = store.read_session(id).unwrap();
            metadata.resume = Some(crate::harness::ResumeMemory {
                state: crate::harness::ResumeState::Available,
                preferred_strategy: crate::harness::ResumeStrategy::Exact,
                harness_session_id: Some("native-before-clear".into()),
                latest_fallback: false,
                last_seen_at: Some("before".into()),
            });
            store.write_session(&metadata);
        }

        let pending = capture_pending_terminal_input(
            &state,
            id,
            "/clear\r".into(),
            &prepare_input_sensitivity(&state, id),
        );
        assert!(pending.identity_reset_prepared);
        assert!(
            crate::codex_session_store::native_identity_reset_is_authorized(
                id,
                "native-before-clear"
            )
        );

        let _ = record_input_after_delivery(&state, id, Some(&pending), &Err(()), false, None);
        assert!(
            !crate::codex_session_store::native_identity_reset_is_authorized(
                id,
                "native-before-clear"
            )
        );
    }

    fn live_label(state: &Arc<crate::AppState>, session_id: &str) -> String {
        state.sessions.lock().unwrap()[session_id]
            .info
            .label
            .clone()
    }

    fn stored_label(state: &Arc<crate::AppState>, session_id: &str) -> String {
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap()
            .label
    }

    fn label_epoch(state: &Arc<crate::AppState>, session_id: &str) -> u64 {
        state
            .peon
            .label_epochs
            .read()
            .unwrap()
            .get(session_id)
            .copied()
            .unwrap_or(0)
    }

    /// Asserts the whole label lifecycle is exactly as `set_label` /
    /// `seed_label_hint` left it: no reset happened.
    fn assert_label_lifecycle_untouched(
        state: &Arc<crate::AppState>,
        session_id: &str,
        case: &str,
    ) {
        assert_eq!(
            live_label(state, session_id),
            "Old conversation title",
            "{case}"
        );
        assert_eq!(
            stored_label(state, session_id),
            "Old conversation title",
            "{case}"
        );
        assert_eq!(
            state.peon.label_hint.read().unwrap().get(session_id),
            Some(&crate::LabelHint {
                text: "old topic".into(),
                epoch: 0,
                from_initial_prompt: false,
                context: Vec::new(),
            }),
            "{case}"
        );
        assert!(
            state
                .peon
                .label_pending
                .read()
                .unwrap()
                .contains(session_id),
            "{case}"
        );
        assert_eq!(label_epoch(state, session_id), 0, "{case}");
    }

    #[test]
    fn declared_reset_replaces_live_and_persisted_label_and_rearms_seeding() {
        let id = "label-reset";
        let (state, _dir) = prompted_session_state(id);
        set_harness(&state, id, "claude-code");
        set_label(&state, id, "Old conversation title");
        seed_label_hint(&state, id, "old topic", 0);

        record_terminal_input(&state, id, "  /new\r");

        let placeholder = crate::session_types::placeholder_label(id);
        assert_eq!(live_label(&state, id), placeholder);
        assert_eq!(stored_label(&state, id), placeholder);
        assert!(state.peon.label_hint.read().unwrap().get(id).is_none());
        assert!(!state.peon.label_pending.read().unwrap().contains(id));
        assert_eq!(label_epoch(&state, id), 1);

        record_terminal_input(&state, id, "fix the next login bug\r");
        assert_eq!(live_label(&state, id), "fix the next login bug");
        assert_eq!(stored_label(&state, id), "fix the next login bug");
        // The re-armed hint must carry the post-reset epoch, not the epoch the
        // cleared conversation's work was queued under — that value is the
        // whole basis for rejecting a stale in-flight refinement.
        assert_eq!(
            state.peon.label_hint.read().unwrap().get(id),
            Some(&crate::LabelHint {
                text: "fix the next login bug".into(),
                epoch: 1,
                from_initial_prompt: false,
                context: Vec::new(),
            })
        );
    }

    #[test]
    fn committed_input_order_advances_when_attention_persistence_fails() {
        let id = "committed-input-persist-fails";
        let (state, dir) = prompted_session_state(id);
        set_harness(&state, id, "claude-code");
        let sessions_dir = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        let record = sessions_dir.join(format!("{id}.json"));
        let before = std::fs::read(&record).unwrap();
        std::fs::create_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();

        record_terminal_input(&state, id, "respond to the prompt\r");
        assert_eq!(std::fs::read(&record).unwrap(), before);

        assert!(state.sessions.lock().unwrap()[id]
            .runtime
            .committed_input_at
            .is_some());
        assert_eq!(
            state.sessions.lock().unwrap()[id]
                .runtime
                .committed_input_sequence,
            1
        );
        std::fs::remove_dir_all(sessions_dir.join(format!("{id}.json.write-blocked"))).unwrap();
        drop(dir);
    }

    #[test]
    fn each_declared_command_resets_its_own_harness() {
        // Every entry of a harness's declared list resets, not just the first,
        // and each harness's own list applies (ADR 0040).
        for (case, harness, command) in [
            ("claude-code /clear", "claude-code", "/clear"),
            ("claude-code /reset", "claude-code", "/reset"),
            ("opencode /clear", "opencode", "/clear"),
            ("opencode /new", "opencode", "/new"),
            ("codex /clear", "codex", "/clear"),
            ("codex /new", "codex", "/new"),
            ("antigravity /clear", "antigravity", "/clear"),
            ("antigravity /new", "antigravity", "/new"),
            ("copilot /clear", "copilot", "/clear"),
            ("copilot /new", "copilot", "/new"),
        ] {
            let id = "label-reset-declared";
            let (state, _dir) = prompted_session_state(id);
            set_harness(&state, id, harness);
            set_label(&state, id, "Old conversation title");
            seed_label_hint(&state, id, "old topic", 0);

            record_terminal_input(&state, id, &format!("{command}\r"));

            let placeholder = crate::session_types::placeholder_label(id);
            assert_eq!(live_label(&state, id), placeholder, "{case}");
            assert_eq!(stored_label(&state, id), placeholder, "{case}");
            assert!(
                state.peon.label_hint.read().unwrap().get(id).is_none(),
                "{case}"
            );
            assert!(
                !state.peon.label_pending.read().unwrap().contains(id),
                "{case}"
            );
            assert_eq!(label_epoch(&state, id), 1, "{case}");
        }
    }

    #[test]
    fn a_second_declared_reset_advances_the_epoch_again() {
        // Each reset must invalidate only the work queued before it, so the
        // epoch accumulates rather than latching at its first value.
        let id = "label-reset-repeated";
        let (state, _dir) = prompted_session_state(id);
        set_harness(&state, id, "claude-code");
        set_label(&state, id, "Old conversation title");

        record_terminal_input(&state, id, "/clear\r");
        assert_eq!(label_epoch(&state, id), 1);
        record_terminal_input(&state, id, "fix the next login bug\r");
        assert_eq!(
            state.peon.label_hint.read().unwrap().get(id),
            Some(&crate::LabelHint {
                text: "fix the next login bug".into(),
                epoch: 1,
                from_initial_prompt: false,
                context: Vec::new(),
            })
        );

        record_terminal_input(&state, id, "/reset\r");

        assert_eq!(label_epoch(&state, id), 2);
        assert_eq!(
            live_label(&state, id),
            crate::session_types::placeholder_label(id)
        );
        assert!(state.peon.label_hint.read().unwrap().get(id).is_none());
        assert!(!state.peon.label_pending.read().unwrap().contains(id));

        record_terminal_input(&state, id, "then rework the retry policy\r");
        assert_eq!(
            state.peon.label_hint.read().unwrap().get(id),
            Some(&crate::LabelHint {
                text: "then rework the retry policy".into(),
                epoch: 2,
                from_initial_prompt: false,
                context: Vec::new(),
            })
        );
    }

    #[test]
    fn near_miss_reset_commands_leave_the_label_lifecycle_untouched() {
        // Only an exact, trimmed match resets (ADR 0040): no extra arguments,
        // no missing prefix, no case folding.
        for (case, harness, input) in [
            (
                "claude-code trailing argument",
                "claude-code",
                "/new extra\r",
            ),
            ("claude-code missing slash prefix", "claude-code", "new\r"),
            ("claude-code different case", "claude-code", "/NEW\r"),
            (
                "antigravity trailing argument",
                "antigravity",
                "/clear extra\r",
            ),
            (
                "antigravity new with argument",
                "antigravity",
                "/new task\r",
            ),
            ("antigravity missing slash prefix", "antigravity", "clear\r"),
            ("antigravity different case", "antigravity", "/NEW\r"),
        ] {
            let id = "label-reset-near-miss";
            let (state, _dir) = prompted_session_state(id);
            set_harness(&state, id, harness);
            set_label(&state, id, "Old conversation title");
            seed_label_hint(&state, id, "old topic", 0);

            record_terminal_input(&state, id, input);

            assert_label_lifecycle_untouched(&state, id, case);
        }
    }

    #[test]
    fn declared_reset_is_scoped_to_the_harness_that_declares_it() {
        // Generic shell declares no reset commands. Antigravity does not declare /reset.
        for (case, harness, input) in [
            ("generic-shell /clear", "generic-shell", "/clear\r"),
            ("generic-shell /new", "generic-shell", "/new\r"),
            ("generic-shell /reset", "generic-shell", "/reset\r"),
            ("antigravity undeclared /reset", "antigravity", "/reset\r"),
        ] {
            let id = "label-reset-scoped";
            let (state, _dir) = prompted_session_state(id);
            set_harness(&state, id, harness);
            set_label(&state, id, "Old conversation title");
            seed_label_hint(&state, id, "old topic", 0);

            record_terminal_input(&state, id, input);

            assert_label_lifecycle_untouched(&state, id, case);
        }
    }

    #[test]
    fn antigravity_label_resets_preserve_identity_and_require_delivery() {
        for (case, harness, command) in [
            ("antigravity /clear", "antigravity", "/clear"),
            ("antigravity /new", "antigravity", "/new"),
        ] {
            let id = "label-reset-isolated";
            let (state, _dir) = prompted_session_state(id);
            set_harness(&state, id, harness);
            set_label(&state, id, "Old conversation title");
            seed_label_hint(&state, id, "old topic", 0);
            let initial_resume = crate::harness::ResumeMemory {
                state: crate::harness::ResumeState::Available,
                preferred_strategy: crate::harness::ResumeStrategy::Exact,
                harness_session_id: Some("native-id-preserved".into()),
                latest_fallback: false,
                last_seen_at: Some("before".into()),
            };
            {
                let workspace = state.workspace.lock().unwrap();
                let store = &workspace.as_ref().unwrap().metadata;
                let mut metadata = store.read_session(id).unwrap();
                metadata.resume = Some(initial_resume.clone());
                store.write_session(&metadata);
            }

            let pending = capture_pending_terminal_input(
                &state,
                id,
                format!("{command}\r"),
                &prepare_input_sensitivity(&state, id),
            );
            assert!(
                !pending.identity_reset_prepared,
                "{case}: label reset must not arm native identity replacement"
            );

            // Failed PTY delivery must leave label state and resume untouched.
            let _ = record_input_after_delivery(&state, id, Some(&pending), &Err(()), false, None);
            assert_label_lifecycle_untouched(&state, id, &format!("{case} failed delivery"));
            let after_failed = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            assert_eq!(after_failed.resume, Some(initial_resume.clone()), "{case}");

            // Successful PTY delivery resets only the label lifecycle, not native identity.
            let _ = record_input_after_delivery(&state, id, Some(&pending), &Ok(()), false, None);
            let placeholder = crate::session_types::placeholder_label(id);
            assert_eq!(live_label(&state, id), placeholder, "{case}");
            assert_eq!(stored_label(&state, id), placeholder, "{case}");
            assert!(
                state.peon.label_hint.read().unwrap().get(id).is_none(),
                "{case}"
            );
            assert!(
                !state.peon.label_pending.read().unwrap().contains(id),
                "{case}"
            );
            assert_eq!(label_epoch(&state, id), 1, "{case}");
            let after_delivered = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(id)
                .unwrap();
            assert_eq!(after_delivered.last_user_input, None, "{case}");
            assert_eq!(after_delivered.resume, Some(initial_resume), "{case}");
        }
    }

    #[test]
    fn empty_persisted_harness_id_never_resets_even_with_a_live_harness_id() {
        // The persisted `SessionMetadata.harness` is the only source; there is
        // deliberately no fallback to the live `SessionInfo.harness_id`.
        let id = "label-reset-no-persisted-harness";
        let (state, _dir) = prompted_session_state(id);
        set_harness(&state, id, "");
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id)
            .unwrap()
            .info
            .harness_id = Some("claude-code".into());
        set_label(&state, id, "Old conversation title");
        seed_label_hint(&state, id, "old topic", 0);

        record_terminal_input(&state, id, "/new\r");

        assert_label_lifecycle_untouched(&state, id, "empty persisted harness id");
    }

    #[test]
    fn unknown_persisted_harness_id_never_resets() {
        let id = "label-reset-unknown-harness";
        let (state, _dir) = prompted_session_state(id);
        set_harness(&state, id, "mystery-tool");
        set_label(&state, id, "Old conversation title");
        seed_label_hint(&state, id, "old topic", 0);

        record_terminal_input(&state, id, "/new\r");

        assert_label_lifecycle_untouched(&state, id, "unknown persisted harness id");
    }

    #[test]
    fn sensitive_input_never_resets_the_label() {
        // A password typed at a prompt that happens to read `/new` must not be
        // interpreted as a command: sensitivity is decided before dispatch.
        let id = "label-reset-sensitive";
        let (state, _dir) = prompted_session_state(id);
        set_harness(&state, id, "claude-code");
        set_label(&state, id, "Old conversation title");
        seed_label_hint(&state, id, "old topic", 0);

        record_peon_input_side_effects(&state, id, "/new\r", true, 0);

        assert_label_lifecycle_untouched(&state, id, "pre-dispatch sensitive input");
    }

    #[test]
    fn declared_reset_command_is_not_recorded_as_last_user_input() {
        let id = "label-reset-last-input";
        let (state, _dir) = prompted_session_state(id);
        set_harness(&state, id, "claude-code");
        set_label(&state, id, "Old conversation title");

        record_terminal_input(&state, id, "/new\r");

        let meta = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(meta.last_user_input, None);
    }

    #[test]
    fn terminal_env_overrides_force_color_capability() {
        let overrides = terminal_env_overrides();

        assert!(overrides.contains(&("TERM".into(), "xterm-256color".into())));
        assert!(overrides.contains(&("COLORTERM".into(), "truecolor".into())));
        assert!(overrides.contains(&("FORCE_COLOR".into(), "1".into())));
        assert!(overrides.contains(&("CLICOLOR".into(), "1".into())));
        assert!(overrides.contains(&("TERM_PROGRAM".into(), "OrkWorks".into())));
    }

    #[test]
    fn session_env_overrides_include_orkworks_session_and_port() {
        let overrides = session_env_overrides("session-123", Some(5173), "the-report-token");
        assert!(overrides.contains(&("ORKWORKS_SESSION_ID".into(), "session-123".into())));
        assert!(overrides.contains(&("ORKWORKS_PORT".into(), "5173".into())));
    }

    #[test]
    fn session_env_overrides_omit_port_when_unknown() {
        let overrides = session_env_overrides("session-123", None, "the-report-token");
        assert!(overrides.contains(&("ORKWORKS_SESSION_ID".into(), "session-123".into())));
        assert!(!overrides.iter().any(|(key, _)| key == "ORKWORKS_PORT"));
    }

    #[test]
    fn session_env_overrides_include_report_token() {
        let overrides = session_env_overrides("session-123", Some(5173), "a-report-token-value");
        assert!(overrides.contains(&(
            "ORKWORKS_REPORT_TOKEN".into(),
            "a-report-token-value".into()
        )));
    }

    #[test]
    fn session_env_overrides_forward_only_the_supplied_prompt_hook_generation() {
        let enabled = session_env_overrides_with_prompt_generation(
            "session-123",
            Some(5173),
            "the-report-token",
            Some("immutable-generation"),
        );
        assert!(enabled.contains(&(
            "ORKWORKS_PROMPT_HOOK_GENERATION".into(),
            "immutable-generation".into()
        )));

        let disabled = session_env_overrides_with_prompt_generation(
            "session-123",
            Some(5173),
            "the-report-token",
            None,
        );
        assert!(!disabled
            .iter()
            .any(|(key, _)| key == "ORKWORKS_PROMPT_HOOK_GENERATION"));
    }

    // -- Workflow-observation reporting capability ---------------------------

    #[test]
    fn new_workflow_report_token_is_sixty_four_lowercase_hex_chars() {
        let token = new_workflow_report_token().expect("token generation succeeds");
        assert_eq!(token.len(), 64, "32 bytes hex-encoded is 64 chars");
        assert!(
            token
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "token must be lowercase hex: {token}"
        );
    }

    #[test]
    fn new_workflow_report_token_generates_independent_values() {
        let a = new_workflow_report_token().unwrap();
        let b = new_workflow_report_token().unwrap();
        assert_ne!(a, b, "each session must receive an independent token");
    }

    #[test]
    fn new_workflow_report_token_fails_closed_when_os_randomness_fails() {
        let _force = ForceTokenGenerationFailure::enable();
        let result = new_workflow_report_token();
        assert!(
            result.is_err(),
            "a getrandom failure must propagate, not silently substitute a weak token"
        );
    }

    #[test]
    fn verify_workflow_report_token_accepts_the_live_token() {
        let session_id = format!("cap-test-{}", uuid::Uuid::new_v4());
        set_workflow_report_token(&session_id, "correct-token".to_string());
        assert!(verify_workflow_report_token(&session_id, "correct-token"));
    }

    #[test]
    fn workflow_report_session_for_token_returns_the_matching_live_session() {
        let session_id = format!("cap-test-{}", uuid::Uuid::new_v4());
        set_workflow_report_token(&session_id, "lookup-token".to_string());

        assert_eq!(
            workflow_report_session_for_token("lookup-token"),
            Some(session_id.clone())
        );

        clear_workflow_report_token(&session_id);
        assert_eq!(workflow_report_session_for_token("lookup-token"), None);
    }

    #[test]
    fn verify_workflow_report_token_rejects_wrong_token() {
        let session_id = format!("cap-test-{}", uuid::Uuid::new_v4());
        set_workflow_report_token(&session_id, "correct-token".to_string());
        assert!(!verify_workflow_report_token(&session_id, "wrong-token"));
    }

    #[test]
    fn verify_workflow_report_token_rejects_unknown_session() {
        let session_id = format!("cap-test-{}", uuid::Uuid::new_v4());
        assert!(!verify_workflow_report_token(&session_id, "anything"));
    }

    #[test]
    fn set_workflow_report_token_replaces_prior_value_on_resume() {
        let session_id = format!("cap-test-{}", uuid::Uuid::new_v4());
        set_workflow_report_token(&session_id, "first-token".to_string());
        assert!(verify_workflow_report_token(&session_id, "first-token"));

        // Simulates a resume: a fresh call replaces the old token outright.
        set_workflow_report_token(&session_id, "second-token".to_string());
        assert!(!verify_workflow_report_token(&session_id, "first-token"));
        assert!(verify_workflow_report_token(&session_id, "second-token"));
    }

    #[test]
    fn clear_workflow_report_token_revokes_the_capability() {
        let session_id = format!("cap-test-{}", uuid::Uuid::new_v4());
        set_workflow_report_token(&session_id, "a-token".to_string());
        clear_workflow_report_token(&session_id);
        assert!(!verify_workflow_report_token(&session_id, "a-token"));
    }

    #[test]
    fn conditional_report_token_cleanup_does_not_revoke_a_replacement() {
        let session_id = format!("cap-test-{}", uuid::Uuid::new_v4());
        set_workflow_report_token(&session_id, "replacement-token".to_string());
        clear_workflow_report_token_if_matches(&session_id, "stale-token");
        assert!(verify_workflow_report_token(
            &session_id,
            "replacement-token"
        ));
        clear_workflow_report_token_if_matches(&session_id, "replacement-token");
        assert!(!verify_workflow_report_token(
            &session_id,
            "replacement-token"
        ));
    }

    #[test]
    fn record_report_attempt_allows_up_to_the_rate_limit_then_rejects() {
        let session_id = format!("cap-test-{}", uuid::Uuid::new_v4());
        set_workflow_report_token(&session_id, "a-token".to_string());

        for i in 0..WORKFLOW_REPORT_RATE_LIMIT {
            assert!(
                record_report_attempt(&session_id),
                "attempt {i} should be within the rate limit"
            );
        }
        assert!(
            !record_report_attempt(&session_id),
            "the attempt exceeding the rolling-window cap must be rejected"
        );
    }

    #[test]
    fn record_report_attempt_rejects_session_without_a_capability() {
        let session_id = format!("cap-test-{}", uuid::Uuid::new_v4());
        assert!(!record_report_attempt(&session_id));
    }

    #[test]
    #[cfg(windows)]
    fn resolve_windows_program_prefers_cmd_shim_over_bare_posix_script() {
        let dir = tempfile::tempdir().unwrap();
        // Mirror npm's global bin layout: a POSIX shell shim with no
        // extension alongside the Windows .cmd shim.
        std::fs::write(dir.path().join("codex"), "#!/bin/sh\n").unwrap();
        std::fs::write(dir.path().join("codex.cmd"), "@echo off\r\n").unwrap();

        let previous_path = std::env::var_os("PATH");
        std::env::set_var("PATH", dir.path());

        let resolved = resolve_windows_program("codex");

        if let Some(path) = previous_path {
            std::env::set_var("PATH", path);
        } else {
            std::env::remove_var("PATH");
        }

        assert_eq!(resolved, dir.path().join("codex.cmd").to_string_lossy());
    }

    #[test]
    #[cfg(windows)]
    fn resolve_windows_program_leaves_absolute_paths_untouched() {
        let resolved = resolve_windows_program("C:\\Windows\\System32\\cmd.exe");
        assert_eq!(resolved, "C:\\Windows\\System32\\cmd.exe");
    }

    #[test]
    fn opencode_reporter_script_posts_native_session_env() {
        let script = include_str!("../../scripts/report-opencode-session.sh");
        assert!(script.contains("OPENCODE_SESSION_ID"));
        assert!(script.contains("ORKWORKS_SESSION_ID"));
        assert!(script.contains("ORKWORKS_PORT"));
        assert!(script.contains("/sessions/$ORKWORKS_SESSION_ID/harness-session"));
        assert!(script.contains("\"source\":\"opencode_env\""));
    }

    #[test]
    fn opencode_reporter_script_bounds_curl_with_a_timeout() {
        let script = include_str!("../../scripts/report-opencode-session.sh");
        assert!(
            script.contains("--max-time"),
            "reporter must cap curl so a stuck orkworksd cannot hang the harness hook"
        );
    }

    #[test]
    fn terminal_env_filter_removes_launcher_debug_variables() {
        assert!(!should_forward_terminal_env(
            "ORKWORKS_CODEX_NATIVE_APPROVAL"
        ));
        assert!(!should_forward_terminal_env(
            "orkworks_codex_native_approval"
        ));
        assert!(!should_forward_terminal_env("NODE_OPTIONS"));
        assert!(!should_forward_terminal_env("VSCODE_INSPECTOR_OPTIONS"));
        assert!(!should_forward_terminal_env("VSCODE_PID"));
        assert!(!should_forward_terminal_env("ELECTRON_RUN_AS_NODE"));
        assert!(!should_forward_terminal_env(
            "ORKWORKS_CODEX_SESSION_REPORT_DIR"
        ));
        assert!(!should_forward_terminal_env(
            "ORKWORKS_PROMPT_HOOK_GENERATION"
        ));
    }

    #[test]
    fn terminal_env_filter_keeps_normal_shell_variables() {
        assert!(should_forward_terminal_env("PATH"));
        assert!(should_forward_terminal_env("HOME"));
        assert!(should_forward_terminal_env("SHELL"));
        assert!(should_forward_terminal_env("ANTHROPIC_API_KEY"));
    }

    #[test]
    fn terminal_message_dispatches_kill() {
        let msg = serde_json::json!({"type": "kill"});
        let action = dispatch_terminal_message(&msg);
        assert_eq!(action, TerminalAction::Kill);
    }

    #[test]
    fn terminal_message_dispatches_input() {
        let msg = serde_json::json!({"type": "input", "data": "hello"});
        let action = dispatch_terminal_message(&msg);
        assert_eq!(action, TerminalAction::Input("hello".into()));
    }

    #[test]
    fn terminal_message_dispatches_resize() {
        let msg = serde_json::json!({"type": "resize", "rows": 40, "cols": 120});
        let action = dispatch_terminal_message(&msg);
        assert_eq!(
            action,
            TerminalAction::Resize {
                rows: 40,
                cols: 120
            }
        );
    }

    #[test]
    fn terminal_message_ignores_zero_or_unrenderable_resize_dimensions() {
        for (rows, cols) in [(0, 80), (24, 0), (65536, 80), (24, 65536)] {
            assert!(matches!(
                dispatch_terminal_message(
                    &serde_json::json!({"type":"resize","rows":rows,"cols":cols})
                ),
                TerminalAction::Noop
            ));
        }
        assert!(matches!(
            dispatch_terminal_message(
                &serde_json::json!({"type":"resize","rows":65535,"cols":65535})
            ),
            TerminalAction::Resize {
                rows: 65535,
                cols: 65535
            }
        ));
    }

    #[test]
    fn terminal_message_dispatches_unknown_as_noop() {
        let msg = serde_json::json!({"type": "unknown"});
        let action = dispatch_terminal_message(&msg);
        assert_eq!(action, TerminalAction::Noop);
    }

    #[test]
    fn pending_action_queue_coalesces_consecutive_input() {
        let mut queue = PendingActionQueue::default();
        assert!(!queue.push(TerminalAction::Input("h".into())));
        assert!(!queue.push(TerminalAction::Input("i".into())));
        assert_eq!(queue.take_next(), Some(TerminalAction::Input("hi".into())));
        assert_eq!(queue.take_next(), None);
    }

    #[test]
    fn pending_action_queue_replaces_resize_with_latest() {
        let mut queue = PendingActionQueue::default();
        queue.push(TerminalAction::Resize { rows: 10, cols: 20 });
        queue.push(TerminalAction::Resize { rows: 30, cols: 40 });
        assert_eq!(
            queue.take_next(),
            Some(TerminalAction::Resize { rows: 30, cols: 40 })
        );
        assert_eq!(queue.take_next(), None);
    }

    #[test]
    fn pending_action_queue_drains_input_and_resize_before_kill_so_nothing_typed_is_lost() {
        let mut queue = PendingActionQueue::default();
        queue.push(TerminalAction::Input("x".into()));
        queue.push(TerminalAction::Resize { rows: 10, cols: 20 });
        queue.push(TerminalAction::Kill);
        assert_eq!(queue.take_next(), Some(TerminalAction::Input("x".into())));
        assert_eq!(
            queue.take_next(),
            Some(TerminalAction::Resize { rows: 10, cols: 20 })
        );
        assert_eq!(queue.take_next(), Some(TerminalAction::Kill));
        assert_eq!(queue.take_next(), None);
    }

    #[test]
    fn pending_action_queue_preserves_arrival_order_across_input_and_resize() {
        // A resize queued before input must still be applied before that input, since the
        // PTY writer applies RuntimeCommands in strict send order and a full-screen app can
        // misbehave if it receives keys/output at the wrong size.
        let mut queue = PendingActionQueue::default();
        queue.push(TerminalAction::Resize { rows: 10, cols: 20 });
        queue.push(TerminalAction::Input("x".into()));
        assert_eq!(
            queue.take_next(),
            Some(TerminalAction::Resize { rows: 10, cols: 20 })
        );
        assert_eq!(queue.take_next(), Some(TerminalAction::Input("x".into())));
        assert_eq!(queue.take_next(), None);
    }

    #[test]
    fn pending_action_queue_coalesces_only_consecutive_same_type_entries() {
        // Input -> Resize -> Input must stay in that order (three items), not merge the two
        // Input pushes together across the intervening Resize.
        let mut queue = PendingActionQueue::default();
        queue.push(TerminalAction::Input("a".into()));
        queue.push(TerminalAction::Resize { rows: 10, cols: 20 });
        queue.push(TerminalAction::Input("b".into()));
        assert_eq!(queue.take_next(), Some(TerminalAction::Input("a".into())));
        assert_eq!(
            queue.take_next(),
            Some(TerminalAction::Resize { rows: 10, cols: 20 })
        );
        assert_eq!(queue.take_next(), Some(TerminalAction::Input("b".into())));
        assert_eq!(queue.take_next(), None);
    }

    #[test]
    fn pending_action_queue_take_next_returns_none_when_empty() {
        let mut queue = PendingActionQueue::default();
        assert_eq!(queue.take_next(), None);
    }

    #[test]
    fn pending_action_queue_drops_input_past_cap_without_growing() {
        let mut queue = PendingActionQueue::default();
        let chunk = "x".repeat(QUEUED_INPUT_CAP_BYTES);
        assert!(!queue.push(TerminalAction::Input(chunk.clone())));
        assert!(queue.push(TerminalAction::Input("overflow".into())));
        assert_eq!(queue.take_next(), Some(TerminalAction::Input(chunk)));
    }

    #[test]
    fn mark_usage_limit_recheck_on_input_sets_origin_once() {
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: std::sync::Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: std::sync::Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: std::sync::Mutex::new(std::collections::HashMap::new()),
            workspace: std::sync::Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: std::sync::RwLock::new(std::collections::HashMap::new()),
                last_inference: std::sync::RwLock::new(std::collections::HashMap::new()),
                in_flight: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_hint: std::sync::RwLock::new(std::collections::HashMap::new()),
                label_pending: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_epochs: std::sync::RwLock::new(std::collections::HashMap::new()),
                input_buf: std::sync::RwLock::new(std::collections::HashMap::new()),
                reported_cwd: std::sync::RwLock::new(std::collections::HashMap::new()),
                diagnostics: std::sync::RwLock::new(std::collections::HashMap::new()),
                config: crate::peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: std::sync::atomic::AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let id = "codex-wrapper-latched".to_string();
        let mut output_buffer = crate::peon::RingBuffer::new(200);
        output_buffer.push("You've hit your usage limit".into());
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: crate::test_support::test_session_info(
                    id.clone(),
                    "Codex Wrapper",
                    "/tmp",
                    "running",
                    "now",
                ),
                kill_tx,
                output_buffer,
                scan_buf: "abc".into(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_ROWS,
                    crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS,
                ),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState {
                    at_usage_limit_latched: true,
                    capacity_check_pending: false,
                    output_lines_seen: 1,
                    scan_bytes_seen: 3,
                    resume_scan_origin: None,
                    pending_capacity_visible_once: false,
                    ..Default::default()
                },
                active_work_hook: false,
            },
        );
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .info
            .harness_id = Some("codex-wrapper".into());

        crate::session_application::SessionApplication::new(state.clone())
            .arm_usage_limit_recheck(&id);
        let first_origin = state
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .unwrap()
            .capacity
            .resume_scan_origin;
        assert_eq!(first_origin, Some((1, 3)));

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&id).unwrap();
            handle.output_buffer.push("more output".into());
            handle.scan_buf.push_str("def");
            handle.capacity.record_output(1, 3);
        }

        crate::session_application::SessionApplication::new(state.clone())
            .arm_usage_limit_recheck(&id);
        let second_origin = state
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .unwrap()
            .capacity
            .resume_scan_origin;
        assert_eq!(second_origin, first_origin);
    }

    #[tokio::test]
    async fn set_session_status_updates_registry() {
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: std::sync::Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: std::sync::Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: std::sync::Mutex::new(std::collections::HashMap::new()),
            workspace: std::sync::Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: std::sync::RwLock::new(std::collections::HashMap::new()),
                last_inference: std::sync::RwLock::new(std::collections::HashMap::new()),
                in_flight: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_hint: std::sync::RwLock::new(std::collections::HashMap::new()),
                label_pending: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_epochs: std::sync::RwLock::new(std::collections::HashMap::new()),
                input_buf: std::sync::RwLock::new(std::collections::HashMap::new()),
                reported_cwd: std::sync::RwLock::new(std::collections::HashMap::new()),
                diagnostics: std::sync::RwLock::new(std::collections::HashMap::new()),
                config: crate::peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: std::sync::atomic::AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let id = "test-2".to_string();
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: test_session_info(id.clone(), "Test", "/tmp", "creating", "now"),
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
                active_work_hook: false,
            },
        );

        set_session_status(&state, "test-2", "running").await;
        assert_eq!(
            state
                .sessions
                .lock()
                .unwrap()
                .get("test-2")
                .unwrap()
                .info
                .status,
            "running"
        );

        set_session_status(&state, "test-2", "ended").await;
        let ended = state
            .sessions
            .lock()
            .unwrap()
            .get("test-2")
            .unwrap()
            .info
            .clone();
        assert_eq!(ended.status, "running");
        assert_eq!(ended.lifecycle_phase, "ending");
    }

    #[tokio::test]
    async fn stale_generation_status_updates_leave_replacement_live_and_persisted_state_unchanged()
    {
        let session_id = "stale-status-generation";
        let (state, _dir) = prompted_session_state(session_id);
        let (old_generation, replacement_generation) = {
            let mut sessions = state.sessions.lock().unwrap();
            let mut replacement = sessions.remove(session_id).unwrap();
            let old_generation = replacement.runtime.run_generation();
            replacement.runtime =
                crate::runtime::session_runtime::SessionRuntime::detached(55, 155);
            let replacement_generation = replacement.runtime.run_generation();
            replacement.info.label = "Replacement Runtime".into();
            replacement.info.status = "running".into();
            replacement.info.lifecycle_phase = "active".into();
            replacement.info.lifecycle = "alive".into();
            replacement.info.attention = Some("working".into());
            replacement.info.observed_status = Some("working".into());
            sessions.insert(session_id.into(), replacement);
            (old_generation, replacement_generation)
        };
        assert_ne!(old_generation, replacement_generation);

        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            let mut replacement = ws.metadata.read_session(session_id).unwrap();
            replacement.label = "Replacement Runtime".into();
            replacement.status = "running".into();
            replacement.lifecycle_phase = "active".into();
            replacement.lifecycle = "alive".into();
            replacement.attention = Some("working".into());
            replacement.observed_status = Some("working".into());
            replacement.pending_terminal_status = None;
            ws.metadata.write_session(&replacement);
            ws.metadata.write_terminal_size(session_id, 155, 55);
        }

        assert!(
            !set_session_status_for_generation(&state, session_id, old_generation, "running",)
                .await
        );
        assert!(
            !set_session_status_for_generation(&state, session_id, old_generation, "ended",).await
        );

        let sessions = state.sessions.lock().unwrap();
        let replacement = &sessions[session_id];
        assert_eq!(replacement.runtime.run_generation(), replacement_generation);
        assert_eq!(replacement.info.label, "Replacement Runtime");
        assert_eq!(replacement.info.status, "running");
        assert_eq!(replacement.info.lifecycle_phase, "active");
        assert_eq!(replacement.info.lifecycle, "alive");
        assert_eq!(replacement.info.attention.as_deref(), Some("working"));
        assert_eq!(replacement.info.observed_status.as_deref(), Some("working"));
        drop(sessions);

        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        let persisted = ws.metadata.read_session(session_id).unwrap();
        assert_eq!(persisted.label, "Replacement Runtime");
        assert_eq!(persisted.status, "running");
        assert_eq!(persisted.lifecycle_phase, "active");
        assert_eq!(persisted.lifecycle, "alive");
        assert_eq!(persisted.attention.as_deref(), Some("working"));
        assert_eq!(persisted.observed_status.as_deref(), Some("working"));
        assert_eq!(persisted.pending_terminal_status, None);
        assert_eq!(ws.metadata.read_terminal_size(session_id), Some((155, 55)));
    }

    #[tokio::test]
    async fn set_session_status_persists_terminal_size_on_terminal_transition() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let id = "sized-session".to_string();

        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&test_session_metadata(
                &id,
                "Sized",
                dir.path().display().to_string(),
                "running",
                "t0",
                "t0",
            ));
        }

        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: test_session_info(id.clone(), "Sized", "/tmp", "running", "t0"),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(40, 120),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        set_session_status(&state, &id, "ended").await;

        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        assert_eq!(ws.metadata.read_terminal_size(&id), Some((120, 40)));
    }

    fn terminal_size_regression_state(
        id: &str,
        recorded: Option<(u16, u16)>,
    ) -> (Arc<AppState>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let state = test_app_state_with_workspace(dir.path());
        let mut meta = test_session_metadata(
            id,
            "Sized regression",
            dir.path().display().to_string(),
            "running",
            "2026-01-01T00:00:00Z",
            "2026-01-01T00:00:00Z",
        );
        meta.lifecycle_phase = "active".into();
        meta.lifecycle = "alive".into();
        {
            let workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_ref().unwrap();
            ws.metadata.write_session(&meta);
            if let Some((cols, rows)) = recorded {
                ws.metadata.write_terminal_size(id, cols, rows);
            }
        }
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.into(),
            crate::SessionHandle {
                info: test_session_info(
                    id,
                    "Sized regression",
                    dir.path().display().to_string(),
                    "running",
                    "2026-01-01T00:00:00Z",
                ),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: crate::runtime::session_runtime::SessionRuntime::detached(40, 120),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        (state, dir)
    }

    fn assert_recorded_terminal_size(state: &AppState, id: &str, expected: Option<(u16, u16)>) {
        let workspace = state.workspace.lock().unwrap();
        let ws = workspace.as_ref().unwrap();
        assert_eq!(ws.metadata.read_terminal_size(id), expected);
        if expected.is_none() {
            assert!(!ws
                .metadata
                .root_path()
                .join("events")
                .join(format!("{id}.terminal-size"))
                .exists());
        }
    }

    #[tokio::test]
    async fn nonterminal_status_transitions_preserve_terminal_size() {
        for recorded in [None, Some((150, 50))] {
            let id = "nonterminal-size-regression";
            let (state, _dir) = terminal_size_regression_state(id, recorded);
            let generation = state.sessions.lock().unwrap()[id].runtime.run_generation();
            for status in ["creating", "running"] {
                assert!(set_session_status_for_generation(&state, id, generation, status).await);
                assert_eq!(state.sessions.lock().unwrap()[id].info.status, status);
                assert_recorded_terminal_size(&state, id, recorded);
            }
        }
    }

    #[test]
    fn persist_terminal_size_without_live_handle_preserves_unknown_or_recorded_grid() {
        for recorded in [None, Some((150, 50))] {
            let id = "missing-handle-size-regression";
            let (state, _dir) = terminal_size_regression_state(id, recorded);
            state.sessions.lock().unwrap().remove(id).unwrap();
            let application = crate::session_application::SessionApplication::new(state.clone());
            for authoritative in [false, true] {
                assert_eq!(
                    application.persist_terminal_size_with_snapshot(id, authoritative),
                    None,
                );
                assert_recorded_terminal_size(&state, id, recorded);
            }
        }
    }

    #[tokio::test]
    async fn terminal_status_without_live_handle_preserves_terminal_size() {
        for recorded in [None, Some((150, 50))] {
            let id = "metadata-only-size-regression";
            let (state, _dir) = terminal_size_regression_state(id, recorded);
            state.sessions.lock().unwrap().remove(id).unwrap();
            assert!(set_session_status(&state, id, "ended").await);
            assert!(state.sessions.lock().unwrap().is_empty());
            assert_recorded_terminal_size(&state, id, recorded);
        }
    }

    #[tokio::test]
    async fn repeated_finalized_status_preserves_terminal_size() {
        let id = "finalized-size-regression";
        let (state, _dir) = terminal_size_regression_state(id, None);
        let generation = state.sessions.lock().unwrap()[id].runtime.run_generation();
        assert!(set_session_status_for_generation(&state, id, generation, "ended").await);
        assert!(
            crate::session_application::SessionApplication::new(state.clone())
                .complete_session_ending(
                    id,
                    generation,
                    metadata::ObservedStatusSnapshotMetadata {
                        attention_origin: None,
                        value: Some("done".into()),
                        source: "peon".into(),
                        confidence: Some(1.0),
                        observed_at: Some("2026-01-01T00:00:01Z".into()),
                    },
                    "ended",
                )
        );
        assert_eq!(
            state.sessions.lock().unwrap()[id].info.lifecycle_phase,
            "ended"
        );
        assert_recorded_terminal_size(&state, id, Some((120, 40)));
        // A resample would now be observable. Rejected terminal signals must
        // retain the finalized grid rather than read this cached value again.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let runtime = &mut sessions.get_mut(id).unwrap().runtime;
            runtime.last_cols = 210;
            runtime.last_rows = 55;
        }
        for status in ["ended", "killed", "error"] {
            assert!(!set_session_status_for_generation(&state, id, generation, status).await);
            assert_recorded_terminal_size(&state, id, Some((120, 40)));
        }
    }

    #[test]
    fn new_runtime_can_record_terminal_size_after_explicit_clear() {
        let id = "fresh-runtime-size-regression";
        let (state, _dir) = terminal_size_regression_state(id, Some((120, 40)));
        let previous = state.sessions.lock().unwrap()[id].runtime.run_generation();
        {
            let workspace = state.workspace.lock().unwrap();
            workspace.as_ref().unwrap().metadata.clear_terminal_size(id);
        }
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.runtime = crate::runtime::session_runtime::SessionRuntime::detached(55, 155);
            assert_ne!(handle.runtime.run_generation(), previous);
        }
        assert_eq!(
            crate::session_application::SessionApplication::new(state.clone())
                .persist_terminal_size_with_snapshot(id, false),
            Some((155, 55)),
        );
        assert_recorded_terminal_size(&state, id, Some((155, 55)));
    }

    #[tokio::test]
    async fn set_session_status_seeds_peon_last_output_when_session_enters_running() {
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: std::sync::Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: std::sync::Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: std::sync::Mutex::new(std::collections::HashMap::new()),
            workspace: std::sync::Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: std::sync::RwLock::new(std::collections::HashMap::new()),
                last_inference: std::sync::RwLock::new(std::collections::HashMap::new()),
                in_flight: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_hint: std::sync::RwLock::new(std::collections::HashMap::new()),
                label_pending: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_epochs: std::sync::RwLock::new(std::collections::HashMap::new()),
                input_buf: std::sync::RwLock::new(std::collections::HashMap::new()),
                reported_cwd: std::sync::RwLock::new(std::collections::HashMap::new()),
                diagnostics: std::sync::RwLock::new(std::collections::HashMap::new()),
                config: crate::peon::PeonConfig {
                    enabled: true,
                    ..crate::peon::PeonConfig::from_env()
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: std::sync::atomic::AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let id = "running-seed-test".to_string();
        let mut info = test_session_info(id.clone(), "Test", "/tmp", "creating", "now");
        info.lifecycle_phase = "creating".into();
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info,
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
                active_work_hook: false,
            },
        );

        assert!(state.peon.last_output.read().unwrap().get(&id).is_none());

        set_session_status(&state, &id, "running").await;

        assert!(
            state.peon.last_output.read().unwrap().get(&id).is_some(),
            "entering running should seed peon idle timing"
        );
    }

    #[tokio::test]
    async fn set_session_status_running_does_not_reset_existing_peon_last_output() {
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: std::sync::Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: std::sync::Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: std::sync::Mutex::new(std::collections::HashMap::new()),
            workspace: std::sync::Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: std::sync::RwLock::new(std::collections::HashMap::new()),
                last_inference: std::sync::RwLock::new(std::collections::HashMap::new()),
                in_flight: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_hint: std::sync::RwLock::new(std::collections::HashMap::new()),
                label_pending: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_epochs: std::sync::RwLock::new(std::collections::HashMap::new()),
                input_buf: std::sync::RwLock::new(std::collections::HashMap::new()),
                reported_cwd: std::sync::RwLock::new(std::collections::HashMap::new()),
                diagnostics: std::sync::RwLock::new(std::collections::HashMap::new()),
                config: crate::peon::PeonConfig {
                    enabled: true,
                    ..crate::peon::PeonConfig::from_env()
                },
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: std::sync::atomic::AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let id = "running-seed-idempotent-test".to_string();
        let mut info = test_session_info(id.clone(), "Test", "/tmp", "running", "now");
        info.lifecycle_phase = "active".into();
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info,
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
                active_work_hook: false,
            },
        );

        let seeded_at = tokio::time::Instant::now() - std::time::Duration::from_secs(3);
        state
            .peon
            .last_output
            .write()
            .unwrap()
            .insert(id.clone(), seeded_at);

        set_session_status(&state, &id, "running").await;

        let actual = *state.peon.last_output.read().unwrap().get(&id).unwrap();
        assert_eq!(actual, seeded_at);
    }

    #[tokio::test]
    async fn terminal_status_exit_paths_should_transition_through_ending_lifecycle() {
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: std::sync::Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: std::sync::Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: std::sync::Mutex::new(std::collections::HashMap::new()),
            workspace: std::sync::Mutex::new(None),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: std::sync::RwLock::new(std::collections::HashMap::new()),
                last_inference: std::sync::RwLock::new(std::collections::HashMap::new()),
                in_flight: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_hint: std::sync::RwLock::new(std::collections::HashMap::new()),
                label_pending: std::sync::RwLock::new(std::collections::HashSet::new()),
                label_epochs: std::sync::RwLock::new(std::collections::HashMap::new()),
                input_buf: std::sync::RwLock::new(std::collections::HashMap::new()),
                reported_cwd: std::sync::RwLock::new(std::collections::HashMap::new()),
                diagnostics: std::sync::RwLock::new(std::collections::HashMap::new()),
                config: crate::peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: std::sync::atomic::AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let id = "test-ending".to_string();
        let mut info = test_session_info(id.clone(), "Test", "/tmp", "running", "now");
        info.lifecycle_phase = "active".into();
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info,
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
                active_work_hook: false,
            },
        );

        set_session_status(&state, "test-ending", "ended").await;
        let session = state
            .sessions
            .lock()
            .unwrap()
            .get("test-ending")
            .unwrap()
            .info
            .clone();
        assert_eq!(session.status, "running");
        assert_eq!(session.lifecycle_phase, "ending");
    }

    #[tokio::test]
    async fn repeated_terminal_status_is_a_noop_and_preserves_the_ending_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: crate::peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        let session_id = "ending-idempotent".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut info = test_session_info(
            session_id.clone(),
            "Test",
            dir.path().display().to_string(),
            "running",
            "now",
        );
        info.lifecycle_phase = "active".into();
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            crate::SessionHandle {
                info,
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
                active_work_hook: false,
            },
        );

        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&metadata::SessionMetadata {
                worktree_binding: None,
                provenance: Default::default(),
                id: session_id.clone(),
                label: "Test".into(),
                label_source: metadata::LabelSource::Legacy,
                label_from_initial_prompt: false,
                label_context_refined: false,
                workspace: dir.path().display().to_string(),
                task: "".into(),
                harness: "".into(),
                model: "".into(),
                cwd: dir.path().display().to_string(),
                status: "running".into(),
                work_phase: "unknown".into(),
                lifecycle_phase: "active".into(),
                lifecycle: "alive".into(),
                attention: None,
                plan_path: None,
                connectivity: "online".into(),
                terminal_outcome: None,
                startup_failure: None,
                pending_terminal_status: None,
                observed_status: Some("blocked".into()),
                ending_observed_status_snapshot: None,
                final_observed_status_snapshot: None,
                summary: None,
                next_action: None,
                needs_user_input: None,
                detected_question: None,
                suggested_options: None,
                blocker_description: None,
                failed_command: None,
                failed_test: None,
                capacity_hints: None,
                peon_last_inference: None,
                provider_id: None,
                provider_label: None,
                provider_model: None,
                provider_state: None,
                created_at: "now".into(),
                last_activity: "now".into(),
                last_output_at: None,
                metadata_source: "peon".into(),
                metadata_confidence: 0.8,
                repo_root: None,
                branch: None,
                dirty: None,
                changed_files: None,
                is_worktree: None,
                resume: None,
                resume_options: vec![],
                harness_session_id_source: None,
                harness_session_id_confidence: None,
                harness_session_id_captured_at: None,
                resumed_from: None,
                continuation_lineage: None,
                last_user_input: None,
            });
        }

        // First exit path wins and captures the observed status.
        assert!(set_session_status(&state, &session_id, "killed").await);
        // A racing exit path (e.g. the kill-signal branch) must not re-snapshot.
        assert!(!set_session_status(&state, &session_id, "killed").await);

        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        let meta = ws.metadata.read_session(&session_id).unwrap();
        assert_eq!(meta.lifecycle_phase, "ending");
        assert_eq!(meta.pending_terminal_status.as_deref(), Some("killed"));
        assert_eq!(
            meta.ending_observed_status_snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.value.as_deref()),
            Some("blocked")
        );
    }

    #[test]
    fn complete_session_ending_sets_terminal_status_and_clears_pending_state() {
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config: crate::peon::PeonConfig::from_env(),
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new(),
        });

        let session_id = "ending-complete".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut info = test_session_info(
            session_id.clone(),
            "Test",
            dir.path().display().to_string(),
            "running",
            "now",
        );
        info.lifecycle_phase = "ending".into();
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            crate::SessionHandle {
                info,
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
                active_work_hook: false,
            },
        );

        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&metadata::SessionMetadata {
                worktree_binding: None,
                provenance: Default::default(),
                id: session_id.clone(),
                label: "Test".into(),
                label_source: metadata::LabelSource::Legacy,
                label_from_initial_prompt: false,
                label_context_refined: false,
                workspace: dir.path().display().to_string(),
                task: "".into(),
                harness: "".into(),
                model: "".into(),
                cwd: dir.path().display().to_string(),
                status: "running".into(),
                work_phase: "unknown".into(),
                lifecycle_phase: "ending".into(),
                lifecycle: "stopping".into(),
                attention: None,
                plan_path: None,
                connectivity: "online".into(),
                terminal_outcome: None,
                startup_failure: None,
                pending_terminal_status: Some("killed".into()),
                observed_status: None,
                ending_observed_status_snapshot: Some(metadata::ObservedStatusSnapshotMetadata {
                    attention_origin: None,
                    value: Some("blocked".into()),
                    source: "peon".into(),
                    confidence: Some(0.6),
                    observed_at: Some("before".into()),
                }),
                final_observed_status_snapshot: None,
                summary: None,
                next_action: None,
                needs_user_input: None,
                detected_question: None,
                suggested_options: None,
                blocker_description: None,
                failed_command: None,
                failed_test: None,
                capacity_hints: None,
                peon_last_inference: None,
                provider_id: None,
                provider_label: None,
                provider_model: None,
                provider_state: None,
                created_at: "now".into(),
                last_activity: "now".into(),
                last_output_at: None,
                metadata_source: "process".into(),
                metadata_confidence: 1.0,
                repo_root: None,
                branch: None,
                dirty: None,
                changed_files: None,
                is_worktree: None,
                resume: None,
                resume_options: vec![],
                harness_session_id_source: None,
                harness_session_id_confidence: None,
                harness_session_id_captured_at: None,
                resumed_from: None,
                continuation_lineage: None,
                last_user_input: None,
            });
        }

        let generation = state.sessions.lock().unwrap()[&session_id]
            .runtime
            .run_generation();
        crate::session_application::SessionApplication::new(state.clone()).complete_session_ending(
            &session_id,
            generation,
            metadata::ObservedStatusSnapshotMetadata {
                attention_origin: None,
                value: Some("done".into()),
                source: "peon".into(),
                confidence: Some(0.91),
                observed_at: Some("after".into()),
            },
            "killed",
        );

        let session = state
            .sessions
            .lock()
            .unwrap()
            .get(&session_id)
            .unwrap()
            .info
            .clone();
        assert_eq!(session.status, "killed");
        assert_eq!(session.lifecycle_phase, "ended");
        assert_eq!(session.terminal_outcome.as_deref(), Some("killed"));
        assert_eq!(session.final_observed_status.as_deref(), Some("done"));

        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        let meta = ws.metadata.read_session(&session_id).unwrap();
        assert_eq!(meta.status, "killed");
        assert_eq!(meta.lifecycle_phase, "ended");
        assert_eq!(meta.pending_terminal_status, None);
        assert_eq!(meta.ending_observed_status_snapshot, None);
        assert_eq!(
            meta.final_observed_status_snapshot
                .unwrap()
                .value
                .as_deref(),
            Some("done")
        );
    }

    #[tokio::test]
    async fn finalize_session_ending_times_out_to_fallback_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let mut config = crate::peon::PeonConfig::from_env();
        config.final_scan_timeout_secs = 0;

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config,
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: None,
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".to_string(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode")
                    .sleep_ms(50)
                    .stdout(r#"{"observedStatus":"done","confidence":0.9}"#)],
            ),
        });

        let session_id = "ending-timeout".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut info = test_session_info(
            session_id.clone(),
            "Test",
            dir.path().display().to_string(),
            "running",
            "now",
        );
        info.lifecycle_phase = "ending".into();
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            crate::SessionHandle {
                info,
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
                active_work_hook: false,
            },
        );
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(&session_id)
            .unwrap()
            .output_buffer
            .push("final line".into());
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(&session_id)
            .unwrap()
            .resume_in_progress = true;

        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&metadata::SessionMetadata {
                worktree_binding: None,
                provenance: Default::default(),
                id: session_id.clone(),
                label: "Test".into(),
                label_source: metadata::LabelSource::Legacy,
                label_from_initial_prompt: false,
                label_context_refined: false,
                workspace: dir.path().display().to_string(),
                task: "".into(),
                harness: "".into(),
                model: "".into(),
                cwd: dir.path().display().to_string(),
                status: "running".into(),
                work_phase: "unknown".into(),
                lifecycle_phase: "ending".into(),
                lifecycle: "stopping".into(),
                attention: None,
                plan_path: None,
                connectivity: "online".into(),
                terminal_outcome: None,
                startup_failure: None,
                pending_terminal_status: Some("ended".into()),
                observed_status: None,
                ending_observed_status_snapshot: Some(metadata::ObservedStatusSnapshotMetadata {
                    attention_origin: None,
                    value: Some("blocked".into()),
                    source: "peon".into(),
                    confidence: Some(0.75),
                    observed_at: Some("before".into()),
                }),
                final_observed_status_snapshot: None,
                summary: None,
                next_action: None,
                needs_user_input: None,
                detected_question: None,
                suggested_options: None,
                blocker_description: None,
                failed_command: None,
                failed_test: None,
                capacity_hints: None,
                peon_last_inference: None,
                provider_id: None,
                provider_label: None,
                provider_model: None,
                provider_state: None,
                created_at: "now".into(),
                last_activity: "now".into(),
                last_output_at: None,
                metadata_source: "process".into(),
                metadata_confidence: 1.0,
                repo_root: None,
                branch: None,
                dirty: None,
                changed_files: None,
                is_worktree: None,
                resume: None,
                resume_options: vec![],
                harness_session_id_source: None,
                harness_session_id_confidence: None,
                harness_session_id_captured_at: None,
                resumed_from: None,
                continuation_lineage: None,
                last_user_input: None,
            });
        }

        let generation = state.sessions.lock().unwrap()[&session_id]
            .runtime
            .run_generation();
        assert!(state.sessions.lock().unwrap()[&session_id].resume_in_progress);
        finalize_session_ending(
            state.clone(),
            session_id.clone(),
            generation,
            "ended".to_string(),
        )
        .await;
        assert!(!state.sessions.lock().unwrap()[&session_id].resume_in_progress);

        let session = state
            .sessions
            .lock()
            .unwrap()
            .get(&session_id)
            .unwrap()
            .info
            .clone();
        assert_eq!(session.status, "ended");
        assert_eq!(session.lifecycle_phase, "ended");
        assert_eq!(session.final_observed_status.as_deref(), Some("blocked"));

        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        let meta = ws.metadata.read_session(&session_id).unwrap();
        let snapshot = meta.final_observed_status_snapshot.unwrap();
        assert_eq!(meta.status, "ended");
        assert_eq!(snapshot.value.as_deref(), Some("blocked"));
        assert_eq!(snapshot.source, "peon");
    }

    #[tokio::test]
    async fn finalize_session_ending_rejoins_hard_wrapped_lines_before_grounding_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let orkworks = dir.path().join(".orkworks");
        std::fs::create_dir_all(orkworks.join("sessions")).unwrap();
        std::fs::create_dir_all(orkworks.join("events")).unwrap();

        let config = crate::peon::PeonConfig::from_env();

        // A logical line long enough that Claude Code would hard-wrap it at
        // an 80-column terminal (the default session width below).
        let logical_line =
            "- `ad33be8` design generic harness capability system: docs/agents/decisions/design.md";
        let cols = crate::runtime::session_runtime::DEFAULT_TERMINAL_COLS as usize;
        let mut wrapped = Vec::new();
        let mut rest = logical_line;
        while rest.chars().count() > cols {
            let split_at = rest
                .char_indices()
                .nth(cols)
                .map(|(i, _)| i)
                .unwrap_or(rest.len());
            wrapped.push(rest[..split_at].to_string());
            rest = &rest[split_at..];
        }
        wrapped.push(rest.to_string());
        assert!(
            wrapped.len() > 1,
            "fixture must actually wrap for this test to be meaningful"
        );

        let stdout = format!(
            r#"{{"observedStatus":"done","confidence":0.9,"workflowObservations":[{{"kind":"obstacle","description":"Found a stale commit","evidence":{},"reportedImpact":"medium","confidence":0.7}}]}}"#,
            serde_json::to_string(logical_line).unwrap()
        );

        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(crate::WorkspaceState {
                adopted_identity: None,
                evaluation_revocation: None,
                path: dir.path().to_path_buf(),
                metadata: metadata::MetadataStore::new(&orkworks),
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(orkworks.clone())
                        .expect("open workflow observation store"),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    orkworks.clone(),
                )
                .expect("open recommendation store"),
                lease: None,
            })),
            peon: crate::PeonState {
                evaluation_capture: Default::default(),
                last_output: RwLock::new(HashMap::new()),
                last_inference: RwLock::new(HashMap::new()),
                in_flight: RwLock::new(HashSet::new()),
                label_hint: RwLock::new(HashMap::new()),
                label_pending: RwLock::new(HashSet::new()),
                label_epochs: RwLock::new(HashMap::new()),
                input_buf: RwLock::new(HashMap::new()),
                reported_cwd: RwLock::new(HashMap::new()),
                diagnostics: RwLock::new(HashMap::new()),
                config,
            },
            harness_catalog: crate::test_support::test_harness_components().0,
            harness_store: crate::test_support::test_harness_components().1,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            retention_config: tokio::sync::RwLock::new(crate::RetentionConfig::default()),
            brain_analysis: crate::taskmaster::brain_analysis::BrainAnalysisManager::new(),
            bound_port: AtomicU16::new(0),
            providers: providers::ProviderManager::for_tests(
                providers::ProviderSettingsPayload {
                    version: 1,
                    revision: 1,
                    peon_model: None,
                    peon_selection: Some(providers::PeonSelection {
                        provider: "opencode".into(),
                        model: "fake-model".into(),
                        reasoning_effort: None,
                        ollama_base_url: None,
                    }),
                    ollama_base_url: providers::default_ollama_base_url(),
                    providers: vec![providers::ProviderSettingsEntry {
                        id: "opencode".to_string(),
                        enabled: true,
                        fallback_order: 0,
                        model: None,
                        default_state: providers::ProviderCapacityState::Healthy,
                        override_state: None,
                    }],
                },
                vec![providers::FakeProvider::new("opencode").stdout(&stdout)],
            ),
        });

        let session_id = "ending-wrapped-evidence".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut info = test_session_info(
            session_id.clone(),
            "Test",
            dir.path().display().to_string(),
            "running",
            "now",
        );
        info.lifecycle_phase = "ending".into();
        state.sessions.lock().unwrap().insert(
            session_id.clone(),
            crate::SessionHandle {
                info,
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
                active_work_hook: false,
            },
        );
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&session_id).unwrap();
            for line in &wrapped {
                handle.output_buffer.push(line.clone());
            }
        }

        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_session(&metadata::SessionMetadata {
                worktree_binding: None,
                provenance: Default::default(),
                id: session_id.clone(),
                label: "Test".into(),
                label_from_initial_prompt: false,
                label_context_refined: false,
                label_source: metadata::LabelSource::Legacy,
                workspace: dir.path().display().to_string(),
                task: "".into(),
                harness: "".into(),
                model: "".into(),
                cwd: dir.path().display().to_string(),
                status: "running".into(),
                work_phase: "unknown".into(),
                lifecycle_phase: "ending".into(),
                lifecycle: "stopping".into(),
                attention: None,
                plan_path: None,
                connectivity: "online".into(),
                terminal_outcome: None,
                startup_failure: None,
                pending_terminal_status: Some("ended".into()),
                observed_status: None,
                ending_observed_status_snapshot: None,
                final_observed_status_snapshot: None,
                summary: None,
                next_action: None,
                needs_user_input: None,
                detected_question: None,
                suggested_options: None,
                blocker_description: None,
                failed_command: None,
                failed_test: None,
                capacity_hints: None,
                peon_last_inference: None,
                provider_id: None,
                provider_label: None,
                provider_model: None,
                provider_state: None,
                created_at: "now".into(),
                last_activity: "now".into(),
                last_output_at: None,
                metadata_source: "process".into(),
                metadata_confidence: 1.0,
                repo_root: None,
                branch: None,
                dirty: None,
                changed_files: None,
                is_worktree: None,
                resume: None,
                resume_options: vec![],
                harness_session_id_source: None,
                harness_session_id_confidence: None,
                harness_session_id_captured_at: None,
                resumed_from: None,
                continuation_lineage: None,
                last_user_input: None,
            });
        }

        let generation = state.sessions.lock().unwrap()[&session_id]
            .runtime
            .run_generation();
        finalize_session_ending(
            state.clone(),
            session_id.clone(),
            generation,
            "ended".to_string(),
        )
        .await;

        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        let observations = ws.workflow_observations.workspace_observations().unwrap();
        assert_eq!(
            observations.len(),
            1,
            "final-scan observation citing a hard-wrapped logical line must survive evidence grounding"
        );
        assert_eq!(observations[0].evidence, logical_line);
    }

    #[test]
    fn collect_input_line_returns_none_until_newline() {
        let mut buf = String::new();
        assert!(collect_input_line(&mut buf, "hel").0.is_none());
        assert!(collect_input_line(&mut buf, "lo").0.is_none());
        let (line, completed) = collect_input_line(&mut buf, "\r\n");
        assert_eq!(line.as_deref(), Some("hello"));
        assert!(completed);
        assert!(buf.is_empty());
    }

    #[test]
    fn collect_input_line_strips_trailing_whitespace() {
        let mut buf = String::new();
        assert_eq!(
            collect_input_line(&mut buf, "cargo build  \n").0.as_deref(),
            Some("cargo build")
        );
    }

    #[test]
    fn collect_input_line_empty_line_is_none() {
        let mut buf = String::new();
        let (line, completed) = collect_input_line(&mut buf, "\n");
        assert!(line.is_none());
        assert!(completed);
    }

    #[test]
    fn collect_input_line_treats_pasted_newlines_as_literal_not_a_submit() {
        // Pasted multi-line content with no trailing real Enter must not be
        // mistaken for a submitted line, and must not fragment the buffer —
        // the full pasted text (embedded newlines included) stays intact for
        // the next frame.
        let mut buf = String::new();
        let (line, completed) =
            collect_input_line(&mut buf, "\x1b[200~line one\nline two\nline three\x1b[201~");
        assert!(line.is_none());
        assert!(!completed);
        assert_eq!(buf, "line one\nline two\nline three");
    }

    #[test]
    fn collect_input_line_completes_a_line_after_a_paste_followed_by_enter() {
        // The same frame classifier answers "is there a submitted line" and
        // "what's the outside-paste text" consistently: a paste followed by
        // a real Enter completes one line containing the full pasted text.
        let mut buf = String::new();
        let (line, completed) =
            collect_input_line(&mut buf, "\x1b[200~line one\nline two\x1b[201~\r");
        assert_eq!(line.as_deref(), Some("line one\nline two"));
        assert!(completed);
        assert!(buf.is_empty());
    }

    #[test]
    fn prompt_authority_binds_one_native_id_per_launch_and_revocation_is_final() {
        use crate::runtime::prompt_authority::{BindResult, PromptAuthorityRegistry};

        let registry = PromptAuthorityRegistry::default();
        registry.issue("session-123", "claude-code", "generation-a");

        assert_eq!(
            registry.register_native_id(
                "session-123",
                "claude-code",
                "generation-a",
                "native-1",
                false,
                None,
            ),
            BindResult::Bound
        );
        assert_eq!(
            registry.register_native_id(
                "session-123",
                "claude-code",
                "generation-a",
                "native-1",
                false,
                None,
            ),
            BindResult::Unchanged
        );
        assert_eq!(
            registry.register_native_id(
                "session-123",
                "claude-code",
                "generation-a",
                "native-2",
                false,
                None,
            ),
            BindResult::Rejected
        );

        registry.revoke("session-123", "generation-a");
        assert_eq!(
            registry.register_native_id(
                "session-123",
                "claude-code",
                "generation-a",
                "native-1",
                false,
                None,
            ),
            BindResult::Rejected
        );
    }

    #[test]
    fn resumed_prompt_authority_is_bound_to_the_saved_native_id() {
        use crate::runtime::prompt_authority::{BindResult, PromptAuthorityRegistry};

        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id(
            "resumed-prompt",
            "copilot",
            "generation-resume",
            Some("saved-native-id"),
        );
        assert_eq!(
            registry.register_native_id(
                "resumed-prompt",
                "copilot",
                "generation-resume",
                "saved-native-id",
                false,
                None,
            ),
            BindResult::Unchanged
        );
        assert_eq!(
            registry.register_native_id(
                "resumed-prompt",
                "copilot",
                "generation-resume",
                "unexpected-native-id",
                false,
                None,
            ),
            BindResult::Rejected
        );
    }

    #[test]
    fn prompt_authority_holds_replacement_identity_until_reset_write_acknowledgement() {
        use crate::runtime::prompt_authority::{BindResult, PromptAuthorityRegistry};

        let registry = PromptAuthorityRegistry::default();
        registry.issue("prompt-reset", "claude-code", "generation-r");
        assert_eq!(
            registry.register_native_id(
                "prompt-reset",
                "claude-code",
                "generation-r",
                "native-before",
                false,
                None,
            ),
            BindResult::Bound
        );
        assert!(registry.reserve_reset("prompt-reset", "claude-code", "/clear"));
        assert_eq!(
            registry.register_native_id(
                "prompt-reset",
                "claude-code",
                "generation-r",
                "native-after",
                true,
                None,
            ),
            BindResult::Held
        );
        assert_eq!(
            registry.register_native_id(
                "prompt-reset",
                "claude-code",
                "generation-r",
                "native-after",
                false,
                None,
            ),
            BindResult::Held
        );
        assert!(registry.queue_prompt_wait(
            "prompt-reset",
            "claude-code",
            "generation-r",
            "native-after",
            "permission_prompt",
            None,
            1,
            0,
            None,
        ));
        assert!(!registry.native_id_matches(
            "prompt-reset",
            "claude-code",
            "generation-r",
            "native-before",
        ));
        assert_eq!(
            registry
                .acknowledge_reset("prompt-reset")
                .expect("reset acknowledged")
                .as_deref(),
            Some("native-after")
        );
        let commit = registry.complete_reset("prompt-reset").unwrap();
        assert_eq!(commit.native_session_id.as_deref(), Some("native-after"));
        assert_eq!(
            commit.queued_prompt_wait.map(|wait| wait.notification_type),
            Some("permission_prompt".into())
        );
        assert!(registry.native_id_matches(
            "prompt-reset",
            "claude-code",
            "generation-r",
            "native-after",
        ));
        assert_eq!(registry.epoch("prompt-reset"), Some(1));
    }

    #[test]
    fn copilot_reset_rebind_requires_an_event_timestamp_after_reservation() {
        use crate::runtime::prompt_authority::{BindResult, PromptAuthorityRegistry};

        let registry = PromptAuthorityRegistry::default();
        registry.issue("copilot-reset", "copilot", "generation-c");
        assert_eq!(
            registry.register_native_id(
                "copilot-reset",
                "copilot",
                "generation-c",
                "native-before",
                false,
                None,
            ),
            BindResult::Bound
        );
        assert!(registry.reserve_reset("copilot-reset", "copilot", "/new"));
        let old_timestamp = chrono::Utc::now() - chrono::Duration::seconds(5);
        assert_eq!(
            registry.register_native_id(
                "copilot-reset",
                "copilot",
                "generation-c",
                "native-stale",
                true,
                Some(old_timestamp),
            ),
            BindResult::Rejected
        );
        let fresh_timestamp = chrono::Utc::now() + chrono::Duration::seconds(1);
        assert_eq!(
            registry.register_native_id(
                "copilot-reset",
                "copilot",
                "generation-c",
                "native-after",
                true,
                Some(fresh_timestamp),
            ),
            BindResult::Held
        );
        let latest_prompt = fresh_timestamp + chrono::Duration::seconds(2);
        assert!(registry.queue_prompt_wait(
            "copilot-reset",
            "copilot",
            "generation-c",
            "native-after",
            "permission_prompt",
            Some(latest_prompt),
            1,
            0,
            Some("/cwd/latest"),
        ));
        assert!(registry.queue_prompt_wait(
            "copilot-reset",
            "copilot",
            "generation-c",
            "native-after",
            "elicitation_dialog",
            Some(latest_prompt),
            2,
            0,
            Some("/cwd/equal-later"),
        ));
        assert!(!registry.queue_prompt_wait(
            "copilot-reset",
            "copilot",
            "generation-c",
            "native-after",
            "permission_prompt",
            Some(fresh_timestamp + chrono::Duration::seconds(1)),
            3,
            0,
            Some("/cwd/stale"),
        ));
        assert_eq!(
            registry
                .acknowledge_reset("copilot-reset")
                .expect("reset acknowledged")
                .as_deref(),
            Some("native-after")
        );
        let commit = registry.complete_reset("copilot-reset").unwrap();
        assert_eq!(commit.native_session_id.as_deref(), Some("native-after"));
        let queued = commit.queued_prompt_wait.unwrap();
        assert_eq!(queued.observed_at, Some(latest_prompt));
        assert_eq!(queued.notification_type, "elicitation_dialog");
        assert_eq!(queued.receipt_sequence, 2);
        assert_eq!(queued.cwd.as_deref(), Some("/cwd/equal-later"));
    }

    #[tokio::test]
    async fn accepted_reset_delivery_does_not_supersede_its_queued_prompt() {
        let id = "reset-delivery-queued-prompt";
        let (state, _dir) = prompted_session_state(id);
        set_harness(&state, id, "copilot");
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            let mut metadata = store.read_session(id).unwrap();
            metadata.harness = "copilot".into();
            metadata.metadata_source = "peon".into();
            metadata.resume = Some(crate::harness::ResumeMemory {
                state: crate::harness::ResumeState::Available,
                preferred_strategy: crate::harness::ResumeStrategy::Exact,
                harness_session_id: Some("before-reset".into()),
                latest_fallback: false,
                last_seen_at: Some("before".into()),
            });
            store.write_session(&metadata);
        }
        let resume = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap()
            .resume;
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.info.harness_id = Some("copilot".into());
            handle.info.harness = Some("copilot".into());
            handle.info.lifecycle = "alive".into();
            handle.info.lifecycle_phase = "active".into();
            handle.info.resume = resume;
        }
        let generation = "reset-delivery-generation";
        crate::runtime::prompt_authority::registry().issue_with_native_id(
            id,
            "copilot",
            generation,
            Some("before-reset"),
        );
        let (runtime, mut commands) = crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let worker = state.clone();
        let delivery =
            tokio::spawn(async move { submit_approved_input(&worker, id, "/new\r".into()).await });
        let crate::runtime::session_runtime::RuntimeCommand::Input {
            accepted: Some(accepted),
            ..
        } = commands.recv().await.unwrap()
        else {
            panic!("expected reset input");
        };
        let event_at = chrono::Utc::now() + chrono::Duration::seconds(2);
        assert_eq!(
            crate::runtime::prompt_authority::registry().register_native_id(
                id,
                "copilot",
                generation,
                "after-reset",
                true,
                Some(event_at),
            ),
            crate::runtime::prompt_authority::BindResult::Held
        );
        assert!(
            crate::runtime::prompt_authority::registry().queue_prompt_wait(
                id,
                "copilot",
                generation,
                "after-reset",
                "permission_prompt",
                Some(event_at + chrono::Duration::seconds(1)),
                1,
                0,
                None,
            )
        );

        accepted.send(Ok(())).unwrap();
        assert_eq!(delivery.await.unwrap(), Ok(()));

        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(id)
            .unwrap();
        assert_eq!(saved.observed_status.as_deref(), Some("waiting_for_input"));
        assert_eq!(saved.attention.as_deref(), Some("needs_you"));
        crate::runtime::prompt_authority::registry().remove(id);
    }

    #[test]
    fn canceled_prompt_reset_discards_the_candidate_and_preserves_the_current_id() {
        use crate::runtime::prompt_authority::{BindResult, PromptAuthorityRegistry};

        let registry = PromptAuthorityRegistry::default();
        registry.issue("prompt-cancel", "claude-code", "generation-x");
        assert_eq!(
            registry.register_native_id(
                "prompt-cancel",
                "claude-code",
                "generation-x",
                "native-before",
                false,
                None,
            ),
            BindResult::Bound
        );
        assert!(registry.reserve_reset("prompt-cancel", "claude-code", "/clear"));
        assert_eq!(
            registry.register_native_id(
                "prompt-cancel",
                "claude-code",
                "generation-x",
                "native-after",
                true,
                None,
            ),
            BindResult::Held
        );
        registry.cancel_reset("prompt-cancel");
        assert!(registry.native_id_matches(
            "prompt-cancel",
            "claude-code",
            "generation-x",
            "native-before",
        ));
        assert!(!registry.native_id_matches(
            "prompt-cancel",
            "claude-code",
            "generation-x",
            "native-after",
        ));
    }

    enum MockSendStep {
        Ok,
        Fail,
        Stall,
        Delay(Duration),
        Pause(tokio::sync::oneshot::Receiver<()>),
    }

    struct MockTerminalSocket {
        send_steps: VecDeque<MockSendStep>,
        sent: Arc<StdMutex<Vec<Message>>>,
        incoming: tokio::sync::mpsc::UnboundedReceiver<Option<Result<Message, ()>>>,
        closed: Arc<std::sync::atomic::AtomicBool>,
        send_entered: Option<tokio::sync::mpsc::UnboundedSender<usize>>,
        send_count: usize,
    }

    impl MockTerminalSocket {
        fn new(
            steps: Vec<MockSendStep>,
        ) -> (
            Self,
            tokio::sync::mpsc::UnboundedSender<Option<Result<Message, ()>>>,
            Arc<StdMutex<Vec<Message>>>,
            Arc<std::sync::atomic::AtomicBool>,
            tokio::sync::mpsc::UnboundedReceiver<usize>,
        ) {
            let (in_tx, in_rx) = tokio::sync::mpsc::unbounded_channel();
            let (entered_tx, entered_rx) = tokio::sync::mpsc::unbounded_channel();
            let sent = Arc::new(StdMutex::new(Vec::new()));
            let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
            (
                Self {
                    send_steps: steps.into(),
                    sent: sent.clone(),
                    incoming: in_rx,
                    closed: closed.clone(),
                    send_entered: Some(entered_tx),
                    send_count: 0,
                },
                in_tx,
                sent,
                closed,
                entered_rx,
            )
        }
    }

    impl TerminalSocket for MockTerminalSocket {
        async fn send_msg(&mut self, msg: Message) -> Result<(), ()> {
            self.send_count += 1;
            if let Some(tx) = &self.send_entered {
                let _ = tx.send(self.send_count);
            }
            match self.send_steps.pop_front().unwrap_or(MockSendStep::Ok) {
                MockSendStep::Ok => {
                    self.sent.lock().unwrap().push(msg);
                    Ok(())
                }
                MockSendStep::Fail => Err(()),
                MockSendStep::Stall => std::future::pending().await,
                MockSendStep::Delay(delay) => {
                    tokio::time::sleep(delay).await;
                    self.sent.lock().unwrap().push(msg);
                    Ok(())
                }
                MockSendStep::Pause(resume) => {
                    resume.await.map_err(|_| ())?;
                    self.sent.lock().unwrap().push(msg);
                    Ok(())
                }
            }
        }

        async fn recv_msg(&mut self) -> Option<Result<Message, ()>> {
            self.incoming.recv().await.flatten()
        }

        async fn close_socket(self) -> Result<(), ()> {
            self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }

    fn assert_attachment_released_and_pty_running(state: &Arc<AppState>, id: &str) {
        let sessions = state.sessions.lock().unwrap();
        let handle = sessions.get(id).expect("session handle must still exist");
        assert!(
            handle.runtime.attached_generation.is_none(),
            "attached_generation must be cleared after release"
        );
        assert!(
            !handle.terminal_attached,
            "terminal_attached must be false after release"
        );
        assert_eq!(
            handle.info.status, "running",
            "releasing a stalled attachment must leave the PTY running"
        );
        assert_eq!(handle.info.lifecycle, "alive");
        assert!(!*handle.kill_tx.borrow(), "PTY kill signal must not be set");
    }

    #[tokio::test]
    async fn terminal_ws_normal_replay_delivers_chunks_and_live_output() {
        use crate::runtime::session_runtime::{RuntimeEvent, SessionRuntime};
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message as ClientMessage;

        let id = "ws-normal-replay";
        let (state, _root) = prompted_session_state(id);
        let (mut runtime, _commands) = SessionRuntime::live(24, 80);
        runtime.replay.push(b"first-chunk".to_vec());
        runtime.replay.push(b"second-chunk".to_vec());
        let output = runtime.output_tx.clone();
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;

        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let router = crate::build_router(state.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });

        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("ws://{addr}/sessions/{id}/terminal"))
                .await
                .unwrap();

        let start = tokio::time::timeout(Duration::from_secs(2), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(start.to_text().unwrap()).unwrap(),
            serde_json::json!({ "type": "replay-start", "cursor": 0 })
        );
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            ClientMessage::Binary(b"first-chunk".to_vec())
        );
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            ClientMessage::Binary(b"second-chunk".to_vec())
        );
        let end = tokio::time::timeout(Duration::from_secs(2), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(end.to_text().unwrap()).unwrap(),
            serde_json::json!({ "type": "replay-end", "cursor": 2 })
        );

        output
            .send(RuntimeEvent::Output {
                cursor: 2,
                chunk: b"live-chunk".to_vec(),
            })
            .unwrap();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            ClientMessage::Binary(b"live-chunk".to_vec())
        );

        socket.close(None).await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while state.sessions.lock().unwrap()[id].terminal_attached {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("normal close must release attachment");
        assert_attachment_released_and_pty_running(&state, id);
        server.abort();
    }

    #[tokio::test]
    async fn terminal_ws_replay_timeout_releases_attachment_and_keeps_pty_running() {
        use crate::runtime::session_runtime::SessionRuntime;

        let cases = [
            ("replay-start", vec![MockSendStep::Stall]),
            ("replay-chunk", vec![MockSendStep::Ok, MockSendStep::Stall]),
            (
                "replay-end",
                vec![
                    MockSendStep::Ok,
                    MockSendStep::Ok,
                    MockSendStep::Ok,
                    MockSendStep::Stall,
                ],
            ),
            (
                "trickle-replay",
                vec![
                    MockSendStep::Delay(Duration::from_millis(30)),
                    MockSendStep::Delay(Duration::from_millis(30)),
                    MockSendStep::Delay(Duration::from_millis(30)),
                ],
            ),
        ];

        for (label, steps) in cases {
            let id = format!("ws-replay-timeout-{label}");
            let (state, _root) = prompted_session_state(&id);
            let (mut runtime, commands) = SessionRuntime::live(24, 80);
            runtime.replay.push(b"chunk-a".to_vec());
            runtime.replay.push(b"chunk-b".to_vec());
            state.sessions.lock().unwrap().get_mut(&id).unwrap().runtime = runtime;

            let (mock, _in_tx, _sent, closed, _entered) = MockTerminalSocket::new(steps);
            tokio::time::timeout(
                Duration::from_secs(1),
                handle_session_terminal_with_timeout(
                    mock,
                    id.clone(),
                    state.clone(),
                    Duration::from_millis(40),
                ),
            )
            .await
            .unwrap_or_else(|_| panic!("handler hung during {label}"));

            assert!(
                !closed.load(std::sync::atomic::Ordering::SeqCst),
                "{label}: timed-out socket must not block on close"
            );
            assert_attachment_released_and_pty_running(&state, &id);
            let next_claim = crate::runtime::session_runtime::claim_attachment(&state, &id)
                .unwrap_or_else(|| panic!("{label}: next attachment must succeed"));
            crate::runtime::session_runtime::release_attachment(
                &state,
                &id,
                &next_claim.runtime_identity,
                next_claim.generation,
            );
            drop(commands);
        }
    }

    #[tokio::test]
    async fn terminal_ws_live_output_timeout_releases_stalled_attachment_for_next_client() {
        use crate::runtime::session_runtime::{RuntimeCommand, SessionRuntime};

        let id = "ws-live-timeout-recovery";
        let (state, _root) = prompted_session_state(id);
        let (mut runtime, mut commands) = SessionRuntime::live(24, 80);
        runtime.replay.push(b"initial".to_vec());
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;

        // First client finishes replay (3 messages) then stalls on live output.
        let (slow_socket, _slow_in_tx, _slow_sent, slow_closed, mut slow_entered) =
            MockTerminalSocket::new(vec![
                MockSendStep::Ok,
                MockSendStep::Ok,
                MockSendStep::Ok,
                MockSendStep::Stall,
            ]);
        let slow_task = tokio::spawn(handle_session_terminal_with_timeout(
            slow_socket,
            id.to_string(),
            state.clone(),
            Duration::from_millis(40),
        ));

        for expected in 1..=3 {
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(1), slow_entered.recv())
                    .await
                    .unwrap(),
                Some(expected)
            );
        }
        publish_test_output(&state, id, b"stalled-live");

        tokio::time::timeout(Duration::from_secs(1), slow_task)
            .await
            .expect("stalled client task must exit on timeout")
            .unwrap();
        assert!(!slow_closed.load(std::sync::atomic::Ordering::SeqCst));
        assert_attachment_released_and_pty_running(&state, id);

        // Second healthy client attaches cleanly, receives replay + live output,
        // and delivers input to the still-running PTY.
        let (fast_socket, fast_in_tx, fast_sent, fast_closed, mut fast_entered) =
            MockTerminalSocket::new(vec![]);
        let fast_task = tokio::spawn(handle_session_terminal_with_timeout(
            fast_socket,
            id.to_string(),
            state.clone(),
            Duration::from_secs(1),
        ));
        for expected in 1..=4 {
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(1), fast_entered.recv())
                    .await
                    .unwrap(),
                Some(expected)
            );
        }
        publish_test_output(&state, id, b"recovered-live");
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(1), fast_entered.recv())
                .await
                .unwrap(),
            Some(5)
        );
        fast_in_tx
            .send(Some(Ok(Message::Text(
                serde_json::json!({ "type": "input", "data": "hello" }).to_string(),
            ))))
            .unwrap();
        let RuntimeCommand::Input {
            data,
            accepted: Some(ack),
            ..
        } = tokio::time::timeout(Duration::from_secs(1), commands.recv())
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("expected PTY input after slow-client recovery");
        };
        assert_eq!(data, "hello");
        ack.send(Ok(())).unwrap();

        fast_in_tx.send(Some(Ok(Message::Close(None)))).unwrap();
        tokio::time::timeout(Duration::from_secs(1), fast_task)
            .await
            .unwrap()
            .unwrap();
        assert!(fast_closed.load(std::sync::atomic::Ordering::SeqCst));
        let sent = fast_sent.lock().unwrap();
        assert_eq!(sent.len(), 5);
        assert_eq!(sent[1], Message::Binary(b"initial".to_vec()));
        assert_eq!(sent[2], Message::Binary(b"stalled-live".to_vec()));
        assert_eq!(sent[4], Message::Binary(b"recovered-live".to_vec()));
    }

    fn publish_test_output(state: &AppState, id: &str, chunk: &[u8]) {
        use crate::runtime::session_runtime::RuntimeEvent;
        let mut sessions = state.sessions.lock().unwrap();
        let runtime = &mut sessions.get_mut(id).unwrap().runtime;
        let cursor = runtime.replay.push(chunk.to_vec());
        runtime
            .output_tx
            .send(RuntimeEvent::Output {
                cursor,
                chunk: chunk.to_vec(),
            })
            .unwrap();
    }

    #[tokio::test]
    async fn terminal_ws_recovers_lagged_output_before_the_final_event() {
        use crate::runtime::session_runtime::{ReplayBuffer, RuntimeEvent, SessionRuntime};

        let chunks: [&[u8]; 4] = [b"\x1b[?2004h", b"lost", b"\x1b]10;?\x1b\\", b"tail"];
        for capacity in [2, 4] {
            let id = "ws-lag";
            let (state, _root) = prompted_session_state(id);
            let (mut runtime, _commands) = SessionRuntime::live(24, 80);
            runtime.replay = ReplayBuffer::new(capacity);
            (runtime.output_tx, _) = tokio::sync::broadcast::channel(2);
            let output = runtime.output_tx.clone();
            state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
            let (socket, _input, sent, closed, mut entered) = MockTerminalSocket::new(vec![]);
            let task = tokio::spawn(handle_session_terminal_with_timeout(
                socket,
                id.to_string(),
                state.clone(),
                Duration::from_secs(1),
            ));
            assert_eq!(entered.recv().await, Some(1));
            assert_eq!(entered.recv().await, Some(2));

            for chunk in chunks {
                publish_test_output(&state, id, chunk);
            }
            // Runtime exit releases the interactive claim before delivering the final event.
            {
                let mut sessions = state.sessions.lock().unwrap();
                let handle = sessions.get_mut(id).unwrap();
                handle.info.lifecycle_phase = "ending".into();
                handle.runtime.attached_generation = None;
                handle.terminal_attached = false;
            }
            let final_frame = if capacity == 2 {
                output
                    .send(RuntimeEvent::Ended {
                        status: "exited".into(),
                    })
                    .unwrap();
                serde_json::json!({"type": "ended", "status": "exited"})
            } else {
                output
                    .send(RuntimeEvent::Error {
                        code: "pty_wait_failed".into(),
                        message: "wait failed".into(),
                    })
                    .unwrap();
                serde_json::json!({"type": "error", "code": "pty_wait_failed", "message": "wait failed"})
            };

            tokio::time::timeout(Duration::from_secs(1), task)
                .await
                .unwrap()
                .unwrap();
            assert!(closed.load(std::sync::atomic::Ordering::SeqCst));
            let mut expected = Vec::new();
            if capacity == 2 {
                expected.push(Message::Text(
                    serde_json::json!({
                        "type": "terminal-output-gap",
                        "fromCursor": 0,
                        "toCursor": 2,
                        "checkpoint": b"\x1b[?2004h".to_vec(),
                    })
                    .to_string(),
                ));
            }
            expected.extend(
                chunks[4 - capacity..]
                    .iter()
                    .map(|chunk| Message::Binary(chunk.to_vec())),
            );
            expected.push(Message::Text(final_frame.to_string()));
            assert_eq!(&sent.lock().unwrap()[2..], expected);
        }
    }

    #[tokio::test]
    async fn terminal_ws_recovers_a_forward_jump_and_lags_again_without_duplicate_output() {
        use crate::runtime::session_runtime::{RuntimeEvent, SessionRuntime};

        let id = "ws-repeat-lag";
        let (state, _root) = prompted_session_state(id);
        let (mut runtime, _commands) = SessionRuntime::live(24, 80);
        (runtime.output_tx, _) = tokio::sync::broadcast::channel(2);
        let output = runtime.output_tx.clone();
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let (resume, paused) = tokio::sync::oneshot::channel();
        let (socket, _input, sent, _closed, mut entered) = MockTerminalSocket::new(vec![
            MockSendStep::Ok,
            MockSendStep::Ok,
            MockSendStep::Pause(paused),
        ]);
        let task = tokio::spawn(handle_session_terminal_with_timeout(
            socket,
            id.to_string(),
            state.clone(),
            Duration::from_secs(1),
        ));
        assert_eq!(entered.recv().await, Some(1));
        assert_eq!(entered.recv().await, Some(2));
        let expected: [&[u8]; 6] = [b"zero", b"one", b"two", b"three", b"four", b"five"];
        // The first observed broadcast jumps to cursor 1.
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id)
            .unwrap()
            .runtime
            .replay
            .push(expected[0].to_vec());
        publish_test_output(&state, id, expected[1]);
        publish_test_output(&state, id, expected[2]);
        assert_eq!(entered.recv().await, Some(3));
        // Overflow the original receiver while the first recovery snapshot is being sent.
        for chunk in &expected[3..] {
            publish_test_output(&state, id, chunk);
        }
        output
            .send(RuntimeEvent::Ended {
                status: "ended".into(),
            })
            .unwrap();
        resume.send(()).unwrap();

        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        let mut frames = expected
            .map(|chunk| Message::Binary(chunk.to_vec()))
            .to_vec();
        frames.push(Message::Text(
            serde_json::json!({"type": "ended", "status": "ended"}).to_string(),
        ));
        assert_eq!(&sent.lock().unwrap()[2..], frames);
    }

    #[tokio::test]
    async fn terminal_ws_recovery_cannot_read_a_replacement_attachment() {
        use crate::runtime::session_runtime::{claim_attachment, RuntimeEvent, SessionRuntime};

        let id = "ws-stale-recovery";
        let (state, _root) = prompted_session_state(id);
        let (runtime, _commands) = SessionRuntime::live(24, 80);
        let original_output = runtime.output_tx.clone();
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let (socket, _input, sent, _closed, mut entered) = MockTerminalSocket::new(vec![]);
        let task = tokio::spawn(handle_session_terminal_with_timeout(
            socket,
            id.to_string(),
            state.clone(),
            Duration::from_secs(1),
        ));
        assert_eq!(entered.recv().await, Some(1));
        assert_eq!(entered.recv().await, Some(2));

        let (mut replacement, _replacement_commands) = SessionRuntime::live(24, 80);
        replacement.replay.push(b"replacement one".to_vec());
        replacement.replay.push(b"replacement two".to_vec());
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = replacement;
        let replacement_claim = claim_attachment(&state, id).unwrap();
        assert_eq!(replacement_claim.generation, 1);
        original_output
            .send(RuntimeEvent::Output {
                cursor: 1,
                chunk: b"stale event".to_vec(),
            })
            .unwrap();

        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sent.lock().unwrap().len(), 2);
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[id].runtime.attached_generation,
            Some(replacement_claim.generation)
        );
        assert!(sessions[id].terminal_attached);
    }

    #[tokio::test(start_paused = true)]
    async fn terminal_ws_recovery_shares_one_write_budget_and_releases_a_stalled_attachment() {
        use crate::runtime::session_runtime::{ReplayBuffer, SessionRuntime};

        let id = "ws-recovery-timeout";
        let (state, _root) = prompted_session_state(id);
        let (mut runtime, _commands) = SessionRuntime::live(24, 80);
        runtime.replay = ReplayBuffer::new(2);
        (runtime.output_tx, _) = tokio::sync::broadcast::channel(2);
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let (socket, _input, sent, closed, mut entered) = MockTerminalSocket::new(vec![
            MockSendStep::Ok,
            MockSendStep::Ok,
            MockSendStep::Delay(Duration::from_secs(2)),
            MockSendStep::Delay(Duration::from_secs(2)),
            MockSendStep::Delay(Duration::from_secs(2)),
        ]);
        let task = tokio::spawn(handle_session_terminal_with_timeout(
            socket,
            id.to_string(),
            state.clone(),
            Duration::from_secs(5),
        ));
        assert_eq!(entered.recv().await, Some(1));
        assert_eq!(entered.recv().await, Some(2));
        for chunk in [b"evicted".as_slice(), b"first retained", b"stalled"] {
            publish_test_output(&state, id, chunk);
        }

        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap();
        assert_attachment_released_and_pty_running(&state, id);
        assert!(!closed.load(std::sync::atomic::Ordering::SeqCst));
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 4);
        let gap: serde_json::Value = serde_json::from_str(sent[2].to_text().unwrap()).unwrap();
        assert_eq!(gap["type"], "terminal-output-gap");
        assert_eq!(sent[3], Message::Binary(b"first retained".to_vec()));
    }

    #[tokio::test]
    async fn terminal_ws_send_failure_releases_attachment_and_keeps_pty_running() {
        use crate::runtime::session_runtime::{RuntimeEvent, SessionRuntime};

        let replay_cases = [
            ("replay-start", vec![MockSendStep::Fail]),
            ("replay-chunk", vec![MockSendStep::Ok, MockSendStep::Fail]),
            (
                "replay-end",
                vec![MockSendStep::Ok, MockSendStep::Ok, MockSendStep::Fail],
            ),
        ];
        for (label, steps) in replay_cases {
            let id = format!("ws-send-fail-{label}");
            let (state, _root) = prompted_session_state(&id);
            let (mut runtime, _commands) = SessionRuntime::live(24, 80);
            runtime.replay.push(b"chunk".to_vec());
            state.sessions.lock().unwrap().get_mut(&id).unwrap().runtime = runtime;

            let (mock, _in_tx, _sent, closed, _entered) = MockTerminalSocket::new(steps);
            handle_session_terminal_with_timeout(
                mock,
                id.clone(),
                state.clone(),
                Duration::from_secs(1),
            )
            .await;
            assert!(!closed.load(std::sync::atomic::Ordering::SeqCst));
            assert_attachment_released_and_pty_running(&state, &id);
        }

        // Live output send failure.
        let id = "ws-send-fail-live";
        let (state, _root) = prompted_session_state(id);
        let (runtime, _commands) = SessionRuntime::live(24, 80);
        let output = runtime.output_tx.clone();
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let (mock, _in_tx, _sent, closed, mut entered) =
            MockTerminalSocket::new(vec![MockSendStep::Ok, MockSendStep::Ok, MockSendStep::Fail]);
        let task = tokio::spawn(handle_session_terminal_with_timeout(
            mock,
            id.to_string(),
            state.clone(),
            Duration::from_secs(1),
        ));
        for expected in 1..=2 {
            assert_eq!(entered.recv().await, Some(expected));
        }
        output
            .send(RuntimeEvent::Output {
                cursor: 0,
                chunk: b"boom".to_vec(),
            })
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(!closed.load(std::sync::atomic::Ordering::SeqCst));
        assert_attachment_released_and_pty_running(&state, id);

        // `input-dropped` send failure after completed `Busy` command must not
        // re-poll the completed future on detach.
        let id = "ws-send-fail-input-dropped";
        let (state, _root) = prompted_session_state(id);
        let (runtime, mut commands) = SessionRuntime::live(24, 80);
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let first_state = state.clone();
        let first =
            tokio::spawn(
                async move { submit_approved_input(&first_state, id, "first".into()).await },
            );
        let crate::runtime::session_runtime::RuntimeCommand::Input {
            accepted: Some(first_ack),
            ..
        } = commands.recv().await.unwrap()
        else {
            panic!("expected first input");
        };
        let mut second = Box::pin(submit_approved_input(&state, id, "second".into()));
        tokio::select! {
            biased;
            _ = &mut second => panic!("second input should queue behind first"),
            _ = tokio::time::sleep(Duration::from_millis(20)) => {}
        }
        let (mock, in_tx, _sent, closed, mut entered) =
            MockTerminalSocket::new(vec![MockSendStep::Ok, MockSendStep::Ok, MockSendStep::Fail]);
        let task = tokio::spawn(handle_session_terminal_with_timeout(
            mock,
            id.to_string(),
            state.clone(),
            Duration::from_secs(1),
        ));
        for expected in 1..=2 {
            assert_eq!(entered.recv().await, Some(expected));
        }
        in_tx
            .send(Some(Ok(Message::Text(
                serde_json::json!({ "type": "input", "data": "third" }).to_string(),
            ))))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(!closed.load(std::sync::atomic::Ordering::SeqCst));
        assert_attachment_released_and_pty_running(&state, id);
        first_ack.send(Ok(())).unwrap();
        assert_eq!(first.await.unwrap(), Ok(()));
        let crate::runtime::session_runtime::RuntimeCommand::Input {
            accepted: Some(second_ack),
            ..
        } = commands.recv().await.unwrap()
        else {
            panic!("expected second input");
        };
        second_ack.send(Ok(())).unwrap();
        assert_eq!(second.await, Ok(()));
    }

    #[tokio::test]
    async fn terminal_ws_cancellation_releases_attachment_during_replay_and_live_output() {
        use crate::runtime::session_runtime::{RuntimeEvent, SessionRuntime};

        // Case 1: cancelled while blocked mid-replay write.
        let id = "ws-cancel-replay";
        let (state, _root) = prompted_session_state(id);
        let (mut runtime, _commands) = SessionRuntime::live(24, 80);
        runtime.replay.push(b"buffered".to_vec());
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let (mock, _in_tx, _sent, _closed, mut entered) =
            MockTerminalSocket::new(vec![MockSendStep::Ok, MockSendStep::Stall]);
        let task = tokio::spawn(handle_session_terminal_with_timeout(
            mock,
            id.to_string(),
            state.clone(),
            Duration::from_secs(30),
        ));
        assert_eq!(entered.recv().await, Some(1));
        assert_eq!(entered.recv().await, Some(2));
        assert!(state.sessions.lock().unwrap()[id].terminal_attached);
        task.abort();
        let _ = task.await;
        assert_attachment_released_and_pty_running(&state, id);
        let claim = crate::runtime::session_runtime::claim_attachment(&state, id)
            .expect("next attachment must succeed after replay cancellation");
        crate::runtime::session_runtime::release_attachment(
            &state,
            id,
            &claim.runtime_identity,
            claim.generation,
        );

        // Case 2: cancelled while blocked mid-live-output write.
        let id = "ws-cancel-live";
        let (state, _root) = prompted_session_state(id);
        let (runtime, _commands) = SessionRuntime::live(24, 80);
        let output = runtime.output_tx.clone();
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let (mock, _in_tx, _sent, _closed, mut entered) = MockTerminalSocket::new(vec![
            MockSendStep::Ok,
            MockSendStep::Ok,
            MockSendStep::Stall,
        ]);
        let task = tokio::spawn(handle_session_terminal_with_timeout(
            mock,
            id.to_string(),
            state.clone(),
            Duration::from_secs(30),
        ));
        assert_eq!(entered.recv().await, Some(1));
        assert_eq!(entered.recv().await, Some(2));
        output
            .send(RuntimeEvent::Output {
                cursor: 0,
                chunk: b"live-stall".to_vec(),
            })
            .unwrap();
        assert_eq!(entered.recv().await, Some(3));
        assert!(state.sessions.lock().unwrap()[id].terminal_attached);
        task.abort();
        let _ = task.await;
        assert_attachment_released_and_pty_running(&state, id);
        let claim = crate::runtime::session_runtime::claim_attachment(&state, id)
            .expect("next attachment must succeed after live cancellation");
        crate::runtime::session_runtime::release_attachment(
            &state,
            id,
            &claim.runtime_identity,
            claim.generation,
        );
    }

    #[tokio::test]
    async fn terminal_ws_real_slow_client_recovery_over_loopback() {
        use crate::runtime::session_runtime::{ReplayBuffer, RuntimeEvent, SessionRuntime};
        use axum::{
            extract::{Path, State, WebSocketUpgrade},
            routing::get,
            Router,
        };
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message as ClientMessage;

        let id = "ws-real-slow-client";
        let (state, _root) = prompted_session_state(id);
        let (mut runtime, _commands) = SessionRuntime::live(24, 80);
        runtime.replay = ReplayBuffer::new(2);
        runtime.replay.push(b"replay-line-1".to_vec());
        runtime.replay.push(b"replay-line-2".to_vec());
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;

        let router = Router::new()
            .route(
                "/sessions/:id/terminal",
                get(
                    |ws: WebSocketUpgrade,
                     Path(session_id): Path<String>,
                     State(app_state): State<Arc<AppState>>| async move {
                        ws.on_upgrade(move |socket| {
                            handle_session_terminal_with_timeout(
                                socket,
                                session_id,
                                app_state,
                                Duration::from_millis(150),
                            )
                        })
                    },
                ),
            )
            .with_state(state.clone());

        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });

        // Slow client finishes replay, then stops reading entirely.
        let (mut slow_client, _) =
            tokio_tungstenite::connect_async(format!("ws://{addr}/sessions/{id}/terminal"))
                .await
                .unwrap();
        for _ in 0..4 {
            tokio::time::timeout(Duration::from_secs(2), slow_client.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
        }
        assert!(state.sessions.lock().unwrap()[id].terminal_attached);

        // Push 64 KiB output chunks until TCP backpressure triggers the bounded
        // write timeout on the slow client.
        let payload = vec![b'x'; 64 * 1024];
        let released = tokio::time::timeout(Duration::from_secs(5), async {
            while state.sessions.lock().unwrap()[id].terminal_attached {
                // The claim can be released mid-batch on another thread.
                let mut sessions = state.sessions.lock().unwrap();
                let runtime = &mut sessions.get_mut(id).unwrap().runtime;
                for _ in 0..4 {
                    let cursor = runtime.replay.push(payload.clone());
                    let _ = runtime.output_tx.send(RuntimeEvent::Output {
                        cursor,
                        chunk: payload.clone(),
                    });
                }
                drop(sessions);
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await;
        assert!(
            released.is_ok(),
            "stalled TCP client must time out and release the attachment claim"
        );
        assert_attachment_released_and_pty_running(&state, id);

        // A new healthy client connects over WebSocket and receives normal replay + live output.
        let (mut next_client, _) =
            tokio_tungstenite::connect_async(format!("ws://{addr}/sessions/{id}/terminal"))
                .await
                .unwrap();
        let start = tokio::time::timeout(Duration::from_secs(2), next_client.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(start.to_text().unwrap()).unwrap()["type"],
            "replay-start"
        );
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), next_client.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            ClientMessage::Binary(payload.clone())
        );
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), next_client.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            ClientMessage::Binary(payload)
        );
        let end = tokio::time::timeout(Duration::from_secs(2), next_client.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(end.to_text().unwrap()).unwrap()["type"],
            "replay-end"
        );

        publish_test_output(&state, id, b"after-recovery");
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), next_client.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            ClientMessage::Binary(b"after-recovery".to_vec())
        );

        next_client.close(None).await.unwrap();
        drop(slow_client);
        server.abort();
    }
}

pub(crate) mod ending_persistence;

#[cfg(test)]
mod evaluation_close_tests {
    use super::*;
    #[tokio::test]
    async fn evaluation_close_delayed_attachment_kill_cannot_signal_replacement() {
        let (root, state, old, _) = crate::session_application::evaluation_close_tests::fixture();
        let identity = state.sessions.lock().unwrap()["evaluation-close"]
            .runtime
            .identity();
        let future = spawn_command_future(
            state.clone(),
            "evaluation-close".into(),
            TerminalAction::Kill,
            &identity,
        )
        .unwrap();
        let next = crate::taskmaster::publication_lifecycle::testing::Fixture::new();
        let (kill, killed) = tokio::sync::watch::channel(false);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut("evaluation-close").unwrap();
            h.runtime = crate::runtime::session_runtime::SessionRuntime::detached(24, 80);
            h.runtime.evaluation_revocation = Some(next.runtime.clone());
            h.kill_tx = kill;
        }
        assert!(future.await.is_err());
        assert!(!*killed.borrow());
        assert!(next.can_respond());
        assert!(old.can_respond());
        drop(root);
    }
}

pub(crate) mod final_scan;

#[cfg(test)]
#[test]
fn worktree_instruction_markers_cannot_be_inherited() {
    for name in [
        "ORKWORKS_WORKTREE_INSTRUCTION_PROTOCOL",
        "ORKWORKS_WORKTREE_INSTRUCTION_ROOT_ID",
        "ORKWORKS_WORKTREE_INSTRUCTION_HELPER",
    ] {
        assert!(!should_forward_terminal_env(name));
        assert!(!should_forward_terminal_env(&name.to_ascii_lowercase()));
    }
}
