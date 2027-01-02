mod waiter;
pub(crate) use waiter::ReportRevoker;
#[cfg(test)]
pub(crate) use waiter::SimulatedWaiter;
#[cfg(windows)]
#[path = "session_runtime/windows_cwd.rs"]
mod windows_cwd;

use super::input_submission::{Error as ReportError, Flush, InputFact, PhaseResult, Reporter};
use crate::runtime::observed_status::ProcessTransition;
#[cfg(windows)]
use crate::runtime::terminal_runtime::resolve_windows_program;
use crate::runtime::terminal_runtime::{
    clear_workflow_report_token_if_matches, make_pty_system, new_workflow_report_token,
    schedule_session_ending_finalization, session_env_overrides_with_prompt_generation,
    set_session_status_for_generation, set_workflow_report_token, should_forward_terminal_env,
    terminal_env_overrides,
};
use crate::startup_failure::{StartupError, StartupFailureCode as Code};
use crate::{harness, peon, plan_handoff, AppState};
use chrono::{DateTime, Utc};
use portable_pty::{CommandBuilder, ExitStatus, PtySize, PtySystem};
use std::collections::VecDeque;
use std::io::{Read, Write};
#[cfg(windows)]
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, mpsc};
#[cfg(windows)]
use windows_sys::Win32::System::{
    Threading::{GetCurrentThreadId, OpenThread, THREAD_TERMINATE},
    IO::CancelSynchronousIo,
};

pub(crate) const DEFAULT_TERMINAL_ROWS: u16 = 24;
pub(crate) const DEFAULT_TERMINAL_COLS: u16 = 80;
/// How many times Peon may send the same output while its write keeps being skipped.
const PEON_SKIPPED_WRITE_ATTEMPTS: u8 = 3;
const DEFAULT_REPLAY_CAPACITY: usize = 256;
const DRIVER_EVENT_BUFFER_CAPACITY: usize = 64;
const PERSIST_QUEUE_CAPACITY: usize = 64;
const CONTROL_CHANNEL_CAPACITY: usize = 64;
const READER_EXIT_DRAIN_GRACE: std::time::Duration = std::time::Duration::from_secs(1);
const EXIT_STATUS_TRANSITION_GRACE: std::time::Duration = std::time::Duration::from_millis(250);
#[cfg(windows)]
const WINDOWS_READER_CANCEL_GRACE: std::time::Duration = std::time::Duration::from_millis(500);
pub(crate) const STARTUP_PENDING_INPUT_BYTES: usize = 64 * 1024;
const MAX_PARTIAL_PERSIST_BYTES: usize = 64 * 1024;
const INITIAL_RESIZE_GRACE: std::time::Duration = std::time::Duration::from_millis(150);
pub(crate) const STARTUP_ATTENTION_GRACE: std::time::Duration = std::time::Duration::from_secs(2);
const WORK_SIGNAL_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);
const OUTPUT_RECENCY_PERSIST_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Default)]
struct WindowsReaderThreadState {
    thread_id: u32,
    finished: bool,
}

fn reader_thread_started(reader_state: &Mutex<WindowsReaderThreadState>) {
    #[cfg(windows)]
    let thread_id = unsafe { GetCurrentThreadId() };
    #[cfg(not(windows))]
    let thread_id = 0;
    reader_state.lock().unwrap().thread_id = thread_id;
}

fn reader_thread_finished(reader_state: &Mutex<WindowsReaderThreadState>) {
    reader_state.lock().unwrap().finished = true;
}

#[cfg(windows)]
fn cancel_synchronous_reader(
    reader_state: &Mutex<WindowsReaderThreadState>,
) -> Option<std::io::Error> {
    // Hold the same lock the reader uses to publish completion. The OS thread
    // cannot return and have its ID recycled between this check and OpenThread.
    let reader_state = reader_state.lock().unwrap();
    if reader_state.finished || reader_state.thread_id == 0 {
        return None;
    }
    // CancelSynchronousIo requires THREAD_TERMINATE access to the target
    // thread. The handle is local to this bounded cancellation attempt.
    let thread = unsafe { OpenThread(THREAD_TERMINATE, 0, reader_state.thread_id) };
    if thread.is_null() {
        return Some(std::io::Error::last_os_error());
    }
    let thread = unsafe { OwnedHandle::from_raw_handle(thread) };
    (unsafe { CancelSynchronousIo(thread.as_raw_handle()) } == 0)
        .then(std::io::Error::last_os_error)
}

pub(crate) type RuntimeGeneration = u64;

static NEXT_RUNTIME_GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RuntimeIdentity {
    pub(crate) runtime_instance_id: String,
    pub(crate) run_generation: RuntimeGeneration,
}

#[cfg(test)]
struct StartupEndingCheckGate {
    id: String,
    checked: tokio::sync::oneshot::Sender<()>,
    resume: tokio::sync::oneshot::Receiver<()>,
}

#[cfg(test)]
static STARTUP_ENDING_CHECK_GATE: Mutex<Vec<StartupEndingCheckGate>> = Mutex::new(Vec::new());

fn next_runtime_generation() -> RuntimeGeneration {
    NEXT_RUNTIME_GENERATION
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |generation| {
            generation.checked_add(1)
        })
        .expect("session runtime generation exhausted")
}

#[cfg(test)]
pub(crate) fn pause_startup_after_ending_check(
    id: String,
) -> (
    tokio::sync::oneshot::Receiver<()>,
    tokio::sync::oneshot::Sender<()>,
) {
    let (checked, checked_rx) = tokio::sync::oneshot::channel();
    let (resume_tx, resume) = tokio::sync::oneshot::channel();
    STARTUP_ENDING_CHECK_GATE
        .lock()
        .unwrap()
        .push(StartupEndingCheckGate {
            id,
            checked,
            resume,
        });
    (checked_rx, resume_tx)
}

#[cfg(test)]
async fn wait_at_startup_ending_check(id: &str) {
    let gate = {
        let mut gates = STARTUP_ENDING_CHECK_GATE.lock().unwrap();
        gates
            .iter()
            .position(|gate| gate.id == id)
            .map(|index| gates.remove(index))
    };
    if let Some(gate) = gate {
        let _ = gate.checked.send(());
        let _ = gate.resume.await;
    }
}

#[derive(Debug)]
pub(crate) struct PendingWorkSignal {
    remaining_echo: String,
    expires_at: tokio::time::Instant,
    banner_grace_ends_at: tokio::time::Instant,
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
struct TerminalSizePersistState {
    generation: u64,
    result: Option<Result<(), ()>>,
}

#[derive(Debug)]
struct TerminalSizePersistQueue {
    generation: u64,
    running: bool,
    target_size: Option<(u16, u16)>,
    durable_size: Option<(u16, u16)>,
    completion: tokio::sync::watch::Sender<TerminalSizePersistState>,
}

impl Default for TerminalSizePersistQueue {
    fn default() -> Self {
        let (completion, _receiver) = tokio::sync::watch::channel(TerminalSizePersistState {
            generation: 0,
            result: None,
        });
        Self {
            generation: 0,
            running: false,
            target_size: None,
            durable_size: None,
            completion,
        }
    }
}

#[derive(Debug)]
pub(crate) struct TerminalSizePersistCompletion {
    #[allow(dead_code)]
    target_generation: u64,
    #[allow(dead_code)]
    receiver: tokio::sync::watch::Receiver<TerminalSizePersistState>,
}

impl TerminalSizePersistCompletion {
    #[cfg(test)]
    async fn wait(&mut self) -> Result<(), ()> {
        loop {
            let state = *self.receiver.borrow();
            if state.generation >= self.target_generation {
                if let Some(result) = state.result {
                    return result;
                }
            }
            self.receiver.changed().await.map_err(|_| ())?;
        }
    }
}

pub(crate) fn arm_pending_work_signal(
    submitted_line: &str,
    now: tokio::time::Instant,
    banner_grace: std::time::Duration,
) -> PendingWorkSignal {
    PendingWorkSignal {
        remaining_echo: submitted_line.to_string(),
        expires_at: now + WORK_SIGNAL_WINDOW,
        banner_grace_ends_at: now + banner_grace,
    }
}

fn decode_output_chunk(pending: &mut Vec<u8>, data: &[u8]) -> String {
    let mut bytes = Vec::with_capacity(pending.len() + data.len());
    bytes.extend_from_slice(pending);
    bytes.extend_from_slice(data);
    pending.clear();

    match std::str::from_utf8(&bytes) {
        Ok(text) => text.to_owned(),
        Err(error) if error.error_len().is_none() => {
            let valid_len = error.valid_up_to();
            pending.extend_from_slice(&bytes[valid_len..]);
            String::from_utf8_lossy(&bytes[..valid_len]).into_owned()
        }
        Err(_) => String::from_utf8_lossy(&bytes).into_owned(),
    }
}

/// Re-bases an armed signal's banner grace onto the runtime's post-spawn
/// startup horizon. The signal is armed pre-spawn in
/// `create_session_workflow`, but no output can be consumed before this
/// runtime's PTY reader starts, so the deadline that matters is the
/// `startup_grace_ends_at` computed after spawn: aligning the two restores
/// the invariant that banner tolerance covers the whole promotion-block
/// window regardless of how long spawn setup took (PR #396 review).
pub(crate) fn align_banner_grace_with_startup(
    slot: &mut Option<PendingWorkSignal>,
    startup_grace_ends_at: tokio::time::Instant,
) {
    if let Some(signal) = slot.as_mut() {
        signal.banner_grace_ends_at = startup_grace_ends_at;
    }
}

/// A chunk only "counts" as visible output if it has at least one character
/// that isn't whitespace and isn't a control code (e.g. a bare BEL or other
/// C0 byte left over after ANSI stripping must not qualify as model output).
fn has_visible_character(s: &str) -> bool {
    s.chars().any(|c| !c.is_whitespace() && !c.is_control())
}

/// Consumes `output` against the armed signal in `slot`. The signal is cleared
/// entirely once it expires or once it qualifies as genuine (non-echo) visible
/// output; a non-qualifying chunk before either of those only trims the
/// remaining echo, so a spent or expired signal is never rechecked forever,
/// while a signal still inside its window stays armed for later output.
pub(crate) fn consume_pending_work_signal(
    slot: &mut Option<PendingWorkSignal>,
    output: &str,
    now: tokio::time::Instant,
) -> bool {
    let Some(signal) = slot.as_mut() else {
        return false;
    };
    if now >= signal.expires_at {
        *slot = None;
        return false;
    }

    let output = peon::strip_ansi(output);
    if !has_visible_character(&output) {
        return false;
    }
    let output = output
        .strip_prefix('\r')
        .or_else(|| output.strip_prefix('\n'))
        .unwrap_or(&output);
    if signal.remaining_echo.starts_with(output) {
        signal.remaining_echo.drain(..output.len());
        return false;
    }
    // Post-arming banner grace (issue #390): an initial prompt armed at
    // session creation on a shell-wrapped custom harness sees login-shell
    // profile output before the harness's own first render. Visible non-echo
    // output inside the grace passes through without consuming the signal so
    // promotion fires on the harness's real output instead; echo trimming
    // above stays live throughout.
    if now < signal.banner_grace_ends_at {
        return false;
    }

    let visible_output = output
        .strip_prefix(&signal.remaining_echo)
        .unwrap_or(output)
        .trim();
    signal.remaining_echo.clear();
    let qualifies = has_visible_character(visible_output);
    if qualifies {
        *slot = None;
    }
    qualifies
}
/// Only a qualifying, recently submitted hookless user command can resume a
/// session to `working`; PTY output alone never changes the observed work state.
fn should_infer_working(
    lifecycle: &str,
    has_qualifying_work_signal: bool,
    active_work_hook: bool,
    startup_grace_ends_at: tokio::time::Instant,
) -> bool {
    lifecycle == "alive"
        && has_qualifying_work_signal
        && !active_work_hook
        && tokio::time::Instant::now() >= startup_grace_ends_at
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RuntimeEvent {
    Output { cursor: u64, chunk: Vec<u8> },
    Ended { status: String },
    Error { code: String, message: String },
}

#[derive(Debug)]
pub(crate) enum RuntimeCommand {
    Input {
        data: String,
        accepted: Option<tokio::sync::oneshot::Sender<Result<(), ()>>>,
    },
    Resize {
        rows: u16,
        cols: u16,
        accepted: Option<tokio::sync::oneshot::Sender<Result<TerminalSizePersistCompletion, ()>>>,
    },
    #[cfg(test)]
    Kill,
}

fn reject_runtime_command(command: RuntimeCommand) {
    match command {
        RuntimeCommand::Input {
            accepted: Some(accepted),
            ..
        } => {
            let _ = accepted.send(Err(()));
        }
        RuntimeCommand::Resize {
            accepted: Some(accepted),
            ..
        } => {
            let _ = accepted.send(Err(()));
        }
        RuntimeCommand::Input { accepted: None, .. }
        | RuntimeCommand::Resize { accepted: None, .. } => {}
        #[cfg(test)]
        RuntimeCommand::Kill => {}
    }
}

/// Direct byte/flush evidence only; no application-retained submission claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PtyWriteOutcome {
    input_bytes: usize,
    fact: InputFact,
    reporting_error: Option<ReportError>,
}
impl PtyWriteOutcome {
    fn legacy_result(self) -> Result<(), ()> {
        match self.fact {
            InputFact::FullWrite { .. } => Ok(()),
            _ => Err(()),
        }
    }
}

fn flush_pty_after_full_write(
    writer: &mut dyn Write,
    data_empty: bool,
    reporter: Option<&Reporter>,
) -> (InputFact, Option<ReportError>) {
    if data_empty {
        if let Some(error) = reporter.and_then(|reporter| reporter.checkpoint(0).err()) {
            return (
                InputFact::FullWrite {
                    flush: Flush::Unknown,
                },
                Some(error),
            );
        }
    }
    // Final bytes can already be executing; stop/flush cannot undo them.
    let flush = match writer.flush() {
        Ok(()) => Flush::Succeeded,
        Err(error) => {
            tracing::warn!(error_kind = ?error.kind(), "PTY flush failed after all input bytes were written");
            Flush::Failed
        }
    };
    (InputFact::FullWrite { flush }, None)
}

enum PtyWriteStep {
    Continue,
    Finish(InputFact, Option<ReportError>),
}

fn check_pty_write_checkpoint(
    reporter: Option<&Reporter>,
    reported: usize,
    total: usize,
) -> PtyWriteStep {
    let Some(error) = reporter.and_then(|reporter| reporter.checkpoint(reported).err()) else {
        return PtyWriteStep::Continue;
    };
    let fact = if reported == total {
        InputFact::FullWrite {
            flush: Flush::Unknown,
        }
    } else {
        InputFact::PartialOrUnknown { reported }
    };
    PtyWriteStep::Finish(fact, Some(error))
}

fn step_pty_write_result(
    result: std::io::Result<usize>,
    remaining_len: usize,
    total: usize,
    reported: &mut usize,
    reporter: Option<&Reporter>,
) -> PtyWriteStep {
    match result {
        Ok(n) if n > 0 && n <= remaining_len => {
            let Some(next) = reported.checked_add(n) else {
                return PtyWriteStep::Finish(
                    InputFact::PartialOrUnknown {
                        reported: *reported,
                    },
                    None,
                );
            };
            *reported = next;
            check_pty_write_checkpoint(reporter, *reported, total)
        }
        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => PtyWriteStep::Continue,
        _ => PtyWriteStep::Finish(
            InputFact::PartialOrUnknown {
                reported: *reported,
            },
            None,
        ),
    }
}

fn write_pty_input(
    writer: &mut dyn Write,
    data: &[u8],
    mut stopped: impl FnMut() -> bool,
    reporter: Option<&Reporter>,
) -> PtyWriteOutcome {
    let mut reported = 0usize;
    let mut invoked = false;
    let (fact, reporting_error) = loop {
        let remaining = &data[reported..];
        if remaining.is_empty() {
            break flush_pty_after_full_write(writer, data.is_empty(), reporter);
        }
        if stopped() {
            let fact = if invoked {
                InputFact::PartialOrUnknown { reported }
            } else {
                InputFact::NoInputEffect
            };
            break (fact, None);
        }
        invoked = true;
        if let PtyWriteStep::Finish(fact, error) = step_pty_write_result(
            writer.write(remaining),
            remaining.len(),
            data.len(),
            &mut reported,
            reporter,
        ) {
            break (fact, error);
        }
    };
    PtyWriteOutcome {
        input_bytes: data.len(),
        fact,
        reporting_error,
    }
}

// Optional reporting is constructed only by offline fixtures until production
// original-input ownership/admission has its qualified integration.
#[allow(dead_code)]
struct ReportedPtyInput {
    writer: Box<dyn Write + Send>,
    data: String,
    accepted: Option<tokio::sync::oneshot::Sender<Result<(), ()>>>,
    stop_rx: tokio::sync::watch::Receiver<bool>,
    reports: (Reporter, Reporter),
    #[cfg(test)]
    after_ack: Option<Box<dyn FnOnce() + Send>>,
}
#[allow(dead_code)]
struct RejectedPtyInput {
    reason: ReportError,
    input: ReportedPtyInput,
}

// A blocking write owns its acknowledgement until the native operation has
// returned. Dropping/aborting an async request cannot cancel that operation.
struct PendingPtyWrite {
    task: tokio::task::JoinHandle<(Box<dyn Write + Send>, PtyWriteOutcome)>,
    cancelled: Arc<AtomicBool>,
    returned: Option<Reporter>,
}

fn pty_write_phase_result(outcome: &PtyWriteOutcome) -> PhaseResult {
    if outcome.reporting_error.is_some() {
        return PhaseResult::Failed;
    }
    match outcome.fact {
        InputFact::NoInputEffect => PhaseResult::NoEffect,
        InputFact::FullWrite {
            flush: Flush::Succeeded,
        } => PhaseResult::Completed,
        _ => PhaseResult::Failed,
    }
}

fn finalize_pty_write_reporter(reporter: Option<&Reporter>, outcome: &mut PtyWriteOutcome) {
    let Some(reporter) = reporter else {
        return;
    };
    if let Err(error) = reporter.record_input(outcome.fact) {
        outcome.reporting_error.get_or_insert(error);
    }
    if let Err(error) = reporter.finish(pty_write_phase_result(outcome)) {
        outcome.reporting_error.get_or_insert(error);
    }
}

impl PendingPtyWrite {
    fn start(
        writer: Box<dyn Write + Send>,
        data: String,
        accepted: Option<tokio::sync::oneshot::Sender<Result<(), ()>>>,
        stop_rx: tokio::sync::watch::Receiver<bool>,
    ) -> Self {
        Self::start_inner(
            writer,
            data,
            accepted,
            stop_rx,
            None,
            #[cfg(test)]
            None,
        )
    }

    #[allow(dead_code)]
    fn start_reported(input: ReportedPtyInput) -> Result<Self, RejectedPtyInput> {
        if let Err(reason) = input
            .reports
            .0
            .validate_pair(&input.reports.1, input.data.len())
        {
            return Err(RejectedPtyInput { reason, input });
        }
        let ReportedPtyInput {
            writer,
            data,
            accepted,
            stop_rx,
            reports,
            #[cfg(test)]
            after_ack,
        } = input;
        Ok(Self::start_inner(
            writer,
            data,
            accepted,
            stop_rx,
            Some(reports),
            #[cfg(test)]
            after_ack,
        ))
    }

    fn start_inner(
        mut writer: Box<dyn Write + Send>,
        data: String,
        accepted: Option<tokio::sync::oneshot::Sender<Result<(), ()>>>,
        stop_rx: tokio::sync::watch::Receiver<bool>,
        reports: Option<(Reporter, Reporter)>,
        #[cfg(test)] after_ack: Option<Box<dyn FnOnce() + Send>>,
    ) -> Self {
        let cancelled = Arc::new(AtomicBool::new(false));
        let write_cancelled = cancelled.clone();
        let (writer_reporter, returned) = match reports {
            Some((writer, returned)) => (Some(writer), Some(returned)),
            None => (None, None),
        };
        let task = tokio::task::spawn_blocking(move || {
            let mut outcome = write_pty_input(
                writer.as_mut(),
                data.as_bytes(),
                || {
                    // Release the watch read lock before entering native I/O.
                    *stop_rx.borrow() || write_cancelled.load(Ordering::Acquire)
                },
                writer_reporter.as_ref(),
            );
            finalize_pty_write_reporter(writer_reporter.as_ref(), &mut outcome);
            if let Some(accepted) = accepted {
                let _ = accepted.send(outcome.legacy_result());
            }
            // Invocation-local fixture seam; absent from production.
            #[cfg(test)]
            if let Some(after_ack) = after_ack {
                after_ack();
            }
            (writer, outcome)
        });
        Self {
            task,
            cancelled,
            returned,
        }
    }

    async fn finish_join(
        &mut self,
    ) -> Result<(Box<dyn Write + Send>, PtyWriteOutcome), tokio::task::JoinError> {
        let mut result = (&mut self.task).await;
        if let Some(reporter) = self.returned.take() {
            let phase = if result.is_ok() {
                PhaseResult::Completed
            } else {
                PhaseResult::Failed
            };
            if let Err(error) = reporter.finish(phase) {
                match &mut result {
                    Ok((_, outcome)) => {
                        outcome.reporting_error.get_or_insert(error);
                    }
                    Err(_) => tracing::warn!("PTY return reporting failed"),
                }
            }
        }
        result
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

impl Drop for PendingPtyWrite {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[derive(Debug)]
pub(crate) struct AttachmentClaim {
    pub(crate) runtime_identity: RuntimeIdentity,
    pub(crate) generation: u64,
    pub(crate) terminal_color: Option<super::terminal_color::TerminalColorBinding>,
    pub(crate) replay_from: u64,
    pub(crate) replay_to: u64,
    pub(crate) replay_chunks: Vec<(u64, Vec<u8>)>,
    pub(crate) events: broadcast::Receiver<RuntimeEvent>,
}

pub(crate) struct OutputRecovery {
    pub(crate) retained_from: u64,
    pub(crate) to: u64,
    pub(crate) checkpoint: Option<Vec<u8>>,
    pub(crate) chunks: Vec<Vec<u8>>,
}

#[derive(Debug)]
pub(crate) struct ReplayBuffer {
    capacity: usize,
    next_cursor: u64,
    chunks: VecDeque<(u64, Vec<u8>)>,
    modes: super::terminal_replay_modes::TerminalReplayModes,
}

impl ReplayBuffer {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            next_cursor: 0,
            chunks: VecDeque::new(),
            modes: super::terminal_replay_modes::TerminalReplayModes::default(),
        }
    }

    pub(crate) fn push(&mut self, chunk: Vec<u8>) -> u64 {
        let cursor = self.next_cursor;
        self.next_cursor += 1;
        self.chunks.push_back((cursor, chunk));
        while self.chunks.len() > self.capacity {
            if let Some((_, bytes)) = self.chunks.pop_front() {
                self.modes.advance(&bytes);
            }
        }
        cursor
    }

    pub(crate) fn next_cursor(&self) -> u64 {
        self.next_cursor
    }

    pub(crate) fn start_cursor(&self) -> u64 {
        self.chunks
            .front()
            .map(|(cursor, _)| *cursor)
            .unwrap_or(self.next_cursor)
    }

    fn recovery(&self, expected: u64) -> OutputRecovery {
        let start = self.start_cursor();
        OutputRecovery {
            retained_from: expected.max(start),
            to: self.next_cursor,
            checkpoint: (expected < start).then(|| self.modes.prefix()),
            chunks: self
                .chunks
                .iter()
                .skip_while(|(cursor, _)| *cursor < expected)
                .map(|(_, chunk)| chunk.clone())
                .collect(),
        }
    }

    pub(crate) fn snapshot(&self) -> Vec<(u64, Vec<u8>)> {
        let mut chunks: Vec<_> = self.chunks.iter().cloned().collect();
        if let Some((_, first)) = chunks.first_mut() {
            let mut prefix = self.modes.prefix();
            if !prefix.is_empty() {
                prefix.append(first);
                *first = prefix;
            }
        }
        chunks
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClaudeElicitation {
    Dialog,
    Url,
    Ambiguous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimePromptKind {
    Permission,
    Elicitation,
    ClaudeElicitation(ClaudeElicitation),
}

impl RuntimePromptKind {
    pub(crate) fn is_elicitation(self) -> bool {
        !matches!(self, Self::Permission)
    }

    pub(crate) fn attention_reason(self) -> Option<crate::session_types::AttentionReason> {
        match self {
            Self::Permission => Some(crate::session_types::AttentionReason::Approval),
            Self::Elicitation
            | Self::ClaudeElicitation(ClaudeElicitation::Dialog | ClaudeElicitation::Url) => {
                Some(crate::session_types::AttentionReason::Question)
            }
            Self::ClaudeElicitation(ClaudeElicitation::Ambiguous) => None,
        }
    }

    pub(crate) fn for_notification(
        harness: &str,
        previous: Option<Self>,
        notification: &str,
    ) -> Self {
        if harness != "claude-code" {
            return Self::from_notification_type(notification);
        }
        let next = match notification {
            "permission_prompt" => Self::Permission,
            "elicitation_dialog" => Self::ClaudeElicitation(ClaudeElicitation::Dialog),
            "elicitation_url_dialog" => Self::ClaudeElicitation(ClaudeElicitation::Url),
            _ => unreachable!("prompt notification was validated"),
        };
        // No request IDs exist. A repeated or mixed unresolved prompt involving
        // an elicitation cannot be matched safely by a subsequent clear.
        if previous.is_some_and(Self::is_elicitation)
            || (previous.is_some() && next.is_elicitation())
        {
            Self::ClaudeElicitation(ClaudeElicitation::Ambiguous)
        } else {
            next
        }
    }

    pub(crate) fn from_notification_type(notification_type: &str) -> Self {
        match notification_type {
            "permission_prompt" => Self::Permission,
            "elicitation_dialog" | "elicitation_url_dialog" => Self::Elicitation,
            _ => unreachable!("prompt type is validated before runtime state is updated"),
        }
    }
}

#[cfg(test)]
#[derive(Debug)]
enum EvaluationWriterFault {
    Panic,
    Reject,
}
#[cfg(test)]
struct EvaluationWriterFaultConfig {
    kind: EvaluationWriterFault,
    retained: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
}
#[cfg(test)]
impl std::fmt::Debug for EvaluationWriterFaultConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("EvaluationWriterFaultConfig")
            .field(&self.kind)
            .finish()
    }
}

#[cfg(test)]
impl Write for EvaluationWriterFault {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Panic => panic!("synthetic PTY writer panic"),
            Self::Reject => Ok(0),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartupFault {
    PtyOpen,
    TerminalReader,
    TerminalWriter,
}

/// A plan the tool printed, resolved where the tool worked then.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PrintedPlan {
    pub(crate) document: crate::metadata::PlanReference,
    /// Its branch then. Another branch must not list it.
    pub(crate) branch: Option<crate::branch_documents::Identity>,
    /// Where the session was. The plan is dropped if that has changed.
    pub(crate) cwd: String,
    pub(crate) binding: Option<crate::session_location::WorktreeBinding>,
}

/// What has happened to the session's plan so far. A plan printed earlier must
/// not undo it: saved at once, it would have come first.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PlanMarks {
    /// The plan was set or cleared.
    pub(crate) decided: u64,
    /// The agent named a plan itself.
    pub(crate) reported: u64,
}

/// Printed plans waiting to be saved, in the order they first appeared: the
/// first one becomes the session's plan.
#[derive(Debug, Default)]
pub(crate) struct PrintedPlans {
    /// Each with the marks at its latest print.
    waiting: std::collections::VecDeque<(PrintedPlan, PlanMarks)>,
    pub(crate) marks: PlanMarks,
    /// Whether a task is saving them.
    pub(crate) saving: bool,
}

impl PrintedPlans {
    const MAX: usize = 32;

    /// A redraw prints the same plan again and again. It keeps its place.
    pub(crate) fn printed(&mut self, plan: PrintedPlan) {
        let mut waiting = self.waiting.iter_mut();
        if let Some((_, marks)) = waiting.find(|(waiting, _)| *waiting == plan) {
            *marks = self.marks;
            return;
        }
        if self.waiting.len() >= Self::MAX {
            tracing::warn!("too many printed plan paths are waiting; ignored the latest");
            return;
        }
        self.waiting.push_back((plan, self.marks));
    }

    pub(crate) fn stop(&mut self) {
        self.waiting.clear();
        self.saving = false;
    }

    /// The next plan to save. Ends the saving when there is none.
    pub(crate) fn next(&mut self) -> Option<(PrintedPlan, PlanMarks)> {
        let next = self.waiting.pop_front();
        self.saving = next.is_some();
        next
    }

    /// Puts back a plan that could not be saved, ahead of later ones.
    pub(crate) fn failed(&mut self, plan: (PrintedPlan, PlanMarks)) {
        let again = self
            .waiting
            .iter()
            .position(|(waiting, _)| *waiting == plan.0);
        // A later print of the same plan has the newer marks.
        let again = again.and_then(|place| self.waiting.remove(place));
        self.waiting.push_front(again.unwrap_or(plan));
    }
}

#[derive(Debug)]
pub(crate) struct SessionRuntime {
    waiter_state: Option<Arc<std::sync::atomic::AtomicU16>>,
    #[cfg(test)]
    driver_release: Option<Arc<tokio::sync::Notify>>,
    #[cfg(test)]
    startup_fault: Option<StartupFault>,
    #[cfg(test)]
    evaluation_driver_abort: Option<tokio::task::AbortHandle>,
    #[cfg(test)]
    evaluation_writer_fault: Option<EvaluationWriterFaultConfig>,
    pub(crate) evaluation_revocation:
        Option<crate::taskmaster::publication_lifecycle::RuntimeRevocation>,
    pub(crate) runtime_instance_id: String,
    run_generation: RuntimeGeneration,
    startup_spawned: bool,
    #[cfg(all(test, unix))]
    instruction_fixture: Option<Arc<super::worktree_instructions::testing::RuntimeFixture>>,
    pub(crate) worktree_instruction_request: Option<super::worktree_instructions::LaunchRequest>,
    pub(crate) managed_worktree_root: Option<String>,
    pub(crate) claude_command_digest: Option<String>,
    pub(crate) native_approval: Option<super::codex_approval_application::NativeApprovalState>,
    #[cfg(test)]
    pub(crate) native_diagnostic: Option<super::codex_approval_application::DiagnosticSink>,
    #[cfg(test)]
    native_observer_pause: Option<tokio::sync::watch::Sender<bool>>,
    #[cfg(test)]
    diagnostic_cleanup: Option<tokio::sync::watch::Receiver<bool>>,
    pub(crate) terminal_status_active: bool,
    /// Fixed at launch. Only a verified development Claude runtime sets this.
    pub(crate) claude_native: bool,
    /// Counts reported statuses, so a retried save never replaces a newer one.
    pub(crate) terminal_status_sequence: u64,
    pub(crate) terminal_color: Option<super::terminal_color::TerminalColorBinding>,
    pub(crate) terminal_status_profile: Option<super::terminal_status::Profile>,
    pub(crate) terminal_status_request: Option<super::terminal_status_launch::LaunchRequest>,
    #[cfg(test)]
    pub(crate) terminal_status_fixture: bool,
    pub(crate) attention_owner: super::observed_status::AttentionOwner,
    pub(crate) control_tx: mpsc::Sender<RuntimeCommand>,
    // One active input owner and one bounded waiter across attachments and
    // approved requests. The owner retains both through accepted bookkeeping.
    pub(crate) input_gate: Arc<tokio::sync::Mutex<()>>,
    pub(crate) input_slots: Arc<tokio::sync::Semaphore>,
    #[cfg(test)]
    pub(crate) input_owner_diagnostics: Arc<InputOwnerDiagnostics>,
    pub(crate) output_tx: broadcast::Sender<RuntimeEvent>,
    pub(crate) replay: ReplayBuffer,
    pub(crate) attachment_generation: u64,
    pub(crate) attached_generation: Option<u64>,
    pub(crate) last_rows: u16,
    pub(crate) last_cols: u16,
    resize_closed: bool,
    terminal_size_persist: Arc<Mutex<TerminalSizePersistQueue>>,
    // Ingestion-time hard-wrap reassembly state (ADR 0065): a chunk-final row
    // that filled the terminal width waits here for its continuation row and
    // is flushed into output_buffer at runtime exit.
    pub(crate) pending_wrap_prefix: Option<String>,
    pub(crate) input_generation: u64,
    /// The latest line that answered a prompt whose summary must stay. SQL
    /// decides this after `input_generation` was assigned.
    pub(crate) summary_kept_by_input: Option<u64>,
    /// Completed lines whose topic was sent to SQL.
    pub(crate) topic_lines: u64,
    /// Conversation resets submitted to a SQL workspace.
    pub(crate) topic_resets: u64,
    /// The label epoch of the latest title saved in a SQL workspace.
    pub(crate) titled_epoch: u64,
    /// Plan paths the tool printed that a SQL workspace has not saved yet.
    /// The task that saves them keeps them after this runtime is gone.
    pub(crate) printed_plans: Arc<Mutex<PrintedPlans>>,
    /// When the latest input answered in its SQL lane was accepted.
    pub(crate) answered_in_lane_at: Option<DateTime<Utc>>,
    pub(crate) accepted_input_at: Option<DateTime<Utc>>,
    pub(crate) committed_input_at: Option<DateTime<Utc>>,
    pub(crate) committed_input_sequence: u64,
    pub(crate) active_prompt_kind: Option<RuntimePromptKind>,
    pub(crate) last_hook_attention_at: Option<DateTime<Utc>>,
    pub(crate) hook_receipt_sequence: u64,
    pub(crate) last_hook_attention_sequence: Option<u64>,
    pub(crate) prompt_tuple_clear_pending: bool,
    pub(crate) prompt_tuple_clear_retry_scheduled: bool,
    pub(crate) usage_limit_latched_at: Option<DateTime<Utc>>,
    pub(crate) usage_limit_evidence: Option<crate::session_types::UsageLimitEvidence>,
    #[cfg(test)]
    pub(super) claude_jobs: Option<super::claude_jobs::Jobs>,
    pub(crate) claude_background: super::claude_background::ClaudeBackground,
    pub(crate) next_prompt: crate::next_prompt::PromptSlot<Arc<crate::next_prompt::Pending>>,
    pub(crate) peon_output_revision: u64,
    pub(crate) min_peon_output_revision: u64,
    /// Output revision whose Peon write was skipped, and how many times in a row.
    peon_skipped_writes: Option<(u64, u8)>,
    pub(crate) peon_output_capture: Option<peon::PeonOutputCapture>,
    output_recency_reader: Option<Arc<crate::metadata::session_reader::SessionReader>>,
    workspace_lease: Option<std::sync::Weak<crate::workspace_runtime::WorkspaceLease>>,
    last_output_persisted_at: Option<tokio::time::Instant>,
    pending_output_at: Option<String>,
    output_flush_scheduled: bool,
    // In-memory monotonic interactive activity and idle-Active auto-archive
    // warning state (ADR 0124). Never persisted in session-state/<id>.json so
    // PTY hot paths perform zero disk writes and avoid sessionActionToken churn.
    pub(crate) last_interactive_at: DateTime<Utc>,
    pub(crate) auto_archive_warned_at: Option<DateTime<Utc>>,
    pub(crate) auto_archive_scheduled_at: Option<DateTime<Utc>>,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum InputOwnerStage {
    Idle = 0,
    InputGateAcquired = 1,
    PreparationEntered = 2,
    PreparationExited = 3,
    WriterAckReceived = 4,
    BookkeepingWaitingForProjection = 5,
    BookkeepingValidatingRuntime = 6,
    BookkeepingApplyingEffects = 7,
    BookkeepingExited = 8,
    InputGateReleased = 9,
    BookkeepingArmingUsageRecheck = 10,
    BookkeepingCollectingInput = 11,
    BookkeepingMarkingWorking = 12,
    BookkeepingCheckingLabelReset = 13,
    BookkeepingWaitingForLabelEpoch = 14,
    BookkeepingRecordingTopic = 15,
    BookkeepingQueueingLabel = 16,
    BookkeepingFinalizingIdentityReset = 17,
}

#[cfg(test)]
impl InputOwnerStage {
    fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::InputGateAcquired,
            2 => Self::PreparationEntered,
            3 => Self::PreparationExited,
            4 => Self::WriterAckReceived,
            5 => Self::BookkeepingWaitingForProjection,
            6 => Self::BookkeepingValidatingRuntime,
            7 => Self::BookkeepingApplyingEffects,
            8 => Self::BookkeepingExited,
            9 => Self::InputGateReleased,
            10 => Self::BookkeepingArmingUsageRecheck,
            11 => Self::BookkeepingCollectingInput,
            12 => Self::BookkeepingMarkingWorking,
            13 => Self::BookkeepingCheckingLabelReset,
            14 => Self::BookkeepingWaitingForLabelEpoch,
            15 => Self::BookkeepingRecordingTopic,
            16 => Self::BookkeepingQueueingLabel,
            17 => Self::BookkeepingFinalizingIdentityReset,
            _ => Self::Idle,
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum InputGateHolder {
    None = 0,
    TerminalInputOwner = 1,
}

#[cfg(test)]
impl InputGateHolder {
    fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::TerminalInputOwner,
            _ => Self::None,
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InputOwnerDiagnosticsSnapshot {
    pub(crate) stage: InputOwnerStage,
    pub(crate) holder: InputGateHolder,
    pub(crate) writer_ack_received: bool,
    pub(crate) bookkeeping_entered: bool,
    pub(crate) bookkeeping_exited: bool,
}

#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct InputOwnerDiagnostics {
    stage: std::sync::atomic::AtomicU8,
    holder: std::sync::atomic::AtomicU8,
    writer_ack_received: std::sync::atomic::AtomicBool,
    bookkeeping_entered: std::sync::atomic::AtomicBool,
    bookkeeping_exited: std::sync::atomic::AtomicBool,
}

#[cfg(test)]
impl InputOwnerDiagnostics {
    pub(crate) fn begin_owner(&self) {
        self.writer_ack_received
            .store(false, std::sync::atomic::Ordering::Release);
        self.bookkeeping_entered
            .store(false, std::sync::atomic::Ordering::Release);
        self.bookkeeping_exited
            .store(false, std::sync::atomic::Ordering::Release);
        self.holder.store(
            InputGateHolder::TerminalInputOwner as u8,
            std::sync::atomic::Ordering::Release,
        );
        self.stage.store(
            InputOwnerStage::InputGateAcquired as u8,
            std::sync::atomic::Ordering::Release,
        );
    }

    pub(crate) fn set_stage(&self, stage: InputOwnerStage) {
        self.stage
            .store(stage as u8, std::sync::atomic::Ordering::Release);
    }

    pub(crate) fn mark_writer_ack(&self) {
        self.writer_ack_received
            .store(true, std::sync::atomic::Ordering::Release);
        self.set_stage(InputOwnerStage::WriterAckReceived);
    }

    pub(crate) fn mark_bookkeeping_entered(&self) {
        self.bookkeeping_entered
            .store(true, std::sync::atomic::Ordering::Release);
        self.set_stage(InputOwnerStage::BookkeepingWaitingForProjection);
    }

    pub(crate) fn mark_bookkeeping_exited(&self) {
        self.bookkeeping_exited
            .store(true, std::sync::atomic::Ordering::Release);
        self.set_stage(InputOwnerStage::BookkeepingExited);
    }

    pub(crate) fn release_owner(&self) {
        self.holder.store(
            InputGateHolder::None as u8,
            std::sync::atomic::Ordering::Release,
        );
        self.set_stage(InputOwnerStage::InputGateReleased);
    }

    pub(crate) fn snapshot(&self) -> InputOwnerDiagnosticsSnapshot {
        InputOwnerDiagnosticsSnapshot {
            stage: InputOwnerStage::from_u8(self.stage.load(std::sync::atomic::Ordering::Acquire)),
            holder: InputGateHolder::from_u8(
                self.holder.load(std::sync::atomic::Ordering::Acquire),
            ),
            writer_ack_received: self
                .writer_ack_received
                .load(std::sync::atomic::Ordering::Acquire),
            bookkeeping_entered: self
                .bookkeeping_entered
                .load(std::sync::atomic::Ordering::Acquire),
            bookkeeping_exited: self
                .bookkeeping_exited
                .load(std::sync::atomic::Ordering::Acquire),
        }
    }
}

impl SessionRuntime {
    pub(crate) fn live(rows: u16, cols: u16) -> (Self, mpsc::Receiver<RuntimeCommand>) {
        let (control_tx, control_rx) = mpsc::channel(CONTROL_CHANNEL_CAPACITY);
        let (output_tx, _) = broadcast::channel(256);
        (
            Self {
                #[cfg(test)]
                evaluation_driver_abort: None,
                #[cfg(test)]
                evaluation_writer_fault: None,
                #[cfg(test)]
                startup_fault: None,
                waiter_state: None,
                #[cfg(test)]
                driver_release: None,
                evaluation_revocation: None,
                runtime_instance_id: uuid::Uuid::new_v4().to_string(),
                run_generation: next_runtime_generation(),
                startup_spawned: false,
                #[cfg(all(test, unix))]
                instruction_fixture: None,
                worktree_instruction_request: None,
                managed_worktree_root: None,
                claude_command_digest: None,
                attention_owner: super::observed_status::AttentionOwner::default(),
                terminal_status_active: false,
                claude_native: false,
                terminal_status_sequence: 0,
                terminal_color: None,
                terminal_status_profile: None,
                terminal_status_request: None,
                #[cfg(test)]
                terminal_status_fixture: false,
                native_approval: None,
                #[cfg(test)]
                native_diagnostic: None,
                #[cfg(test)]
                native_observer_pause: None,
                #[cfg(test)]
                diagnostic_cleanup: None,
                control_tx,
                input_gate: Arc::new(tokio::sync::Mutex::new(())),
                input_slots: Arc::new(tokio::sync::Semaphore::new(2)),
                #[cfg(test)]
                input_owner_diagnostics: Arc::new(InputOwnerDiagnostics::default()),
                output_tx,
                replay: ReplayBuffer::new(DEFAULT_REPLAY_CAPACITY),
                attachment_generation: 0,
                attached_generation: None,
                last_rows: rows,
                last_cols: cols,
                resize_closed: false,
                terminal_size_persist: Arc::new(Mutex::new(TerminalSizePersistQueue::default())),
                pending_wrap_prefix: None,
                input_generation: 0,
                summary_kept_by_input: None,
                topic_lines: 0,
                topic_resets: 0,
                titled_epoch: 0,
                printed_plans: Arc::default(),
                answered_in_lane_at: None,
                accepted_input_at: None,
                committed_input_at: None,
                committed_input_sequence: 0,
                active_prompt_kind: None,
                last_hook_attention_at: None,
                hook_receipt_sequence: 0,
                last_hook_attention_sequence: None,
                prompt_tuple_clear_pending: false,
                prompt_tuple_clear_retry_scheduled: false,
                usage_limit_latched_at: None,
                usage_limit_evidence: None,
                #[cfg(test)]
                claude_jobs: None,
                claude_background: Default::default(),
                next_prompt: Default::default(),
                peon_output_revision: 0,
                min_peon_output_revision: 0,
                peon_skipped_writes: None,
                peon_output_capture: None,
                output_recency_reader: None,
                workspace_lease: None,
                last_output_persisted_at: None,
                pending_output_at: None,
                output_flush_scheduled: false,
                last_interactive_at: Utc::now(),
                auto_archive_warned_at: None,
                auto_archive_scheduled_at: None,
            },
            control_rx,
        )
    }

    /// Peon skipped the write for output up to `revision`. Returns whether the same
    /// output may be tried again. Only a few tries are allowed, so a failure that never
    /// clears cannot keep sending the same terminal output to the provider.
    pub(crate) fn peon_write_skipped(&mut self, revision: u64) -> bool {
        let attempts = match self.peon_skipped_writes {
            Some((skipped, attempts)) if skipped == revision => attempts.saturating_add(1),
            _ => 1,
        };
        self.peon_skipped_writes = Some((revision, attempts));
        attempts < PEON_SKIPPED_WRITE_ATTEMPTS
    }

    pub(crate) fn peon_write_settled(&mut self) {
        self.peon_skipped_writes = None;
    }

    #[cfg(test)]
    pub(crate) fn detached(rows: u16, cols: u16) -> Self {
        Self::live(rows, cols).0
    }

    pub(crate) fn record_interactive_activity(&mut self, at: DateTime<Utc>) -> bool {
        if at > self.last_interactive_at {
            self.last_interactive_at = at;
        }
        self.clear_auto_archive_warning()
    }

    pub(crate) fn clear_auto_archive_warning(&mut self) -> bool {
        let had_warning =
            self.auto_archive_warned_at.is_some() || self.auto_archive_scheduled_at.is_some();
        self.auto_archive_warned_at = None;
        self.auto_archive_scheduled_at = None;
        had_warning
    }

    pub(crate) fn set_auto_archive_warning(
        &mut self,
        warned_at: DateTime<Utc>,
        scheduled_at: DateTime<Utc>,
    ) {
        self.auto_archive_warned_at = Some(warned_at);
        self.auto_archive_scheduled_at = Some(scheduled_at);
    }

    pub(crate) fn auto_archive_warning(&self) -> Option<crate::session_types::AutoArchiveWarning> {
        let warned_at = self.auto_archive_warned_at?;
        let scheduled_at = self.auto_archive_scheduled_at?;
        Some(crate::session_types::AutoArchiveWarning {
            warned_at: warned_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
            scheduled_at: scheduled_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
        })
    }

    #[cfg(test)]
    pub(crate) fn detached_test() -> Self {
        Self::detached(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS)
    }

    pub(crate) fn run_generation(&self) -> RuntimeGeneration {
        self.run_generation
    }

    pub(crate) fn commands_closed(&self) -> bool {
        self.resize_closed || self.control_tx.is_closed()
    }

    pub(crate) fn identity(&self) -> RuntimeIdentity {
        RuntimeIdentity {
            runtime_instance_id: self.runtime_instance_id.clone(),
            run_generation: self.run_generation,
        }
    }

    pub(crate) fn bind_workspace_lease(
        &mut self,
        lease: Option<&Arc<crate::workspace_runtime::WorkspaceLease>>,
    ) {
        self.workspace_lease = lease.map(Arc::downgrade);
    }

    pub(crate) fn matches_workspace_lease(
        &self,
        lease: &Arc<crate::workspace_runtime::WorkspaceLease>,
    ) -> bool {
        self.workspace_lease
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
            .is_some_and(|binding| Arc::ptr_eq(&binding, lease))
    }

    pub(crate) fn matches_identity(&self, identity: &RuntimeIdentity) -> bool {
        self.runtime_instance_id == identity.runtime_instance_id
            && self.run_generation == identity.run_generation
    }

    pub(crate) fn mark_startup_spawned(&mut self) {
        self.startup_spawned = true;
    }

    pub(crate) fn startup_spawned(&self) -> bool {
        self.startup_spawned
    }

    #[cfg(test)]
    pub(crate) fn attached_generation(&self) -> Option<u64> {
        self.attached_generation
    }

    #[cfg(test)]
    pub(crate) fn last_size(&self) -> (u16, u16) {
        (self.last_rows, self.last_cols)
    }

    /// Which store the session is saved in, without the workspace lock.
    pub(crate) fn is_saved_in_sql(&self) -> bool {
        self.output_recency_reader.as_ref().is_some_and(|reader| {
            reader.storage() == crate::metadata::session_storage::SessionStorage::ActivatedSql
        })
    }
    pub(crate) fn bind_output_recency_store(
        &mut self,
        reader: Arc<crate::metadata::session_reader::SessionReader>,
    ) {
        if self
            .output_recency_reader
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &reader))
        {
            return;
        }
        self.output_recency_reader = Some(reader);
        // Pending output from the retired store must not follow the new store.
        self.pending_output_at = None;
        self.output_flush_scheduled = false;
    }

    pub(crate) fn rebind_output_recency_store(
        &mut self,
        reader: &Arc<crate::metadata::session_reader::SessionReader>,
    ) {
        if self
            .output_recency_reader
            .as_ref()
            .is_some_and(|current| current.root() == reader.root())
        {
            self.bind_output_recency_store(reader.clone());
        }
    }

    pub(crate) fn output_recency_target(
        &self,
        id: &str,
    ) -> Option<crate::session_application::OutputRecencyTarget> {
        Some(crate::session_application::OutputRecencyTarget {
            id: id.to_owned(),
            generation: self.run_generation,
            reader: self.output_recency_reader.clone()?,
        })
    }

    fn owns_output_recency(
        &self,
        target: &crate::session_application::OutputRecencyTarget,
    ) -> bool {
        self.run_generation == target.generation
            && self
                .output_recency_reader
                .as_ref()
                .is_some_and(|reader| Arc::ptr_eq(reader, &target.reader))
    }

    fn record_output_recency(
        &mut self,
        timestamp: String,
        now: tokio::time::Instant,
    ) -> Option<String> {
        self.pending_output_at = Some(timestamp);
        // A scheduled flush owns the pending timestamp even if its deadline
        // has passed while the blocking worker waits to run.
        if self.output_flush_scheduled {
            return None;
        }
        let due = self
            .last_output_persisted_at
            .is_none_or(|previous| now.duration_since(previous) >= OUTPUT_RECENCY_PERSIST_INTERVAL);
        if due {
            self.flush_output_recency(now)
        } else {
            None
        }
    }

    fn flush_output_recency(&mut self, now: tokio::time::Instant) -> Option<String> {
        self.output_flush_scheduled = false;
        let timestamp = self.pending_output_at.take()?;
        self.last_output_persisted_at = Some(now);
        Some(timestamp)
    }

    fn schedule_output_recency_flush(
        &mut self,
        now: tokio::time::Instant,
    ) -> Option<std::time::Duration> {
        if self.pending_output_at.is_none() || self.output_flush_scheduled {
            return None;
        }
        self.output_flush_scheduled = true;
        let due_at = self
            .last_output_persisted_at
            .expect("pending output has a prior persistence")
            + OUTPUT_RECENCY_PERSIST_INTERVAL;
        Some(due_at.saturating_duration_since(now))
    }
}

enum DriverEvent {
    Output(DriverOutput),
    ReaderClosed,
}

struct DriverOutput {
    data: Vec<u8>,
    #[cfg(all(test, unix))]
    read_at: std::time::Instant,
}

impl DriverEvent {
    fn output(data: Vec<u8>) -> Self {
        Self::Output(DriverOutput {
            data,
            #[cfg(all(test, unix))]
            read_at: std::time::Instant::now(),
        })
    }
}

type ChildExitResult = Result<ExitStatus, String>;

fn should_finalize_driver_exit(
    child_exit: Option<&ChildExitResult>,
    reader_drain_finished: bool,
    reader_events_pending: bool,
) -> bool {
    child_exit.is_some() && reader_drain_finished && !reader_events_pending
}

fn should_receive_driver_events(
    pending_persist_batch_count: usize,
    child_exit_observed: bool,
    reader_drain_finished: bool,
) -> bool {
    pending_persist_batch_count < DRIVER_EVENT_BUFFER_CAPACITY
        || (child_exit_observed && reader_drain_finished)
}

fn output_recency_timestamp(data: &[u8], timestamp: String) -> Option<String> {
    (!data.is_empty()).then_some(timestamp)
}

fn persist_pending_output_recency(
    state: &Arc<AppState>,
    target: crate::session_application::OutputRecencyTarget,
) {
    let timestamp = state
        .sessions
        .lock()
        .unwrap()
        .get_mut(&target.id)
        .filter(|handle| handle.runtime.owns_output_recency(&target))
        .and_then(|handle| {
            handle
                .runtime
                .flush_output_recency(tokio::time::Instant::now())
        });
    if let Some(timestamp) = timestamp {
        crate::session_application::SessionApplication::new(state.clone())
            .persist_output_recency(target, timestamp);
    }
}

fn make_driver_event_channel() -> (mpsc::Sender<DriverEvent>, mpsc::Receiver<DriverEvent>) {
    mpsc::channel(DRIVER_EVENT_BUFFER_CAPACITY)
}

fn make_child_exit_channel() -> (
    mpsc::UnboundedSender<ChildExitResult>,
    mpsc::UnboundedReceiver<ChildExitResult>,
) {
    mpsc::unbounded_channel()
}

fn make_persist_channel() -> (
    mpsc::Sender<Vec<crate::metadata::TerminalOutputRecord>>,
    mpsc::Receiver<Vec<crate::metadata::TerminalOutputRecord>>,
) {
    mpsc::channel(PERSIST_QUEUE_CAPACITY)
}

fn partial_persist_flush_end(buffer: &[u8]) -> usize {
    let mut first_continuation = MAX_PARTIAL_PERSIST_BYTES;
    while first_continuation > MAX_PARTIAL_PERSIST_BYTES.saturating_sub(3)
        && buffer[first_continuation - 1] & 0b1100_0000 == 0b1000_0000
    {
        first_continuation -= 1;
    }

    let lead = first_continuation - 1;
    let expected_len = match buffer[lead] {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 1,
    };
    if expected_len > MAX_PARTIAL_PERSIST_BYTES - lead {
        lead
    } else {
        MAX_PARTIAL_PERSIST_BYTES
    }
}

// The retained suffix has already been searched for newlines by the previous
// call. Scan just the appended bytes and keep the prefix for record framing.
#[cfg(test)]
fn drain_persist_records(
    buffer: &mut Vec<u8>,
    data: &[u8],
) -> Vec<crate::metadata::TerminalOutputRecord> {
    drain_persist_records_with_ends(buffer, data).0
}

/// Drains terminated rows and bounded 64 KiB partial flushes from `buffer +
/// data`, also returning each record's exclusive end offset in the pre-drain
/// combined buffer so live capacity boundaries can map accurately across both
/// newline-framed rows and partial flushes.
fn drain_persist_records_with_ends(
    buffer: &mut Vec<u8>,
    data: &[u8],
) -> (Vec<crate::metadata::TerminalOutputRecord>, Vec<usize>) {
    let prefix_len = buffer.len();
    buffer.extend_from_slice(data);
    let mut records = Vec::new();
    let mut ends = Vec::new();
    let mut consumed = 0;

    for (offset, &byte) in buffer[prefix_len..].iter().enumerate() {
        if byte != b'\n' {
            continue;
        }
        let newline = prefix_len + offset;
        let line = &buffer[consumed..=newline];
        let (end, delimiter) = if line.ends_with(b"\r\n") {
            (line.len() - 2, "\r\n")
        } else {
            (line.len() - 1, "\n")
        };
        records.push(crate::metadata::TerminalOutputRecord::raw(
            String::from_utf8_lossy(&line[..end]).into_owned(),
            delimiter,
        ));
        consumed = newline + 1;
        ends.push(consumed);
    }

    while buffer.len() - consumed > MAX_PARTIAL_PERSIST_BYTES {
        let flush_end = consumed + partial_persist_flush_end(&buffer[consumed..]);
        records.push(crate::metadata::TerminalOutputRecord::raw(
            String::from_utf8_lossy(&buffer[consumed..flush_end]).into_owned(),
            "",
        ));
        consumed = flush_end;
        ends.push(consumed);
    }

    if consumed != 0 {
        buffer.drain(..consumed);
    }
    (records, ends)
}

fn slice_combined_lossy(old_prefix: &[u8], data: &[u8], start: usize, end: usize) -> String {
    if end <= start {
        return String::new();
    }
    let prefix_len = old_prefix.len();
    if end <= prefix_len {
        String::from_utf8_lossy(&old_prefix[start..end]).into_owned()
    } else if start >= prefix_len {
        String::from_utf8_lossy(&data[start - prefix_len..end - prefix_len]).into_owned()
    } else {
        let mut combined = Vec::with_capacity(end - start);
        combined.extend_from_slice(&old_prefix[start..]);
        combined.extend_from_slice(&data[..end - prefix_len]);
        String::from_utf8_lossy(&combined).into_owned()
    }
}

fn record_delimiter(record: &crate::metadata::TerminalOutputRecord) -> String {
    match record {
        crate::metadata::TerminalOutputRecord::Raw { delimiter, .. } => delimiter.clone(),
        _ => "\n".to_string(),
    }
}

fn strip_cursor_back_prefix(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("\x1b[")?;
    let end = rest.find('D')?;
    let digits = &rest[..end];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(&rest[end + 1..])
}

fn strip_styled_antigravity_verb<'a>(text: &'a str, verbs: &[&str]) -> Option<&'a str> {
    let rest = text
        .strip_prefix("\x1b[1;33m")
        .or_else(|| text.strip_prefix("\x1b[33;1m"))?;
    for verb in verbs {
        if let Some(after) = rest
            .strip_prefix(verb)
            .and_then(|s| s.strip_prefix("\x1b[m "))
        {
            return Some(after);
        }
    }
    None
}

// Match only a finished native command/tool row, never plain prose or a spinner.
fn antigravity_command_row(row: &crate::metadata::TerminalOutputRecord) -> bool {
    let crate::metadata::TerminalOutputRecord::Raw { text, delimiter } = row else {
        return false;
    };
    if delimiter.is_empty() {
        return false;
    }
    let after_verb = if let Some(after_dot) = text.strip_prefix("\x1b[32m●\x1b[m ") {
        strip_styled_antigravity_verb(
            after_dot,
            &[
                "Ran",
                "Read",
                "Edited",
                "Created",
                "Deleted",
                "Searched",
                "Spawned",
                "Scheduled",
            ],
        )
    } else if let Some(after_cursor) = strip_cursor_back_prefix(text) {
        strip_styled_antigravity_verb(after_cursor, &["Ran"])
    } else {
        None
    };
    let Some(rest) = after_verb else {
        return false;
    };
    let detail = if let Some((count, tail)) = rest.split_once(' ') {
        if count.parse::<u32>().ok().is_some_and(|n| n >= 1) {
            if let Some((noun, detail)) = tail.split_once(' ') {
                let valid_noun = matches!(
                    noun,
                    "command"
                        | "commands"
                        | "file"
                        | "files"
                        | "subagent"
                        | "subagents"
                        | "timer"
                        | "timers"
                );
                if valid_noun {
                    detail
                } else {
                    rest
                }
            } else {
                rest
            }
        } else {
            rest
        }
    } else {
        rest
    };
    detail.starts_with("\x1b[37m(")
}

fn flush_pending_wrap(handle: &mut crate::SessionHandle) {
    if let Some(prefix) = handle.runtime.pending_wrap_prefix.take() {
        handle.runtime.next_prompt.clear();
        handle.runtime.peon_output_revision = handle.output_buffer.push(prefix);
    }
}

fn publish_peon_records(
    handle: &mut crate::SessionHandle,
    records: &[crate::metadata::TerminalOutputRecord],
) {
    for line in reassemble_peon_records(
        &mut handle.runtime.pending_wrap_prefix,
        records,
        handle.runtime.last_cols,
    ) {
        handle.runtime.next_prompt.clear();
        handle.runtime.peon_output_revision = handle.output_buffer.push(line);
    }
}

fn reassemble_peon_records(
    pending: &mut Option<String>,
    records: &[crate::metadata::TerminalOutputRecord],
    cols: u16,
) -> Vec<String> {
    let mut output = Vec::with_capacity(records.len());
    for record in records {
        let row = record.text().trim().to_string();
        output.extend(peon::rejoin_hard_wrapped_rows_streaming(
            pending,
            &[row],
            cols,
        ));
        // Empty delimiters mark bounded partial byte chunks, not physical
        // terminal rows. Codex redraws can produce only these chunks forever;
        // publish the held prefix now instead of waiting for a short row.
        if matches!(record, crate::metadata::TerminalOutputRecord::Raw { delimiter, .. } if delimiter.is_empty())
        {
            if let Some(prefix) = pending.take() {
                output.push(prefix);
            }
        }
    }
    output
}

#[derive(Clone, Copy)]
pub(crate) enum AttachmentRefusal {
    Unavailable,
    IncompatibleColorReply,
}

#[cfg(test)]
pub(crate) fn claim_attachment(state: &Arc<AppState>, id: &str) -> Option<AttachmentClaim> {
    claim_renderer_attachment(state, id, false).ok()
}

pub(crate) fn claim_renderer_attachment(
    state: &Arc<AppState>,
    id: &str,
    supports_managed_color_replies: bool,
) -> Result<AttachmentClaim, AttachmentRefusal> {
    let mut sessions = state.sessions.lock().unwrap();
    let handle = sessions.get_mut(id).ok_or(AttachmentRefusal::Unavailable)?;
    if !supports_managed_color_replies
        && handle
            .runtime
            .terminal_color
            .is_some_and(|color| color.reply_palette.is_some())
    {
        return Err(AttachmentRefusal::IncompatibleColorReply);
    }
    let status = handle.info.status.as_str();
    let lifecycle_phase = handle.info.lifecycle_phase.as_str();
    if matches!(status, "killed" | "ended" | "error")
        || matches!(lifecycle_phase, "ending" | "ended")
        || handle.runtime.attached_generation.is_some()
    {
        return Err(AttachmentRefusal::Unavailable);
    }
    handle.runtime.attachment_generation += 1;
    let generation = handle.runtime.attachment_generation;
    handle.runtime.attached_generation = Some(generation);
    handle.terminal_attached = true;
    let events = handle.runtime.output_tx.subscribe();
    let replay_from = handle.runtime.replay.start_cursor();
    let replay_to = handle.runtime.replay.next_cursor();
    let replay_chunks = handle.runtime.replay.snapshot();
    Ok(AttachmentClaim {
        runtime_identity: handle.runtime.identity(),
        generation,
        terminal_color: handle.runtime.terminal_color,
        replay_from,
        replay_to,
        replay_chunks,
        events,
    })
}

pub(crate) fn recover_attachment_output(
    state: &AppState,
    id: &str,
    runtime_identity: &RuntimeIdentity,
    generation: u64,
    expected: u64,
) -> Option<OutputRecovery> {
    let sessions = state.sessions.lock().unwrap();
    let runtime = &sessions.get(id)?.runtime;
    // The latest generation also identifies the attachment draining output
    // after runtime exit has cleared the interactive claim.
    if !runtime.matches_identity(runtime_identity)
        || runtime.attachment_generation != generation
        || expected > runtime.replay.next_cursor()
    {
        return None;
    }
    Some(runtime.replay.recovery(expected))
}

pub(crate) fn release_attachment(
    state: &Arc<AppState>,
    id: &str,
    runtime_identity: &RuntimeIdentity,
    generation: u64,
) {
    let mut sessions = state.sessions.lock().unwrap();
    let Some(handle) = sessions.get_mut(id) else {
        return;
    };
    if handle.runtime.matches_identity(runtime_identity)
        && handle.runtime.attached_generation == Some(generation)
    {
        handle.runtime.attached_generation = None;
        handle.terminal_attached = false;
    }
}

/// An exact ordinary stop snapshot; it never creates or opens evaluation authority.
pub(crate) struct CapturedRuntimeStop {
    pub(crate) identity: RuntimeIdentity,
    revocation: Option<crate::taskmaster::publication_lifecycle::RuntimeRevocation>,
    kill: tokio::sync::watch::Sender<bool>,
}
impl CapturedRuntimeStop {
    pub(crate) fn capture(handle: &crate::SessionHandle) -> Self {
        Self {
            identity: handle.runtime.identity(),
            revocation: handle.runtime.evaluation_revocation.clone(),
            kill: handle.kill_tx.clone(),
        }
    }
    pub(crate) fn close(&self) {
        if let Some(handle) = &self.revocation {
            handle.close();
        }
    }
    /// Signal the captured sender after the caller has revalidated its handle
    /// under the sessions guard. Revocation must already be closed off-guard.
    pub(crate) fn signal_current(&self, handle: &crate::SessionHandle) -> Result<(), ()> {
        if !handle.runtime.matches_identity(&self.identity) {
            return Err(());
        }
        if let Some(owner) = handle.runtime.report_revoker(&self.identity) {
            owner.close();
        }
        self.kill.send_replace(true);
        Ok(())
    }
    pub(crate) fn signal(&self, state: &AppState, id: &str) -> Result<(), ()> {
        let sessions = state.sessions.lock().unwrap();
        self.signal_current(sessions.get(id).ok_or(())?)
    }
}

pub(crate) fn send_runtime_kill(
    state: &AppState,
    id: &str,
    expected: Option<&RuntimeIdentity>,
) -> Result<(), ()> {
    // As before, terminal kill does not wait for unrelated workspace I/O.
    // Exact identity is revalidated under sessions after the separate cutoff.
    let captured = {
        let sessions = state.sessions.lock().unwrap();
        let handle = sessions.get(id).ok_or(())?;
        if expected.is_some_and(|identity| !handle.runtime.matches_identity(identity)) {
            return Err(());
        }
        CapturedRuntimeStop::capture(handle)
    };
    let _ = state
        .peon
        .evaluation_capture
        .revoke_session(id, Some(&captured.identity));
    captured.close();
    captured.signal(state, id)
}

/// Backstop only; primary runtime owners retain their exact carrier across awaits.
pub(crate) fn close_runtime_generation(
    state: &AppState,
    id: &str,
    expected: Option<RuntimeGeneration>,
) -> Option<RuntimeIdentity> {
    let captured = {
        let sessions = state.sessions.lock().unwrap();
        let handle = sessions
            .get(id)
            .filter(|h| expected.is_none_or(|g| h.runtime.run_generation() == g))?;
        CapturedRuntimeStop::capture(handle)
    };
    // Terminal cutoff must discard Ready capture bytes before finalization;
    // the exact runtime identity protects a replacement from stale cleanup.
    let _ = state
        .peon
        .evaluation_capture
        .revoke_session(id, Some(&captured.identity));
    captured.close();
    Some(captured.identity)
}

#[cfg(test)]
pub(crate) async fn send_runtime_command(
    state: &Arc<AppState>,
    id: &str,
    command: RuntimeCommand,
) -> Result<(), ()> {
    if matches!(command, RuntimeCommand::Kill) {
        return send_runtime_kill(state, id, None);
    }
    let tx = {
        let sessions = state.sessions.lock().unwrap();
        sessions.get(id).ok_or(())?.runtime.control_tx.clone()
    };
    tx.send(command).await.map_err(|_| ())
}

#[cfg(test)]
pub(crate) async fn send_runtime_input(
    state: &Arc<AppState>,
    id: &str,
    data: String,
) -> Result<(), ()> {
    let tx = {
        let sessions = state.sessions.lock().unwrap();
        sessions
            .get(id)
            .map(|handle| handle.runtime.control_tx.clone())
    }
    .ok_or(())?;
    send_runtime_input_to_sender(&tx, data).await
}

#[cfg(test)]
pub(crate) async fn send_runtime_input_to_sender(
    tx: &mpsc::Sender<RuntimeCommand>,
    data: String,
) -> Result<(), ()> {
    let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel();
    tx.send(RuntimeCommand::Input {
        data,
        accepted: Some(accepted_tx),
    })
    .await
    .map_err(|_| ())?;
    accepted_rx.await.map_err(|_| ())?
}

fn apply_runtime_size_to_state(state: &Arc<AppState>, id: &str, rows: u16, cols: u16) -> bool {
    let mut sessions = state.sessions.lock().unwrap();
    sessions.get_mut(id).is_some_and(|handle| {
        let changed = handle.runtime.last_rows != rows || handle.runtime.last_cols != cols;
        handle.runtime.last_rows = rows;
        handle.runtime.last_cols = cols;
        changed
    })
}

// Terminal-size persistence can block on metadata I/O. Keep it off the PTY
// driver so output ingestion continues even when the workspace is slow.
fn completed_terminal_size_persist() -> TerminalSizePersistCompletion {
    let (completion, receiver) = tokio::sync::watch::channel(TerminalSizePersistState {
        generation: 0,
        result: Some(Ok(())),
    });
    drop(completion);
    TerminalSizePersistCompletion {
        target_generation: 0,
        receiver,
    }
}

fn enqueue_terminal_size_persist(
    queue: &Arc<Mutex<TerminalSizePersistQueue>>,
    size: (u16, u16),
) -> Option<(
    u64,
    tokio::sync::watch::Receiver<TerminalSizePersistState>,
    bool,
)> {
    let mut queue = queue.lock().unwrap();
    if queue.durable_size == Some(size) && (!queue.running || queue.target_size == Some(size)) {
        return None;
    }
    if queue.running && queue.target_size == Some(size) {
        return Some((queue.generation, queue.completion.subscribe(), false));
    }
    queue.generation = queue
        .generation
        .checked_add(1)
        .expect("terminal-size persistence generation exhausted");
    queue.target_size = Some(size);
    let start_worker = !queue.running;
    queue.running = true;
    Some((queue.generation, queue.completion.subscribe(), start_worker))
}

fn spawn_terminal_size_persist_worker(
    state: Arc<AppState>,
    id: String,
    queue: Arc<Mutex<TerminalSizePersistQueue>>,
) {
    tokio::spawn(async move {
        loop {
            let generation = queue.lock().unwrap().generation;
            let persist_state = state.clone();
            let persist_id = id.clone();
            let result = tokio::task::spawn_blocking(move || {
                crate::session_application::SessionApplication::new(persist_state)
                    .persist_terminal_size_with_snapshot(&persist_id, false)
            })
            .await;
            let (persistence_result, persisted_size) = match result {
                Ok(Some(size)) => (Ok(()), Some(size)),
                Ok(None) => (Ok(()), None),
                Err(_) => {
                    tracing::warn!("terminal-size persistence task failed");
                    (Err(()), None)
                }
            };

            let mut queue = queue.lock().unwrap();
            if queue.generation != generation {
                continue;
            }
            queue.running = false;
            if let Some(size) = persisted_size {
                queue.durable_size = Some(size);
            }
            queue.completion.send_replace(TerminalSizePersistState {
                generation,
                result: Some(persistence_result),
            });
            break;
        }
    });
}

fn schedule_terminal_size_persist(
    state: &Arc<AppState>,
    id: &str,
    rows: u16,
    cols: u16,
) -> TerminalSizePersistCompletion {
    let queue = state
        .sessions
        .lock()
        .unwrap()
        .get(id)
        .map(|handle| handle.runtime.terminal_size_persist.clone());
    let Some(queue) = queue else {
        return completed_terminal_size_persist();
    };
    let Some((generation, completion_receiver, start_worker)) =
        enqueue_terminal_size_persist(&queue, (cols, rows))
    else {
        return completed_terminal_size_persist();
    };
    if start_worker {
        spawn_terminal_size_persist_worker(state.clone(), id.to_string(), queue);
    }
    TerminalSizePersistCompletion {
        target_generation: generation,
        receiver: completion_receiver,
    }
}

#[cfg(test)]
pub(crate) async fn update_runtime_size(
    state: &Arc<AppState>,
    id: &str,
    rows: u16,
    cols: u16,
) -> Result<(), ()> {
    let tx = {
        let sessions = state.sessions.lock().unwrap();
        let handle = sessions.get(id).ok_or(())?;
        if handle.runtime.resize_closed {
            return Err(());
        }
        handle.runtime.control_tx.clone()
    };
    let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel();
    tx.send(RuntimeCommand::Resize {
        rows,
        cols,
        accepted: Some(accepted_tx),
    })
    .await
    .map_err(|_| ())?;
    let mut persistence = accepted_rx.await.map_err(|_| ())??;
    persistence.wait().await?;
    Ok(())
}

/// Applies a terminal resize without making the terminal socket wait for the
/// metadata write. The runtime still schedules and coalesces that write; this
/// path only separates PTY ordering from metadata lock latency.
pub(crate) async fn apply_runtime_size_without_waiting_for_persistence(
    state: &Arc<AppState>,
    id: &str,
    rows: u16,
    cols: u16,
) -> Result<(), ()> {
    if rows == 0 || cols == 0 {
        return Err(());
    }
    let tx = {
        let sessions = state.sessions.lock().unwrap();
        let handle = sessions.get(id).ok_or(())?;
        if handle.runtime.resize_closed {
            return Err(());
        }
        handle.runtime.control_tx.clone()
    };
    let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel();
    tx.send(RuntimeCommand::Resize {
        rows,
        cols,
        accepted: Some(accepted_tx),
    })
    .await
    .map_err(|_| ())?;
    let _persistence = accepted_rx.await.map_err(|_| ())??;
    Ok(())
}

fn reject_startup_command(command: RuntimeCommand) {
    if let RuntimeCommand::Input {
        accepted: Some(accepted),
        ..
    } = command
    {
        let _ = accepted.send(Err(()));
    }
}

fn buffer_startup_command(
    pending_commands: &mut Vec<RuntimeCommand>,
    pending_input_bytes: &mut usize,
    command: RuntimeCommand,
) {
    if pending_commands.len() >= CONTROL_CHANNEL_CAPACITY {
        reject_startup_command(command);
        return;
    }
    if let RuntimeCommand::Input { data, .. } = &command {
        let Some(next_input_bytes) = pending_input_bytes.checked_add(data.len()) else {
            reject_startup_command(command);
            return;
        };
        if next_input_bytes > STARTUP_PENDING_INPUT_BYTES {
            reject_startup_command(command);
            return;
        }
        *pending_input_bytes = next_input_bytes;
    }
    pending_commands.push(command);
}

fn apply_startup_resize(
    state: &Arc<AppState>,
    session_id: &str,
    initial_size: &mut PtySize,
    rows: u16,
    cols: u16,
    accepted: Option<tokio::sync::oneshot::Sender<Result<TerminalSizePersistCompletion, ()>>>,
) {
    initial_size.rows = rows;
    initial_size.cols = cols;
    apply_runtime_size_to_state(state, session_id, rows, cols);
    let persistence = schedule_terminal_size_persist(state, session_id, rows, cols);
    if let Some(accepted) = accepted {
        let _ = accepted.send(Ok(persistence));
    }
}

async fn capture_startup_runtime_state(
    state: &Arc<AppState>,
    session_id: &str,
    control_rx: &mut mpsc::Receiver<RuntimeCommand>,
    mut initial_size: PtySize,
) -> (PtySize, Vec<RuntimeCommand>) {
    let mut pending_commands = Vec::new();
    let mut pending_input_bytes: usize = 0;
    let deadline = tokio::time::Instant::now() + INITIAL_RESIZE_GRACE;

    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }

        match tokio::time::timeout(remaining, control_rx.recv()).await {
            Ok(Some(RuntimeCommand::Resize {
                rows,
                cols,
                accepted,
            })) => {
                apply_startup_resize(state, session_id, &mut initial_size, rows, cols, accepted);
                break;
            }
            Ok(Some(command)) => {
                buffer_startup_command(&mut pending_commands, &mut pending_input_bytes, command);
            }
            Ok(None) | Err(_) => break,
        }
    }

    (initial_size, pending_commands)
}

/// Applies an exit callback only while its runtime generation still owns the
/// session ID. Marking the handle as ending first prevents resume admission
/// from replacing it while the remaining runtime-owned side tables are
/// cleared and output recency is flushed.
pub(crate) async fn handle_runtime_exit(
    state: &Arc<AppState>,
    id: &str,
    generation: RuntimeGeneration,
    status: &str,
) -> bool {
    close_runtime_generation(state, id, Some(generation));
    state.updates.sessions_changed();
    let saved_in_sql = state
        .sessions
        .lock()
        .unwrap()
        .get(id)
        .filter(|handle| handle.runtime.run_generation() == generation)
        .map(|handle| handle.runtime.is_saved_in_sql());
    let grace = match saved_in_sql {
        // Lines accepted before the exit are saved first.
        Some(true) => crate::session_application::EXIT_GRACE,
        Some(false) => EXIT_STATUS_TRANSITION_GRACE,
        None => return false,
    };

    // A user-initiated kill may already have moved this same generation to
    // `ending`. The driver still owns cleanup and finalization in that case;
    // only a generation mismatch makes the callback stale.
    if tokio::time::timeout(
        grace,
        set_session_status_for_generation(state, id, generation, status),
    )
    .await
    .is_err()
    {
        // The transition updates the in-memory phase before it waits for the
        // workspace metadata lock. Let the PTY lifecycle finish once that
        // generation is visibly ending; the blocking metadata operation stays
        // detached and completes when the lock becomes available.
        let (transition_started, marked_ending) = {
            let mut sessions = state.sessions.lock().unwrap();
            let Some(handle) = sessions
                .get_mut(id)
                .filter(|handle| handle.runtime.run_generation() == generation)
            else {
                return false;
            };
            match handle.info.lifecycle_phase.as_str() {
                "ending" => (true, false),
                "ended" => (false, false),
                _ => {
                    // The transition can time out before it reaches the session
                    // lock, for example while another status transition owns the
                    // global transition mutex. Establish this generation's
                    // in-memory ending phase here so the finalizer can still run;
                    // when the detached transition resumes, it can persist the
                    // terminal metadata without moving this handle out of ending.
                    crate::runtime::observed_status::mark_handle_ending(
                        handle,
                        crate::workspace_runtime::iso_now(),
                    );
                    sessions.refresh_live_membership(id);
                    (true, true)
                }
            }
        };
        if !transition_started {
            tracing::warn!(
                "session exit status transition exceeded its grace without an active generation"
            );
            return false;
        }
        if marked_ending {
            let final_size_state = state.clone();
            let final_size_id = id.to_string();
            tokio::task::spawn_blocking(move || {
                crate::session_application::SessionApplication::new(final_size_state)
                    .persist_terminal_size(&final_size_id, true);
            });
        }
        tracing::warn!(
            "session exit metadata transition is still waiting; continuing runtime finalization"
        );
    }
    let runtime_identity = {
        let mut sessions = state.sessions.lock().unwrap();
        let Some(handle) = sessions.get_mut(id).filter(|handle| {
            handle.runtime.run_generation() == generation && handle.info.lifecycle_phase == "ending"
        }) else {
            return false;
        };
        handle.runtime.attached_generation = None;
        handle.runtime.terminal_color = None;
        handle.terminal_attached = false;
        // ADR 0065: no further rows can arrive once the runtime exits, so a
        // held full-width row must join the logical buffer view before the
        // ending finalizer reads it.
        flush_pending_wrap(handle);
        handle.runtime.identity()
    };
    crate::session_application::SessionApplication::new(state.clone())
        .clear_ended_session_tracking_for_runtime(id, &runtime_identity);
    let recency_state = state.clone();
    let recency_id = id.to_owned();
    let final_recency = tokio::task::spawn_blocking(move || {
        let target = recency_state
            .sessions
            .lock()
            .unwrap()
            .get(&recency_id)
            .filter(|h| h.runtime.run_generation() == generation)
            .and_then(|h| h.runtime.output_recency_target(&recency_id));
        if let Some(target) = target {
            persist_pending_output_recency(&recency_state, target);
        }
    });
    if tokio::time::timeout(EXIT_STATUS_TRANSITION_GRACE, final_recency)
        .await
        .is_err()
    {
        // An admitted persistence task retains its original ownership after timeout.
        tracing::warn!(
            "output-recency persistence is still waiting; continuing runtime finalization"
        );
    }
    schedule_session_ending_finalization(
        state.clone(),
        id.to_string(),
        generation,
        status.to_string(),
    );
    true
}

/// Aborts a child that crossed the PTY-spawn boundary but could not finish
/// startup. A delete may already have moved this same generation to `ending`;
/// in that case the normal terminal finalizer owns its durable completion.
/// Other setup failures still return to their HTTP handler's existing error
/// transition, and must not clean up a replacement generation's side tables.
fn abort_post_spawn_startup(
    state: &Arc<AppState>,
    id: &str,
    generation: RuntimeGeneration,
    child: &mut dyn portable_pty::Child,
) -> bool {
    close_runtime_generation(state, id, Some(generation));
    let _ = child.kill();
    let _ = child.wait();

    let Some((lifecycle_phase, runtime_identity)) = state
        .sessions
        .lock()
        .unwrap()
        .get(id)
        .filter(|handle| handle.runtime.run_generation() == generation)
        .map(|handle| {
            (
                handle.info.lifecycle_phase.clone(),
                handle.runtime.identity(),
            )
        })
    else {
        return false;
    };
    crate::session_application::SessionApplication::new(state.clone())
        .clear_ended_session_tracking_for_runtime(id, &runtime_identity);
    if lifecycle_phase != "ending" {
        return false;
    }
    schedule_session_ending_finalization(
        state.clone(),
        id.to_string(),
        generation,
        "killed".to_string(),
    );
    true
}

fn startup_generation_is_ending(state: &AppState, id: &str, generation: RuntimeGeneration) -> bool {
    state.sessions.lock().unwrap().get(id).is_none_or(|handle| {
        handle.runtime.run_generation() != generation
            || matches!(handle.info.lifecycle_phase.as_str(), "ending" | "ended")
    })
}

#[cfg(all(test, unix))]
fn wait_for_color_child_exit(
    child: &mut dyn portable_pty::Child,
    child_exited: Option<&AtomicBool>,
) -> ChildExitResult {
    let result = child.wait().map_err(|error| error.to_string());
    if let Some(exited) = child_exited {
        exited.store(true, Ordering::Release);
    }
    result
}

#[cfg(all(test, unix))]
fn can_dispatch_color_reply(
    state: &AppState,
    id: &str,
    generation: RuntimeGeneration,
    stop: &tokio::sync::watch::Receiver<bool>,
    reader_closed: &AtomicBool,
    child_exited: Option<&AtomicBool>,
) -> bool {
    let owns_runtime = state.sessions.try_lock().is_ok_and(|sessions| {
        sessions.get(id).is_some_and(|handle| {
            handle.runtime.run_generation() == generation
                && handle.info.lifecycle == "alive"
                && handle.info.lifecycle_phase == "active"
        })
    });
    owns_runtime
        && !reader_closed.load(Ordering::Acquire)
        && child_exited.is_some_and(|exited| !exited.load(Ordering::Acquire))
        && !*stop.borrow()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeObserverFailure {
    ServerExited,
    RuntimeUnavailable,
}

enum NativeObserverSnapshot {
    Json(super::codex_approval_application::ObservationSnapshot),
    Sql(
        Arc<crate::session_application::sql_writes::SessionWrites>,
        crate::session_application::sql_writes::SqlObservationSnapshot,
    ),
}
impl NativeObserverSnapshot {
    fn root(&self) -> &str {
        match self {
            Self::Json(snapshot) => &snapshot.root,
            Self::Sql(_, snapshot) => snapshot.root(),
        }
    }
}

struct NativeObserverControl {
    #[cfg(test)]
    storage_error: tokio::sync::watch::Receiver<Option<Arc<crate::session_store::StoreError>>>,
    stop: tokio::sync::watch::Sender<bool>,
    failed: tokio::sync::watch::Receiver<Option<NativeObserverFailure>>,
    task: Option<tokio::task::JoinHandle<()>>,
    cancelled: Arc<AtomicBool>,
}

enum NativeObserverIteration {
    Continue,
    Stop,
    Failed(NativeObserverFailure),
}

struct NativeObserverLoopContext {
    state: Arc<AppState>,
    id: String,
    generation: u64,
    sql: Option<Arc<crate::session_application::sql_writes::SessionWrites>>,
    cancellation: Arc<AtomicBool>,
    storage_errors: tokio::sync::watch::Sender<Option<Arc<crate::session_store::StoreError>>>,
}

impl NativeObserverLoopContext {
    #[cfg(test)]
    fn register_test_pause_control(&self) -> tokio::sync::watch::Receiver<bool> {
        let (pause_tx, pause_rx) = tokio::sync::watch::channel(false);
        if let Some(handle) = self.state.sessions.lock().unwrap().get_mut(&self.id) {
            handle.runtime.native_observer_pause = Some(pause_tx);
        }
        pause_rx
    }

    #[cfg(test)]
    fn sync_test_pause(
        &self,
        native: &mut super::codex_native::OwnedNativeRuntime,
        pause_rx: &mut tokio::sync::watch::Receiver<bool>,
        was_paused: &mut bool,
    ) -> bool {
        let paused = *pause_rx.borrow_and_update();
        let entered_pause = paused && !*was_paused;
        let disconnected = entered_pause && native.disconnect_observer();
        if let Some(handle) = self.state.sessions.lock().unwrap().get_mut(&self.id) {
            if entered_pause {
                if let Some(tracker) = handle.runtime.native_approval.as_mut() {
                    tracker.diagnostic_disconnect();
                }
            }
            if let Some(sink) = &handle.runtime.native_diagnostic {
                let mut metrics = sink.lock().unwrap();
                metrics.observer_paused = paused;
                metrics.observer_disconnects += u64::from(disconnected);
            }
        }
        *was_paused = paused;
        paused
    }

    async fn capture_sql_snapshot(
        &self,
        sql: &Arc<crate::session_application::sql_writes::SessionWrites>,
    ) -> Result<Option<NativeObserverSnapshot>, ()> {
        let capture_state = self.state.clone();
        let capture_id = self.id.clone();
        let generation = self.generation;
        let available = tokio::task::spawn_blocking(move || {
            capture_state.workspace.lock().unwrap().is_some()
                && !startup_generation_is_ending(&capture_state, &capture_id, generation)
        })
        .await
        .map_err(|_| ())?;
        if !available {
            return Err(());
        }
        match sql
            .begin_native_observation(self.id.clone(), self.generation, self.cancellation.clone())
            .await
        {
            Ok(Some(snapshot)) => {
                self.note_storage(None);
                Ok(Some(NativeObserverSnapshot::Sql(sql.clone(), snapshot)))
            }
            Ok(None) | Err(crate::session_store::StoreError::Conflict) => Ok(None),
            Err(error) => {
                self.note_storage(Some(error));
                Ok(None)
            }
        }
    }

    /// The observer polls, so it warns once for each run of failures.
    fn note_storage(&self, error: Option<crate::session_store::StoreError>) {
        self.storage_errors.send_if_modified(|noted| {
            if error.is_some() && noted.is_none() {
                tracing::warn!("could not save Codex's native state");
            }
            let changed = noted.is_some() || error.is_some();
            *noted = error.map(Arc::new);
            changed
        });
    }

    async fn capture_json_snapshot(&self) -> Result<Option<NativeObserverSnapshot>, ()> {
        let capture_state = self.state.clone();
        let capture_id = self.id.clone();
        let generation = self.generation;
        let capture_cancelled = self.cancellation.clone();
        tokio::task::spawn_blocking(move || {
            if capture_state.workspace.lock().unwrap().is_none()
                || startup_generation_is_ending(&capture_state, &capture_id, generation)
            {
                return Err(());
            }
            Ok(super::codex_approval_application::begin_observation(
                &capture_state,
                &capture_id,
                generation,
                &capture_cancelled,
            )
            .map(NativeObserverSnapshot::Json))
        })
        .await
        .unwrap_or(Err(()))
    }

    async fn capture_snapshot(&self) -> Result<Option<NativeObserverSnapshot>, ()> {
        match &self.sql {
            Some(sql) => self.capture_sql_snapshot(sql).await,
            None => self.capture_json_snapshot().await,
        }
    }

    async fn apply_observation(
        &self,
        snapshot: NativeObserverSnapshot,
        result: Result<super::codex_native::NativeObservation, super::codex_native::NativeError>,
    ) {
        match snapshot {
            NativeObserverSnapshot::Json(snapshot) => {
                let apply_state = self.state.clone();
                let apply_id = self.id.clone();
                let apply_cancelled = self.cancellation.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    super::codex_approval_application::finish_observation(
                        &apply_state,
                        &apply_id,
                        snapshot,
                        result,
                        &apply_cancelled,
                    )
                })
                .await;
            }
            NativeObserverSnapshot::Sql(sql, snapshot) => {
                match sql.finish_native_observation(snapshot, result).await {
                    Ok(_) => self.note_storage(None),
                    Err(crate::session_store::StoreError::Conflict) => {}
                    Err(error) => self.note_storage(Some(error)),
                }
            }
        }
    }

    async fn run_iteration(
        &self,
        native: &mut super::codex_native::OwnedNativeRuntime,
        stop_rx: &mut tokio::sync::watch::Receiver<bool>,
        #[cfg(test)] pause_rx: &mut tokio::sync::watch::Receiver<bool>,
        #[cfg(test)] was_paused: &mut bool,
    ) -> NativeObserverIteration {
        #[cfg(test)]
        let paused = self.sync_test_pause(native, pause_rx, was_paused);
        let snapshot = tokio::select! { biased;
            _ = stop_rx.changed() => return NativeObserverIteration::Stop,
            snapshot = self.capture_snapshot() => snapshot,
        };
        let snapshot = match snapshot {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => return NativeObserverIteration::Continue,
            Err(()) => {
                return NativeObserverIteration::Failed(NativeObserverFailure::RuntimeUnavailable);
            }
        };
        #[cfg(test)]
        if paused {
            return NativeObserverIteration::Continue;
        }
        // Fence and independent hook revision were captured BEFORE
        // the first awaited RPC; PTY input/output never awaits it.
        let result = tokio::select! { biased;
            _ = stop_rx.changed() => return NativeObserverIteration::Stop,
            result = native.observe(snapshot.root()) => result,
        };
        if *stop_rx.borrow() {
            return NativeObserverIteration::Stop;
        }
        tokio::select! { biased;
            _ = stop_rx.changed() => return NativeObserverIteration::Stop,
            _ = self.apply_observation(snapshot, result) => {}
        }
        NativeObserverIteration::Continue
    }
}

async fn run_native_observer_loop(
    context: NativeObserverLoopContext,
    mut native: super::codex_native::OwnedNativeRuntime,
    mut stop_rx: tokio::sync::watch::Receiver<bool>,
    failed_tx: tokio::sync::watch::Sender<Option<NativeObserverFailure>>,
    #[cfg(test)] mut pause_rx: tokio::sync::watch::Receiver<bool>,
) {
    #[cfg(test)]
    let mut was_paused = false;
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(100));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! { biased;
            _ = stop_rx.changed() => break,
            _ = interval.tick() => {}
        }
        if *stop_rx.borrow() {
            break;
        }
        if !native.is_alive() {
            let _ = failed_tx.send(Some(NativeObserverFailure::ServerExited));
            break;
        }
        match context
            .run_iteration(
                &mut native,
                &mut stop_rx,
                #[cfg(test)]
                &mut pause_rx,
                #[cfg(test)]
                &mut was_paused,
            )
            .await
        {
            NativeObserverIteration::Continue => {}
            NativeObserverIteration::Stop => break,
            NativeObserverIteration::Failed(failure) => {
                let _ = failed_tx.send(Some(failure));
                break;
            }
        }
    }
    // TUI and app-server exits can race. Observe liveness after the
    // loop stops but before owner shutdown can turn an unexpected
    // server exit into an ordinary, intentional cleanup.
    if !native.is_alive() {
        let _ = failed_tx.send(Some(NativeObserverFailure::ServerExited));
    }
    native.shutdown().await;
}

impl NativeObserverControl {
    fn start_sql(
        state: Arc<AppState>,
        id: String,
        generation: u64,
        native: super::codex_native::OwnedNativeRuntime,
        writes: Arc<crate::session_application::sql_writes::SessionWrites>,
    ) -> Result<Self, crate::session_store::StoreError> {
        if !writes.native_matches_state(&state) {
            return Err(crate::session_store::StoreError::Conflict);
        }
        Ok(Self::start(state, id, generation, native, Some(writes)))
    }
    fn start(
        state: Arc<AppState>,
        id: String,
        generation: u64,
        native: super::codex_native::OwnedNativeRuntime,
        sql: Option<Arc<crate::session_application::sql_writes::SessionWrites>>,
    ) -> Self {
        let (stop, stop_rx) = tokio::sync::watch::channel(false);
        let (failed_tx, failed) = tokio::sync::watch::channel(None);
        let (storage_errors, _storage_error) = tokio::sync::watch::channel(None);
        let cancelled = Arc::new(AtomicBool::new(false));
        let context = NativeObserverLoopContext {
            state,
            id,
            generation,
            sql,
            cancellation: cancelled.clone(),
            storage_errors,
        };
        #[cfg(test)]
        let pause_rx = context.register_test_pause_control();
        let task = tokio::spawn(run_native_observer_loop(
            context,
            native,
            stop_rx,
            failed_tx,
            #[cfg(test)]
            pause_rx,
        ));
        Self {
            #[cfg(test)]
            storage_error: _storage_error,
            stop,
            failed,
            task: Some(task),
            cancelled,
        }
    }

    async fn shutdown(&mut self) -> Option<NativeObserverFailure> {
        self.cancelled.store(true, Ordering::Release);
        let _ = self.stop.send(true);
        if let Some(mut task) = self.task.take() {
            if tokio::time::timeout(std::time::Duration::from_secs(3), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
            }
        }
        *self.failed.borrow_and_update()
    }
}
impl Drop for NativeObserverControl {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        let _ = self.stop.send(true);
    }
}

async fn stop_native_startup(native: &mut Option<super::codex_native::OwnedNativeRuntime>) {
    if let Some(native) = native.as_mut() {
        native.shutdown().await;
    }
    *native = None;
}

fn initial_prompt_command(prompt: &str) -> RuntimeCommand {
    RuntimeCommand::Input {
        // Match terminal Enter; LF can insert a newline in coding-tool editors.
        data: format!("{prompt}\r"),
        accepted: None,
    }
}

// Codex, OpenCode, and Claude Code enable bracketed paste after configuring terminal input.
// Sending before that can lose input or turn CR into LF in the cooked PTY.
// Keep the initial paste and its Enter ahead of subsequently queued commands.
const INITIAL_EDITOR_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
// Quiet-time gap between the paste-enable escape and the paste itself, and
// between the paste write and its Enter (Codex's burst suppression lasts
// 120ms).
const INITIAL_EDITOR_SETTLE: std::time::Duration = std::time::Duration::from_millis(200);
// OpenCode's TUI enables bracketed paste ~0.1s after spawn but starts reading
// input only with its first real render ~1.1s in; everything written in
// between is silently discarded (not echoed, not submitted, no session
// created). Require a floor after paste-enable so quiet startup output cannot
// fire the paste inside that dead window. Measured against OpenCode v2.0.32.
const INITIAL_EDITOR_OPENCODE_PASTE_SETTLE: std::time::Duration =
    std::time::Duration::from_millis(1500);
// Claude Code enables bracketed paste ~0.3s after spawn but discards input
// written for a while afterwards (measured against Claude Code 2.1.292:
// writes <=0.5s after paste-enable vanish, >=0.6s arrive). Use the same
// conservative floor as OpenCode.
const INITIAL_EDITOR_CLAUDE_PASTE_SETTLE: std::time::Duration =
    std::time::Duration::from_millis(1500);

// Whitespace-free, lowercase text of Claude Code's trust chooser (cursor
// movement replaces its spaces, so compare with whitespace removed).
const CLAUDE_TRUST_PROMPT_MARKER: &str = "itrustthisfolder";

fn skip_csi_sequence(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    for n in chars.by_ref() {
        if ('@'..='~').contains(&n) {
            break;
        }
    }
}

fn skip_osc_sequence(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while let Some(n) = chars.next() {
        if n == '\x07' || (n == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
            break;
        }
    }
}

fn skip_escape_sequence(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    match chars.next() {
        Some('[') => skip_csi_sequence(chars),
        Some(']') => skip_osc_sequence(chars),
        _ => {}
    }
}

fn strip_terminal_escapes(data: &[u8]) -> String {
    let text = String::from_utf8_lossy(data);
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => skip_escape_sequence(&mut chars),
            c if c.is_whitespace() || c.is_control() => {}
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

fn initial_editor_paste_settle(harness: Option<&str>) -> std::time::Duration {
    match harness {
        Some("opencode") => INITIAL_EDITOR_OPENCODE_PASTE_SETTLE,
        Some("claude-code") => INITIAL_EDITOR_CLAUDE_PASTE_SETTLE,
        _ => INITIAL_EDITOR_SETTLE,
    }
}

struct InitialEditorPrompt {
    prompt: String,
    phase: InitialEditorPromptPhase,
    marker: [u8; 8],
    paste_enabled: bool,
    paste_settle: std::time::Duration,
    timeout: tokio::time::Instant,
    submitted: Option<tokio::sync::oneshot::Receiver<Result<(), ()>>>,
    paste_result: Option<tokio::sync::oneshot::Receiver<Result<(), ()>>>,
    submission_accepted: bool,
    work_signal: Option<PendingWorkSignal>,
    qualifying_work_output: bool,
    work_utf8: Vec<u8>,
    startup_grace_ends_at: tokio::time::Instant,
    /// Hold delivery while a first-run trust chooser owns the terminal.
    hold_for_trust_prompt: bool,
    awaiting_trust_decision: bool,
    screen_tail: String,
}

enum InitialEditorPromptPhase {
    Waiting(tokio::time::Instant),
    WritingPaste,
    Submit(tokio::time::Instant),
    Complete,
}

impl InitialEditorPrompt {
    fn new(
        prompt: String,
        now: tokio::time::Instant,
        startup_grace_ends_at: tokio::time::Instant,
        paste_settle: std::time::Duration,
    ) -> Self {
        let timeout = now + INITIAL_EDITOR_TIMEOUT;
        Self {
            prompt,
            phase: InitialEditorPromptPhase::Waiting(timeout),
            marker: [0; 8],
            paste_enabled: false,
            paste_settle,
            timeout,
            submitted: None,
            paste_result: None,
            submission_accepted: false,
            work_signal: None,
            qualifying_work_output: false,
            work_utf8: Vec::new(),
            startup_grace_ends_at,
            hold_for_trust_prompt: false,
            awaiting_trust_decision: false,
            screen_tail: String::new(),
        }
    }

    /// Claude Code asks "Is this a project you trust?" in untrusted folders.
    /// That chooser also enables bracketed paste, defaults to "No, exit", and
    /// would take our Enter as the user's decision, so never deliver into it.
    fn with_trust_prompt_hold(mut self) -> Self {
        self.hold_for_trust_prompt = true;
        self
    }

    fn observe_trust_prompt(&mut self, data: &[u8]) {
        let visible = strip_terminal_escapes(data);
        self.screen_tail.push_str(&visible);
        let excess = self.screen_tail.len().saturating_sub(256);
        if excess > 0 {
            let cut = (excess..).find(|i| self.screen_tail.is_char_boundary(*i));
            self.screen_tail
                .drain(..cut.unwrap_or(self.screen_tail.len()));
        }
        if self.screen_tail.contains(CLAUDE_TRUST_PROMPT_MARKER) {
            self.awaiting_trust_decision = true;
        }
    }

    fn observe_output(&mut self, data: &[u8], now: tokio::time::Instant) {
        if matches!(self.phase, InitialEditorPromptPhase::Complete) {
            // The child can answer before the writer completion wins select.
            // Retain only echo-filtered work evidence, not terminal output;
            // acceptance decides whether this evidence may affect metadata.
            let output = decode_output_chunk(&mut self.work_utf8, data);
            if let Some(signal) = &mut self.work_signal {
                // No activity window expires while acceptance is outstanding.
                // The externally visible finite window starts on acceptance.
                signal.expires_at = now + WORK_SIGNAL_WINDOW;
            }
            self.qualifying_work_output |=
                consume_pending_work_signal(&mut self.work_signal, &output, now);
            return;
        }
        if !matches!(self.phase, InitialEditorPromptPhase::Waiting(_)) {
            return;
        }
        if self.hold_for_trust_prompt {
            self.observe_trust_prompt(data);
        }
        for byte in data {
            self.marker.rotate_left(1);
            self.marker[7] = *byte;
            if &self.marker == b"\x1b[?2004h" {
                self.paste_enabled = true;
            } else if &self.marker == b"\x1b[?2004l" {
                self.paste_enabled = false;
                if self.awaiting_trust_decision {
                    // The chooser tore down: the user decided. Give the real
                    // editor a fresh startup bound and wait for its own
                    // paste-enable before delivering.
                    self.awaiting_trust_decision = false;
                    self.screen_tail.clear();
                    self.timeout = now + INITIAL_EDITOR_TIMEOUT;
                }
            }
        }
        self.phase = InitialEditorPromptPhase::Waiting(if self.paste_enabled {
            (now + self.paste_settle).min(self.timeout)
        } else {
            self.timeout
        });
    }

    fn deadline(&self) -> Option<tokio::time::Instant> {
        if self.awaiting_trust_decision {
            // The user's trust decision has no deadline.
            return None;
        }
        match self.phase {
            InitialEditorPromptPhase::Waiting(at) | InitialEditorPromptPhase::Submit(at) => {
                Some(at)
            }
            _ => None,
        }
    }

    fn pending(&self) -> bool {
        !matches!(self.phase, InitialEditorPromptPhase::Complete)
    }

    fn next_command(
        &mut self,
        now: tokio::time::Instant,
        output_pending: bool,
    ) -> Option<RuntimeCommand> {
        // Recheck the reader queue after a timer or unrelated branch wakes
        // us. Already queued output must reset quiet-time readiness first.
        // The hard startup bound still applies under continuous output.
        if self.awaiting_trust_decision {
            return None;
        }
        if output_pending && now < self.timeout {
            return None;
        }
        if now < self.deadline()? {
            return None;
        }
        let data = match self.phase {
            InitialEditorPromptPhase::Waiting(_) if self.paste_enabled => {
                self.phase = InitialEditorPromptPhase::WritingPaste;
                format!("\x1b[200~{}\x1b[201~", self.prompt)
            }
            InitialEditorPromptPhase::Waiting(_) => {
                // Preserve plain-input compatibility for overrides/wrappers
                // that never enable paste mode; never leave startup blocked.
                self.phase = InitialEditorPromptPhase::Complete;
                format!("{}\r", self.prompt)
            }
            InitialEditorPromptPhase::Submit(_) => {
                self.phase = InitialEditorPromptPhase::Complete;
                "\r".into()
            }
            _ => return None,
        };
        let accepted = if matches!(self.phase, InitialEditorPromptPhase::Complete) {
            let (accepted, submitted) = tokio::sync::oneshot::channel();
            self.submitted = Some(submitted);
            if !self.prompt.is_empty() {
                self.work_signal = Some(arm_pending_work_signal(
                    &self.prompt,
                    now,
                    std::time::Duration::ZERO,
                ));
                align_banner_grace_with_startup(&mut self.work_signal, self.startup_grace_ends_at);
            }
            Some(accepted)
        } else {
            let (accepted, result) = tokio::sync::oneshot::channel();
            self.paste_result = Some(result);
            Some(accepted)
        };
        Some(RuntimeCommand::Input { data, accepted })
    }

    fn write_completed(&mut self, now: tokio::time::Instant) -> bool {
        if matches!(self.phase, InitialEditorPromptPhase::WritingPaste) {
            let pasted = self
                .paste_result
                .take()
                .is_some_and(|mut result| matches!(result.try_recv(), Ok(Ok(()))));
            if !pasted {
                // A partial paste must never be followed by automatic Enter.
                self.phase = InitialEditorPromptPhase::Complete;
                return false;
            }
            // Start the gap after the write actually returns, including a
            // blocked/partial write. Let the editor finish processing paste
            // before Enter (Codex's burst suppression lasts 120ms).
            self.phase = InitialEditorPromptPhase::Submit(now + INITIAL_EDITOR_SETTLE);
        }
        if matches!(self.phase, InitialEditorPromptPhase::Complete) {
            self.submission_accepted = self
                .submitted
                .take()
                .is_some_and(|mut submitted| matches!(submitted.try_recv(), Ok(Ok(()))));
            return self.submission_accepted;
        }
        true
    }
}

fn complete_initial_editor_prompt(
    state: &Arc<AppState>,
    id: &str,
    generation: u64,
    mut initial: InitialEditorPrompt,
    now: tokio::time::Instant,
    startup_grace_ends_at: tokio::time::Instant,
) -> bool {
    if !initial.submission_accepted || initial.prompt.is_empty() {
        return false;
    }
    let mut sessions = state.sessions.lock().unwrap();
    if let Some(handle) = sessions.get_mut(id).filter(|handle| {
        handle.runtime.run_generation() == generation
            && handle.info.lifecycle == "alive"
            && !handle.active_work_hook
            && !handle.runtime.terminal_status_active
            && !handle.runtime.claude_native
    }) {
        if should_infer_working(
            &handle.info.lifecycle,
            initial.qualifying_work_output,
            handle.active_work_hook
                || handle.runtime.terminal_status_active
                || handle.runtime.claude_native,
            startup_grace_ends_at,
        ) {
            handle.pending_work_signal = None;
            drop(sessions);
            return crate::session_application::SessionApplication::new(state.clone())
                .persist_process_transition(
                    id,
                    Some(generation),
                    ProcessTransition::CommittedWorking,
                );
        }
        let mut signal = initial.work_signal.take().unwrap_or_else(|| {
            arm_pending_work_signal(&initial.prompt, now, std::time::Duration::ZERO)
        });
        // Preserve any echo already consumed, but give output after actual
        // acceptance a full window even when the native write was slow.
        signal.expires_at = now + WORK_SIGNAL_WINDOW;
        signal.banner_grace_ends_at = startup_grace_ends_at;
        handle.pending_work_signal = Some(signal);
    }
    false
}

pub(crate) struct SessionRuntimeLaunch {
    pub(crate) id: String,
    pub(crate) command: harness::CommandSpec,
    pub(crate) initial_prompt: Option<String>,
    pub(crate) control_rx: mpsc::Receiver<RuntimeCommand>,
    pub(crate) output_tx: broadcast::Sender<RuntimeEvent>,
    pub(crate) kill_rx: tokio::sync::watch::Receiver<bool>,
    pub(crate) initial_size: PtySize,
}

#[derive(Default)]
struct RuntimeStartExtras {
    exit_observed_tx: Option<tokio::sync::mpsc::UnboundedSender<()>>,
    #[cfg(test)]
    native_fixture: Option<(super::codex_native::NativeLaunchPlan, Vec<(String, String)>)>,
}

pub(crate) fn start_session_runtime(
    state: Arc<AppState>,
    launch: SessionRuntimeLaunch,
) -> impl std::future::Future<Output = Result<(), StartupError>> {
    start_session_runtime_inner(state, launch, RuntimeStartExtras::default())
}

struct RuntimeStartup {
    waiter: Option<waiter::Waiter>,
    #[cfg(test)]
    driver_release: Option<Arc<tokio::sync::Notify>>,
    #[cfg(test)]
    startup_fault: Option<StartupFault>,
    #[cfg(all(test, unix))]
    instruction_fixture: Option<Arc<super::worktree_instructions::testing::RuntimeFixture>>,
    worktree_instruction_request: Option<super::worktree_instructions::LaunchRequest>,
    managed_worktree_root: Option<String>,
    terminal_color: Option<super::terminal_color::TerminalColorBinding>,
    terminal_status_request: Option<super::terminal_status_launch::LaunchRequest>,
    #[cfg(test)]
    terminal_status_fixture: bool,
    run_generation: RuntimeGeneration,
    is_codex_session: bool,
    has_initial_editor: bool,
    initial_editor_harness: Option<String>,
    revocation: crate::taskmaster::publication_lifecycle::TaskRevocationGuard,
}

fn start_session_runtime_inner(
    state: Arc<AppState>,
    launch: SessionRuntimeLaunch,
    extras: RuntimeStartExtras,
) -> impl std::future::Future<Output = Result<(), StartupError>> {
    // Captured synchronously; dropping the returned unpolled future revokes this exact owner.
    let captured = state
        .sessions
        .lock()
        .unwrap()
        .get(&launch.id)
        .map(|handle| {
            let harness = handle
                .info
                .harness_id
                .as_deref()
                .or(handle.info.harness.as_deref());
            RuntimeStartup {
                waiter: waiter::Waiter::capture(&handle.runtime),
                #[cfg(test)]
                driver_release: handle.runtime.driver_release.clone(),
                #[cfg(test)]
                startup_fault: handle.runtime.startup_fault,
                #[cfg(all(test, unix))]
                instruction_fixture: handle.runtime.instruction_fixture.clone(),
                worktree_instruction_request: handle.runtime.worktree_instruction_request.clone(),
                managed_worktree_root: handle.runtime.managed_worktree_root.clone(),
                terminal_color: handle.runtime.terminal_color,
                terminal_status_request: handle.runtime.terminal_status_request.clone(),
                #[cfg(test)]
                terminal_status_fixture: handle.runtime.terminal_status_fixture,
                run_generation: handle.runtime.run_generation(),
                is_codex_session: handle.info.harness.as_deref() == Some("codex")
                    || handle.info.harness_id.as_deref() == Some("codex"),
                has_initial_editor: matches!(harness, Some("codex" | "opencode" | "claude-code")),
                initial_editor_harness: harness.map(str::to_string),
                revocation: crate::taskmaster::publication_lifecycle::TaskRevocationGuard(
                    handle.runtime.evaluation_revocation.clone(),
                ),
            }
        });
    run_session_runtime(state, launch, extras, captured)
}

struct StartupGuard {
    state: Arc<AppState>,
    id: String,
    run_generation: RuntimeGeneration,
    kill_rx: tokio::sync::watch::Receiver<bool>,
    revocation: crate::taskmaster::publication_lifecycle::TaskRevocationGuard,
}

impl StartupGuard {
    fn is_cancelled(&self) -> bool {
        *self.kill_rx.borrow()
            || startup_generation_is_ending(&self.state, &self.id, self.run_generation)
    }

    fn check_cancelled(&self, message: &str) -> Result<(), StartupError> {
        if self.is_cancelled() {
            return Err(StartupError::cancelled(message));
        }
        Ok(())
    }

    async fn cancel_codex_help_probe(&self, message: &str) -> StartupError {
        // No PTY driver exists yet. Cancellation still owns its killed
        // transition/finalization, independently of diagnostic publication.
        set_session_status_for_generation(&self.state, &self.id, self.run_generation, "killed")
            .await;
        schedule_session_ending_finalization(
            self.state.clone(),
            self.id.clone(),
            self.run_generation,
            "killed".into(),
        );
        StartupError::cancelled(message)
    }

    async fn abort_pre_spawn(
        &self,
        native: &mut Option<super::codex_native::OwnedNativeRuntime>,
        report_token: &str,
    ) {
        self.revocation.close();
        stop_native_startup(native).await;
        clear_workflow_report_token_if_matches(&self.id, report_token);
    }

    async fn abort_post_spawn(
        &self,
        native: &mut Option<super::codex_native::OwnedNativeRuntime>,
        child: &mut (dyn portable_pty::Child + Send + Sync),
    ) {
        self.revocation.close();
        stop_native_startup(native).await;
        let _ = abort_post_spawn_startup(&self.state, &self.id, self.run_generation, child);
    }
}

struct NativePlanSelection {
    plan: Option<super::codex_native::NativeLaunchPlan>,
    #[cfg(test)]
    fixture_env: Vec<(String, String)>,
}

async fn prepare_terminal_status_profile(
    is_codex_session: bool,
    request: Option<super::terminal_status_launch::LaunchRequest>,
    command: &mut harness::CommandSpec,
    #[cfg(test)] terminal_status_fixture: bool,
) -> Option<super::terminal_status::Profile> {
    let profile = if is_codex_session {
        Some(super::terminal_status::Profile::Codex)
    } else {
        super::terminal_status_launch::prepare(request, command).await
    };
    #[cfg(test)]
    if terminal_status_fixture {
        return super::terminal_status_launch::prepare_fixture(command).await;
    }
    profile
}

async fn prepare_instruction_scope(
    request: Option<super::worktree_instructions::LaunchRequest>,
    #[cfg(all(test, unix))] instruction_fixture: Option<
        &Arc<super::worktree_instructions::testing::RuntimeFixture>,
    >,
) -> Result<Option<super::worktree_instructions::PreparedScope>, StartupError> {
    let scope = super::worktree_instructions::prepare(request)
        .await
        .map_err(|error| StartupError::classified(Code::InstructionSetupFailed, error))?;
    #[cfg(all(test, unix))]
    if let Some(fixture) = instruction_fixture {
        return Ok(fixture.prepare().await);
    }
    Ok(scope)
}

async fn resolve_native_launch_plan(
    is_codex_session: bool,
    command: &harness::CommandSpec,
    probe_cache: &crate::harness::probe_cache::VersionProbeCache,
    #[cfg(test)] native_fixture: Option<(
        super::codex_native::NativeLaunchPlan,
        Vec<(String, String)>,
    )>,
) -> Result<NativePlanSelection, StartupError> {
    let plan = if is_codex_session {
        super::codex_native::eligible(command, probe_cache)
            .await
            .map_err(|error| StartupError::classified(Code::NativeStartupFailed, error))?
    } else {
        None
    };
    #[cfg(test)]
    let selection = match native_fixture {
        Some((fixture_plan, fixture_env)) => NativePlanSelection {
            plan: Some(fixture_plan),
            fixture_env,
        },
        None => NativePlanSelection {
            plan,
            fixture_env: Vec::new(),
        },
    };
    #[cfg(not(test))]
    let selection = NativePlanSelection { plan };
    Ok(selection)
}

async fn isolate_codex_launch_if_needed(
    guard: &StartupGuard,
    is_codex_session: bool,
    has_native_plan: bool,
    command: &mut harness::CommandSpec,
) -> Result<(), StartupError> {
    if !is_codex_session || has_native_plan {
        return Ok(());
    }
    if let Err(error) = super::codex_launch::isolate_session(command).await {
        if guard.is_cancelled() {
            return Err(guard
                .cancel_codex_help_probe("session runtime was deleted during help probe")
                .await);
        }
        return Err(error);
    }
    if guard.is_cancelled() {
        // Deletion during a successful help probe must not spawn Codex.
        return Err(guard
            .cancel_codex_help_probe("session runtime was deleted during startup")
            .await);
    }
    Ok(())
}

fn install_terminal_status_profile(
    guard: &StartupGuard,
    terminal_status_profile: Option<super::terminal_status::Profile>,
) -> Result<(), StartupError> {
    let mut sessions = guard.state.sessions.lock().unwrap();
    let handle = sessions
        .get_mut(&guard.id)
        .ok_or_else(|| StartupError::cancelled("session runtime was deleted during startup"))?;
    if handle.runtime.run_generation() != guard.run_generation {
        return Err(StartupError::cancelled(
            "session runtime was replaced during startup",
        ));
    }
    handle.runtime.terminal_status_profile = terminal_status_profile;
    Ok(())
}

fn open_startup_pty(
    initial_size: PtySize,
    #[cfg(test)] startup_fault: Option<StartupFault>,
) -> Result<portable_pty::PtyPair, StartupError> {
    #[cfg(test)]
    if startup_fault == Some(StartupFault::PtyOpen) {
        return Err(StartupError::classified(
            Code::PtyOpenFailed,
            std::io::Error::other("secret-token injected PTY failure"),
        ));
    }
    let pty_sys = make_pty_system();
    pty_sys
        .openpty(initial_size)
        .map_err(|error| StartupError::classified(Code::PtyOpenFailed, error))
}

#[cfg(all(test, unix))]
struct ManagedColorReplies {
    replies: Option<(
        super::terminal_color::TerminalColorBinding,
        super::terminal_color_write::NonblockingPty,
    )>,
    child_exited: Option<Arc<AtomicBool>>,
}

#[cfg(all(test, unix))]
fn prepare_managed_color_replies(
    terminal_color: Option<super::terminal_color::TerminalColorBinding>,
    master: &dyn portable_pty::MasterPty,
) -> ManagedColorReplies {
    let replies = terminal_color
        .filter(|color| color.reply_palette.is_some())
        .and_then(|color| {
            let fd = master.as_raw_fd()?;
            // SAFETY: pair.master owns an open descriptor while we clone it.
            let fd = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) };
            let writer = super::terminal_color_write::NonblockingPty::prepare(fd).ok()?;
            Some((color, writer))
        });
    let child_exited = replies.is_some().then(|| Arc::new(AtomicBool::new(false)));
    ManagedColorReplies {
        replies,
        child_exited,
    }
}

struct BuiltPtyCommand {
    cmd: CommandBuilder,
    execution_env: Vec<(String, String)>,
    report_token: String,
    codex_hook_report_relay: Option<super::codex_hook_report_relay::CodexHookReportRelay>,
    prompt_generation: Option<(String, String)>,
    #[cfg(windows)]
    process_cwd: String,
}

fn forward_inherited_terminal_env(
    cmd: &mut CommandBuilder,
    execution_env: &mut Vec<(String, String)>,
    replace_colorfgbg: bool,
) {
    for (key, value) in std::env::vars() {
        let is_colorfgbg =
            key == "COLORFGBG" || (cfg!(windows) && key.eq_ignore_ascii_case("COLORFGBG"));
        if should_forward_terminal_env(&key) && !(replace_colorfgbg && is_colorfgbg) {
            cmd.env(&key, &value);
            if !key.to_ascii_uppercase().starts_with("ORKWORKS_") {
                execution_env.push((key, value));
            }
        } else {
            cmd.env_remove(&key);
        }
    }
}

fn populate_forwarded_terminal_env(
    cmd: &mut CommandBuilder,
    execution_env: &mut Vec<(String, String)>,
    terminal_color_mode: Option<super::terminal_color::TerminalColorMode>,
    terminal_status_profile: Option<super::terminal_status::Profile>,
) {
    forward_inherited_terminal_env(cmd, execution_env, terminal_color_mode.is_some());
    for (key, value) in terminal_env_overrides() {
        cmd.env(&key, &value);
        execution_env.push((key, value));
    }
    if let Some(mode) = terminal_color_mode {
        let hint = mode.colorfgbg();
        cmd.env("COLORFGBG", hint);
        execution_env.push(("COLORFGBG".into(), hint.into()));
    }
    if terminal_status_profile == Some(super::terminal_status::Profile::Antigravity) {
        for (key, value) in [
            ("AGY_CLI_OSC7501", "on"),
            ("AGY_CLI_OSC7501_MESSAGES", "brief"),
        ] {
            cmd.env(key, value);
            execution_env.push((key.into(), value.into()));
        }
    }
}

fn create_codex_hook_report_relay(
    is_codex_session: bool,
    cmd: &mut CommandBuilder,
    execution_env: &mut Vec<(String, String)>,
) -> Option<super::codex_hook_report_relay::CodexHookReportRelay> {
    if !is_codex_session {
        return None;
    }
    match super::codex_hook_report_relay::CodexHookReportRelay::new() {
        Ok(relay) => {
            cmd.env("ORKWORKS_CODEX_SESSION_REPORT_DIR", relay.mailbox_path());
            execution_env.push((
                "ORKWORKS_CODEX_SESSION_REPORT_DIR".into(),
                relay.mailbox_path().to_string_lossy().into_owned(),
            ));
            Some(relay)
        }
        Err(_) => {
            tracing::warn!(
                "could not create temporary Codex hook report mailbox; retaining HTTP reporting fallback"
            );
            None
        }
    }
}

struct PtyCommandEnvOptions {
    is_codex_session: bool,
    terminal_color_mode: Option<super::terminal_color::TerminalColorMode>,
    terminal_status_profile: Option<super::terminal_status::Profile>,
    managed_worktree_root: Option<String>,
    reporter_dir: Option<std::path::PathBuf>,
    #[cfg(test)]
    fixture_env: Vec<(String, String)>,
}

async fn build_pty_command_and_env(
    state: &Arc<AppState>,
    id: &str,
    command: &harness::CommandSpec,
    options: PtyCommandEnvOptions,
) -> Result<BuiltPtyCommand, StartupError> {
    #[cfg(windows)]
    let program = {
        let raw = command.program.clone();
        tokio::task::spawn_blocking(move || resolve_windows_program(&raw))
            .await
            .unwrap_or_else(|_| command.program.clone())
    };
    #[cfg(not(windows))]
    let program = command.program.clone();

    let mut execution_env = Vec::new();
    let mut cmd = CommandBuilder::new(&program);
    cmd.args(&command.args);
    #[cfg(windows)]
    let process_cwd = windows_cwd::process_cwd(&command.cwd, &program)
        .map_err(|error| StartupError::classified(Code::ProcessSpawnFailed, error))?;
    #[cfg(windows)]
    cmd.cwd(&process_cwd);
    #[cfg(not(windows))]
    cmd.cwd(&command.cwd);

    populate_forwarded_terminal_env(
        &mut cmd,
        &mut execution_env,
        options.terminal_color_mode,
        options.terminal_status_profile,
    );
    #[cfg(test)]
    execution_env.extend(options.fixture_env);

    let port = match state.bound_port.load(std::sync::atomic::Ordering::Relaxed) {
        0 => None,
        value => Some(value),
    };
    // ADR 0042: every live session gets an independent, unpredictable
    // reporting capability. OS randomness failing here must abort startup
    // before the child is spawned rather than ever hand out an empty or
    // predictable token.
    let report_token = new_workflow_report_token().map_err(|_| {
        tracing::error!(
            "failed to generate a workflow-observation reporting capability; aborting session startup"
        );
        "failed to generate a secure workflow-observation reporting capability".to_string()
    })?;
    if options.is_codex_session {
        cmd.env("ORKWORKS_CODEX_DIAGNOSTIC_PROTOCOL", "1");
        execution_env.push(("ORKWORKS_CODEX_DIAGNOSTIC_PROTOCOL".into(), "1".into()));
    }
    let codex_hook_report_relay =
        create_codex_hook_report_relay(options.is_codex_session, &mut cmd, &mut execution_env);
    let prompt_generation = super::prompt_authority::registry().generation_for_launch(id);
    let prompt_generation_value = prompt_generation
        .as_ref()
        .map(|(_, generation)| generation.as_str());
    for (key, value) in session_env_overrides_with_prompt_generation(
        id,
        port,
        &report_token,
        prompt_generation_value,
    ) {
        cmd.env(&key, &value);
        execution_env.push((key, value));
    }
    if let Some(root) = options.managed_worktree_root.as_deref() {
        cmd.env("ORKWORKS_MANAGED_WORKTREE", "1");
        cmd.env("ORKWORKS_MANAGED_WORKTREE_ROOT", root);
        execution_env.push(("ORKWORKS_MANAGED_WORKTREE".into(), "1".into()));
        execution_env.push(("ORKWORKS_MANAGED_WORKTREE_ROOT".into(), root.to_owned()));
    }
    if options.is_codex_session {
        let reporters = options.reporter_dir.as_deref();
        if let Some((key, value)) = super::agent_reporting::codex_marker(state, reporters) {
            cmd.env(key, value);
            execution_env.push((key.into(), value.into()));
        }
    }

    Ok(BuiltPtyCommand {
        cmd,
        execution_env,
        report_token,
        codex_hook_report_relay,
        prompt_generation,
        #[cfg(windows)]
        process_cwd,
    })
}

async fn start_native_codex_for_pty(
    guard: &StartupGuard,
    native_plan: Option<super::codex_native::NativeLaunchPlan>,
    command: &harness::CommandSpec,
    built: &mut BuiltPtyCommand,
) -> Result<Option<super::codex_native::OwnedNativeRuntime>, StartupError> {
    let Some(plan) = native_plan else {
        return Ok(None);
    };
    if guard.is_cancelled() {
        guard.revocation.close();
        clear_workflow_report_token_if_matches(&guard.id, &built.report_token);
        return Err(StartupError::cancelled(
            "session runtime was replaced before native startup",
        ));
    }
    built
        .execution_env
        .push(("ORKWORKS_CODEX_NATIVE_APPROVAL".into(), "1".into()));
    let mut owned = match plan.start(&built.execution_env).await {
        Ok(owned) => owned,
        Err(error) => {
            guard.revocation.close();
            clear_workflow_report_token_if_matches(&guard.id, &built.report_token);
            return Err(StartupError::classified(Code::NativeStartupFailed, error));
        }
    };
    if guard.is_cancelled() {
        guard.revocation.close();
        owned.shutdown().await;
        guard.revocation.close();
        clear_workflow_report_token_if_matches(&guard.id, &built.report_token);
        return Err(StartupError::cancelled(
            "session runtime was deleted during native startup",
        ));
    }
    built.cmd = CommandBuilder::new(owned.resolved_executable());
    built.cmd.args(owned.tui_args());
    #[cfg(windows)]
    {
        let _ = command;
        built.cmd.cwd(&built.process_cwd);
    }
    #[cfg(not(windows))]
    built.cmd.cwd(&command.cwd);
    built.cmd.env_clear();
    for (key, value) in &built.execution_env {
        built.cmd.env(key, value);
    }
    let (key, value) = owned.tui_environment();
    built.cmd.env(key, value);
    let mut native = Some(owned);
    if guard.is_cancelled() {
        guard
            .abort_pre_spawn(&mut native, &built.report_token)
            .await;
        return Err(StartupError::cancelled(
            "session runtime was replaced before native PTY spawn",
        ));
    }
    // Revalidate at the actual native PTY spawn, after every awaited step.
    if let Err(error) = native.as_ref().unwrap().revalidate_tui_executable() {
        guard
            .abort_pre_spawn(&mut native, &built.report_token)
            .await;
        return Err(StartupError::classified(Code::NativeStartupFailed, error));
    }
    Ok(native)
}

fn open_pty_reader(
    master: &dyn portable_pty::MasterPty,
    #[cfg(test)] startup_fault: Option<StartupFault>,
) -> Result<Box<dyn Read + Send>, StartupError> {
    #[cfg(test)]
    if startup_fault == Some(StartupFault::TerminalReader) {
        return Err(StartupError::classified(
            Code::TerminalIoFailed,
            std::io::Error::other("secret-token injected reader failure"),
        ));
    }
    master
        .try_clone_reader()
        .map_err(|error| StartupError::classified(Code::TerminalIoFailed, error))
}

fn open_pty_writer(
    master: &dyn portable_pty::MasterPty,
    #[cfg(test)] startup_fault: Option<StartupFault>,
) -> Result<Box<dyn Write + Send>, StartupError> {
    #[cfg(test)]
    if startup_fault == Some(StartupFault::TerminalWriter) {
        return Err(StartupError::classified(
            Code::TerminalIoFailed,
            std::io::Error::other("secret-token injected writer failure"),
        ));
    }
    master
        .take_writer()
        .map_err(|error| StartupError::classified(Code::TerminalIoFailed, error))
}

#[cfg(test)]
fn wrap_test_pty_writer(
    state: &Arc<AppState>,
    id: &str,
    run_generation: RuntimeGeneration,
    writer: Box<dyn Write + Send>,
    #[cfg(unix)] managed_replies: Option<&(
        super::terminal_color::TerminalColorBinding,
        super::terminal_color_write::NonblockingPty,
    )>,
) -> Box<dyn Write + Send> {
    let fault = {
        let mut sessions = state.sessions.lock().unwrap();
        sessions
            .get_mut(id)
            .filter(|h| h.runtime.run_generation() == run_generation)
            .and_then(|h| h.runtime.evaluation_writer_fault.take())
    };
    let writer = match fault {
        Some(fault) => {
            // portable-pty's writer Drop sends newline/EOF. The test owner
            // retains it so fault injection cannot terminate the child first.
            *fault.retained.lock().unwrap() = Some(writer);
            Box::new(fault.kind) as Box<dyn Write + Send>
        }
        None => writer,
    };
    #[cfg(unix)]
    if let Some((_, pty)) = managed_replies {
        return pty.wrap_human_writer(writer);
    }
    writer
}

struct SpawnedPtyChild {
    claude_owner: Option<super::claude_process::Owner>,
    master: Box<dyn portable_pty::MasterPty + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    startup_grace_ends_at: tokio::time::Instant,
}

async fn spawn_pty_child_and_io(
    guard: &StartupGuard,
    pair: portable_pty::PtyPair,
    built: BuiltPtyCommand,
    native: &mut Option<super::codex_native::OwnedNativeRuntime>,
    #[cfg(test)] startup_fault: Option<StartupFault>,
) -> Result<SpawnedPtyChild, StartupError> {
    let mut child = match pair.slave.spawn_command(built.cmd) {
        Ok(child) => child,
        Err(error) => {
            guard.abort_pre_spawn(native, &built.report_token).await;
            if let Some((_, generation)) = &built.prompt_generation {
                super::prompt_authority::registry().remove_if_generation(&guard.id, generation);
            }
            return Err(StartupError::classified(Code::ProcessSpawnFailed, error));
        }
    };
    // `set_workflow_report_token` overwrites any prior value, which is exactly
    // the desired "replaced on resume" behavior. It is installed before the
    // spawn so an immediate SessionStart report can authorize native-label
    // enrichment; failed spawns clear only this startup's capability.
    let owns_spawned_generation = guard
        .state
        .sessions
        .lock()
        .unwrap()
        .get_mut(&guard.id)
        .filter(|handle| handle.runtime.run_generation() == guard.run_generation)
        .map(|handle| handle.runtime.mark_startup_spawned())
        .is_some();
    if !owns_spawned_generation {
        guard.revocation.close();
        stop_native_startup(native).await;
        let _ = child.kill();
        let _ = child.wait();
        clear_workflow_report_token_if_matches(&guard.id, &built.report_token);
        return Err(StartupError::cancelled(
            "session runtime was replaced during startup",
        ));
    }
    // Captured before `child` moves into the wait task below; used to probe
    // the process's live cwd (issue #241) rather than trusting the frozen
    // launch-time cwd forever.
    if let Some(pid) = child.process_id() {
        guard
            .state
            .session_pids
            .lock()
            .unwrap()
            .insert(guard.id.clone(), pid);
    }
    let startup_grace_ends_at = tokio::time::Instant::now() + STARTUP_ATTENTION_GRACE;
    // The PTY has spawned; keep deletion checks ahead of terminal I/O setup.
    if startup_generation_is_ending(&guard.state, &guard.id, guard.run_generation) {
        guard.abort_post_spawn(native, child.as_mut()).await;
        return Err(StartupError::cancelled(
            "session runtime was deleted during startup",
        ));
    }
    #[cfg(test)]
    wait_at_startup_ending_check(&guard.id).await;

    let reader = match open_pty_reader(
        pair.master.as_ref(),
        #[cfg(test)]
        startup_fault,
    ) {
        Ok(reader) => reader,
        Err(error) => {
            guard.abort_post_spawn(native, child.as_mut()).await;
            return Err(error);
        }
    };
    // Placed after the startup gates above (tests park there while possibly
    // holding the sessions lock) and before the reader below starts: no
    // output can have been consumed yet, so re-basing the armed signal's
    // banner grace onto the post-spawn horizon loses nothing and keeps
    // banner tolerance covering the full promotion-block window.
    {
        let mut sessions = guard.state.sessions.lock().unwrap();
        if let Some(handle) = sessions.get_mut(&guard.id) {
            align_banner_grace_with_startup(&mut handle.pending_work_signal, startup_grace_ends_at);
        }
    }
    let writer = match open_pty_writer(
        pair.master.as_ref(),
        #[cfg(test)]
        startup_fault,
    ) {
        Ok(writer) => writer,
        Err(error) => {
            guard.abort_post_spawn(native, child.as_mut()).await;
            return Err(error);
        }
    };
    // Capture while the spawn still owns the unreaped child. A missing
    // process sample never affects launch or notification readiness.
    let claude_owner = built
        .prompt_generation
        .as_ref()
        .filter(|(harness, _)| harness == "claude-code")
        .and_then(|(_, generation)| {
            super::prompt_authority::registry().attach_claude_root(
                &guard.id,
                generation,
                child.as_ref(),
            )
        });
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    if let (Some(owner), Some(pid), Some(store)) = (
        &claude_owner,
        child.process_id(),
        guard.state.providers.privacy_authority(),
    ) {
        let preparing = owner.prepare(pid, store);
        let requested = || {
            built
                .prompt_generation
                .as_ref()
                .is_some_and(|(_, generation)| {
                    super::prompt_authority::registry().native_requested(&guard.id, generation)
                })
        };
        // Ordinary launches never wait. A timeout leaves this runtime on legacy policy.
        if requested()
            && matches!(
                tokio::time::timeout(std::time::Duration::from_secs(4), preparing).await,
                Ok(Ok(()))
            )
            && owner.verified()
            && crate::privacy_authority::InventoryImage::supports(pid)
        {
            let _transition = guard.state.prompt_transition_lock.lock().unwrap();
            if let Some(handle) = guard
                .state
                .sessions
                .lock()
                .unwrap()
                .get_mut(&guard.id)
                .filter(|h| h.runtime.run_generation() == guard.run_generation && requested())
            {
                handle.runtime.claude_native = true;
            }
        }
    }
    // Publish running only after fallible terminal setup, before any output
    // reader/driver task can classify the first bytes. Pending creation may now
    // treat running as the successful startup boundary.
    if !set_session_status_for_generation(&guard.state, &guard.id, guard.run_generation, "running")
        .await
    {
        guard.abort_post_spawn(native, child.as_mut()).await;
        return Err(StartupError::cancelled(
            "session runtime was replaced during startup",
        ));
    }
    // Start without inferred readiness. Never supersede an early hook or input.
    let initial = guard
        .state
        .sessions
        .lock()
        .unwrap()
        .get(&guard.id)
        .filter(|h| h.runtime.claude_native && h.runtime.run_generation() == guard.run_generation)
        .map(|h| h.runtime.identity());
    if let Some(runtime) = initial {
        let state = guard.state.clone();
        let id = guard.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            crate::session_application::SessionApplication::new(state).publish_claude(
                &id,
                runtime,
                crate::metadata::attention_mutations::PromptStatus::Unknown,
                |h| h.runtime.hook_receipt_sequence == 0 && h.runtime.committed_input_sequence == 0,
            );
        })
        .await;
    }
    Ok(SpawnedPtyChild {
        claude_owner,
        master: pair.master,
        child,
        reader,
        writer,
        startup_grace_ends_at,
    })
}

#[cfg(unix)]
enum PtyPollStatus {
    Ready,
    Continue,
    Break,
}

#[cfg(unix)]
fn poll_pty_fd(fd: Option<std::os::unix::io::RawFd>) -> PtyPollStatus {
    let Some(fd) = fd else {
        tracing::warn!("PTY reader has no pollable descriptor");
        return PtyPollStatus::Break;
    };
    let mut descriptor = libc::pollfd {
        fd,
        events: libc::POLLIN | libc::POLLHUP,
        revents: 0,
    };
    let ready = unsafe { libc::poll(&mut descriptor, 1, 100) };
    if ready < 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() == std::io::ErrorKind::Interrupted {
            return PtyPollStatus::Continue;
        }
        tracing::warn!(error_kind = ?error.kind(), "PTY poll error");
        return PtyPollStatus::Break;
    }
    if ready == 0 {
        return PtyPollStatus::Continue;
    }
    if descriptor.revents & libc::POLLNVAL != 0 {
        return PtyPollStatus::Break;
    }
    PtyPollStatus::Ready
}

struct PtyReaderHandle {
    task: tokio::task::JoinHandle<()>,
    cancel: Arc<AtomicBool>,
    #[cfg(windows)]
    thread_state: Arc<Mutex<WindowsReaderThreadState>>,
}

struct PtyReaderLoop {
    reader: Box<dyn Read + Send>,
    reader_tx: mpsc::Sender<DriverEvent>,
    cancel: Arc<AtomicBool>,
    thread_state: Arc<Mutex<WindowsReaderThreadState>>,
    #[cfg(unix)]
    reader_pty_fd: Option<std::os::unix::io::RawFd>,
    #[cfg(all(test, unix))]
    managed_read: bool,
}

impl PtyReaderLoop {
    fn read_next_chunk(&mut self, buf: &mut [u8]) -> bool {
        match self.reader.read(buf) {
            Ok(0) => false,
            Ok(n) => self
                .reader_tx
                .blocking_send(DriverEvent::output(buf[..n].to_vec()))
                .is_ok(),
            #[cfg(all(test, unix))]
            Err(error) if self.managed_read && error.kind() == std::io::ErrorKind::WouldBlock => {
                true
            }
            Err(error) => {
                if !self.cancel.load(Ordering::Acquire) {
                    tracing::warn!(error_kind = ?error.kind(), "PTY read error");
                }
                false
            }
        }
    }

    fn run(mut self) {
        reader_thread_started(&self.thread_state);
        let mut buf = [0u8; 4096];
        while !self.cancel.load(Ordering::Acquire) {
            #[cfg(unix)]
            match poll_pty_fd(self.reader_pty_fd) {
                PtyPollStatus::Ready => {}
                PtyPollStatus::Continue => continue,
                PtyPollStatus::Break => break,
            }
            if !self.read_next_chunk(&mut buf) {
                break;
            }
        }
        #[cfg(all(test, unix))]
        if self.managed_read {
            self.cancel.store(true, Ordering::Release);
        }
        let _ = self.reader_tx.blocking_send(DriverEvent::ReaderClosed);
        reader_thread_finished(&self.thread_state);
    }
}

fn spawn_pty_reader_task(
    reader: Box<dyn Read + Send>,
    reader_tx: mpsc::Sender<DriverEvent>,
    #[cfg(unix)] reader_pty_fd: Option<std::os::unix::io::RawFd>,
    #[cfg(all(test, unix))] managed_read: bool,
) -> PtyReaderHandle {
    let cancel = Arc::new(AtomicBool::new(false));
    let thread_state = Arc::new(Mutex::new(WindowsReaderThreadState::default()));
    let reader_loop = PtyReaderLoop {
        reader,
        reader_tx,
        cancel: cancel.clone(),
        thread_state: thread_state.clone(),
        #[cfg(unix)]
        reader_pty_fd,
        #[cfg(all(test, unix))]
        managed_read,
    };
    let task = tokio::task::spawn_blocking(move || reader_loop.run());
    PtyReaderHandle {
        task,
        cancel,
        #[cfg(windows)]
        thread_state,
    }
}

fn spawn_child_exit_waiter(
    claude_owner: Option<super::claude_process::Owner>,
    waiter: Option<waiter::Waiter>,
    mut child: Box<dyn portable_pty::Child + Send + Sync>,
    #[cfg(all(test, unix))] child_exit_signal: Option<Arc<AtomicBool>>,
) -> tokio::sync::mpsc::UnboundedReceiver<ChildExitResult> {
    let (child_exit_tx, child_exit_rx) = make_child_exit_channel();
    tokio::task::spawn_blocking(move || {
        waiter::wait_and_deliver(
            waiter,
            || {
                #[cfg(all(test, unix))]
                return wait_for_color_child_exit(child.as_mut(), child_exit_signal.as_deref());
                #[cfg(not(all(test, unix)))]
                child.wait().map_err(|e| e.to_string())
            },
            |result| {
                drop(claude_owner);
                let _ = child_exit_tx.send(result);
            },
        );
    });
    child_exit_rx
}

fn spawn_output_persist_writer(
    state: Arc<AppState>,
    id: String,
) -> (
    mpsc::Sender<Vec<crate::metadata::TerminalOutputRecord>>,
    tokio::task::JoinHandle<()>,
) {
    let (persist_tx, mut persist_rx) = make_persist_channel();
    let persist_writer = tokio::spawn(async move {
        while let Some(lines) = persist_rx.recv().await {
            let st = state.clone();
            let i = id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                crate::session_application::SessionApplication::new(st)
                    .append_terminal_output_batch(&i, &lines);
            })
            .await;
        }
    });
    (persist_tx, persist_writer)
}

fn start_native_observer_control(
    state: &Arc<AppState>,
    id: &str,
    run_generation: RuntimeGeneration,
    native: Option<super::codex_native::OwnedNativeRuntime>,
) -> Option<NativeObserverControl> {
    native.and_then(|owned| {
        if let Some(handle) = state
            .sessions
            .lock()
            .unwrap()
            .get_mut(id)
            .filter(|h| h.runtime.run_generation() == run_generation)
        {
            handle.runtime.native_approval = Some(
                super::codex_approval_application::NativeApprovalState::new(run_generation),
            );
            #[cfg(test)]
            if let Some(tracker) = handle.runtime.native_approval.as_mut() {
                tracker.diagnostic = handle.runtime.native_diagnostic.clone();
            }
        }
        let writes =
            crate::session_application::SessionApplication::new(state.clone()).sql_writes();
        let (state, id) = (state.clone(), id.to_string());
        let Some(writes) = writes else {
            return Some(NativeObserverControl::start(
                state,
                id,
                run_generation,
                owned,
                None,
            ));
        };
        NativeObserverControl::start_sql(state, id.clone(), run_generation, owned, writes)
            .map_err(|_| tracing::warn!("native observer refused"))
            .ok()
    })
}

#[cfg(test)]
fn install_diagnostic_cleanup_channel(
    state: &Arc<AppState>,
    id: &str,
) -> Option<tokio::sync::watch::Sender<bool>> {
    let mut sessions = state.sessions.lock().unwrap();
    let handle = sessions.get_mut(id).expect("installed runtime");
    if handle.runtime.native_diagnostic.is_some() {
        let (tx, rx) = tokio::sync::watch::channel(false);
        handle.runtime.diagnostic_cleanup = Some(rx);
        Some(tx)
    } else {
        None
    }
}

fn init_initial_editor(
    state: &Arc<AppState>,
    id: &str,
    run_generation: RuntimeGeneration,
    startup_grace_ends_at: tokio::time::Instant,
    initial_prompt: Option<String>,
    editor_config: (bool, Option<String>),
    pending_commands: &mut VecDeque<RuntimeCommand>,
) -> Option<InitialEditorPrompt> {
    let prompt = initial_prompt?;
    let (has_initial_editor, initial_editor_harness) = editor_config;
    if !has_initial_editor {
        pending_commands.push_front(initial_prompt_command(&prompt));
        return None;
    }
    // Startup output is not evidence of submitted work. Arm a
    // fresh signal only after the final Enter is accepted.
    if let Some(handle) = state
        .sessions
        .lock()
        .unwrap()
        .get_mut(id)
        .filter(|handle| handle.runtime.run_generation() == run_generation)
    {
        handle.pending_work_signal = None;
    }
    let mut editor = InitialEditorPrompt::new(
        prompt,
        tokio::time::Instant::now(),
        startup_grace_ends_at,
        initial_editor_paste_settle(initial_editor_harness.as_deref()),
    );
    if initial_editor_harness.as_deref() == Some("claude-code") {
        editor = editor.with_trust_prompt_hold();
    }
    Some(editor)
}

struct OutputSessionUpdate {
    promoted_working: bool,
    output_recency_to_persist: Option<String>,
    output_flush_delay: Option<std::time::Duration>,
    output_recency_target: Option<crate::session_application::OutputRecencyTarget>,
}

fn classify_driver_exit_outcome(
    exit: ChildExitResult,
    initial_prompt_failed: bool,
    native_server_failed: bool,
    kill_requested: bool,
) -> (Option<(&'static str, String)>, &'static str) {
    let failure = match exit {
        Err(error) => Some(("pty_wait_failed", error)),
        Ok(_) if initial_prompt_failed => Some((
            "initial_prompt_delivery_failed",
            "Could not deliver the initial prompt to the terminal".into(),
        )),
        Ok(_) if native_server_failed => Some((
            "codex_native_server_exited",
            "Codex app-server exited unexpectedly".into(),
        )),
        Ok(status) if !kill_requested && !status.success() => {
            Some(("pty_child_exit_failed", status.to_string()))
        }
        Ok(_) => None,
    };
    let status = if failure.is_some() {
        "error"
    } else if kill_requested {
        "killed"
    } else {
        "ended"
    };
    (failure, status)
}

#[derive(Default)]
struct StatusScanOutcome {
    command_row: Option<usize>,
    antigravity_work_end: Option<usize>,
}

struct WorkingBoundary {
    rows: usize,
    bytes: usize,
    /// When a Working OSC frame falls inside a record (e.g. a CR-overwritten
    /// TUI row `<old quota>\r<Working OSC>All done.\n` or a 64 KiB partial
    /// flush), split that record for live `output_buffer` publishing so
    /// pre-Working text lands behind `antigravity_progress` while terminal
    /// history keeps the original combined `TerminalOutputRecord` untouched.
    straddling: Option<(String, String, String)>,
}

struct CarriedSplit {
    /// Rows `0..replace_index` are entirely pre-Working and skipped for live
    /// `output_buffer` publishing.
    replace_index: usize,
    /// Replacement for `raw_persist_lines[replace_index]` (`Some(post_work)`
    /// publishes only the post-Working suffix; `None` skips `replace_index`
    /// too).
    replacement: Option<crate::metadata::TerminalOutputRecord>,
}

#[allow(clippy::too_many_arguments)]
async fn ingest_driver_output_chunk(
    state: &Arc<AppState>,
    id: &str,
    run_generation: RuntimeGeneration,
    startup_grace_ends_at: tokio::time::Instant,
    persist_buffer: &mut Vec<u8>,
    persist_working_split: &mut Option<usize>,
    pending_utf8: &mut Vec<u8>,
    terminal_status_reader: &mut Option<super::terminal_status::Reader>,
    initial_editor: &mut Option<InitialEditorPrompt>,
    data: &[u8],
) -> (
    Vec<crate::metadata::TerminalOutputRecord>,
    OutputSessionUpdate,
) {
    let prior_split = persist_working_split
        .take()
        .filter(|&offset| offset <= persist_buffer.len());
    let prefix_len = persist_buffer.len();
    let old_prefix = if prior_split.is_some() || terminal_status_reader.is_some() {
        persist_buffer.clone()
    } else {
        Vec::new()
    };
    let (raw_persist_lines, record_ends) = drain_persist_records_with_ends(persist_buffer, data);
    let last_consumed = record_ends.last().copied().unwrap_or(0);
    let mut carried_split = None;
    if let Some(offset) = prior_split {
        if let Some((index, &rec_end)) = record_ends
            .iter()
            .enumerate()
            .find(|(_, &end)| end > offset)
        {
            let rec_start = index.checked_sub(1).map_or(0, |prev| record_ends[prev]);
            if rec_start < offset {
                let delimiter = record_delimiter(&raw_persist_lines[index]);
                let text_end = rec_end.saturating_sub(delimiter.len());
                let post_work =
                    slice_combined_lossy(&old_prefix, data, offset.min(text_end), text_end);
                let replacement = (!post_work.is_empty())
                    .then(|| crate::metadata::TerminalOutputRecord::raw(post_work, delimiter));
                carried_split = Some(CarriedSplit {
                    replace_index: index,
                    replacement,
                });
            } else if index > 0 {
                carried_split = Some(CarriedSplit {
                    replace_index: index - 1,
                    replacement: None,
                });
            }
        } else {
            if !raw_persist_lines.is_empty() {
                carried_split = Some(CarriedSplit {
                    replace_index: raw_persist_lines.len() - 1,
                    replacement: None,
                });
            }
            *persist_working_split = offset.checked_sub(last_consumed).filter(|&rem| rem > 0);
        }
    }
    let status_scan = SessionDriver::apply_statuses_in_order(
        state,
        id,
        run_generation,
        terminal_status_reader,
        data,
        &raw_persist_lines,
    )
    .await;
    if let Some(initial) = initial_editor.as_mut() {
        initial.observe_output(data, tokio::time::Instant::now());
    }
    let (text, working_boundary) = match status_scan.antigravity_work_end {
        Some(raw_end) if raw_end > 0 => {
            let (text, mut working_text_end) = if raw_end < data.len() {
                // OSC terminators are ASCII, so `raw_end` is always a UTF-8
                // boundary and decoding prefix/suffix matches full-slice decode.
                let mut pre = decode_output_chunk(pending_utf8, &data[..raw_end]);
                let pre_len = pre.len();
                pre.push_str(&decode_output_chunk(pending_utf8, &data[raw_end..]));
                (pre, pre_len)
            } else {
                let text = decode_output_chunk(pending_utf8, data);
                let len = text.len();
                (text, len)
            };
            let mut work_pos = prefix_len + raw_end;
            if data[raw_end..].starts_with(b"\r\n") {
                work_pos += 2;
                working_text_end += 2;
            } else if data[raw_end..].starts_with(b"\n") {
                work_pos += 1;
                working_text_end += 1;
            }
            let (working_rows, straddling) = if let Some((index, &rec_end)) = record_ends
                .iter()
                .enumerate()
                .find(|(_, &end)| end > work_pos)
            {
                *persist_working_split = None;
                let rec_start = index.checked_sub(1).map_or(0, |prev| record_ends[prev]);
                if rec_start < work_pos {
                    let delimiter = record_delimiter(&raw_persist_lines[index]);
                    let text_end = rec_end.saturating_sub(delimiter.len());
                    let split = work_pos.min(text_end);
                    let pre_work = slice_combined_lossy(&old_prefix, data, rec_start, split);
                    let post_work = slice_combined_lossy(&old_prefix, data, split, text_end);
                    (index, Some((pre_work, post_work, delimiter)))
                } else {
                    (index, None)
                }
            } else {
                // All emitted records ended at or before `work_pos`; remember
                // any remaining pre-Working prefix left in `persist_buffer`.
                *persist_working_split = work_pos.checked_sub(last_consumed).filter(|&rem| rem > 0);
                (raw_persist_lines.len(), None)
            };
            let working_text_end = working_text_end.min(text.len());
            // A fresh Working boundary in this read is at `work_pos >=
            // prefix_len >= prior_split`, so it supersedes any carried split.
            carried_split = None;
            (
                text,
                Some(WorkingBoundary {
                    rows: working_rows,
                    bytes: working_text_end,
                    straddling,
                }),
            )
        }
        _ => (decode_output_chunk(pending_utf8, data), None),
    };
    let stripped = peon::strip_ansi(&text);
    let output_at = output_recency_timestamp(data, crate::workspace_runtime::iso_now());
    let update = SessionDriver::apply_output_to_session_state(
        state,
        id,
        run_generation,
        startup_grace_ends_at,
        data,
        &text,
        &stripped,
        &raw_persist_lines,
        carried_split,
        status_scan.command_row,
        working_boundary,
        output_at,
    );
    (raw_persist_lines, update)
}

struct SessionDriver {
    state: Arc<AppState>,
    id: String,
    run_generation: RuntimeGeneration,
    startup_grace_ends_at: tokio::time::Instant,
    output_tx: broadcast::Sender<RuntimeEvent>,
    master: Arc<Mutex<Box<dyn portable_pty::MasterPty + Send>>>,
    killer: Arc<Mutex<Box<dyn portable_pty::ChildKiller + Send + Sync>>>,
    report_guard: waiter::DriverGuard,
    revocation: crate::taskmaster::publication_lifecycle::TaskRevocationGuard,
    #[cfg(test)]
    driver_release: Option<Arc<tokio::sync::Notify>>,
    #[cfg(test)]
    diagnostic_cleanup_tx: Option<tokio::sync::watch::Sender<bool>>,
    native_observer: Option<NativeObserverControl>,
    native_failure_handled: bool,
    native_server_failed: bool,
    initial_prompt_failed: bool,
    codex_mailbox: Option<super::codex_hook_report_relay::MailboxReader>,
    report_token: String,
    codex_report_interval: super::codex_hook_report_relay::MailboxPoller,
    writer: Option<Box<dyn Write + Send>>,
    pending_write: Option<PendingPtyWrite>,
    #[cfg(all(test, unix))]
    managed_replies: Option<(
        super::terminal_color::TerminalColorBinding,
        super::terminal_color_write::NonblockingPty,
    )>,
    #[cfg(all(test, unix))]
    managed_child_exited: Option<Arc<AtomicBool>>,
    #[cfg(all(test, unix))]
    color_reply_queue: super::terminal_color_write::ColorReplyQueue,
    pending_commands: VecDeque<RuntimeCommand>,
    persist_buffer: Vec<u8>,
    persist_working_split: Option<usize>,
    pending_utf8: Vec<u8>,
    terminal_status_reader: Option<super::terminal_status::Reader>,
    pending_persist_batches: VecDeque<Vec<crate::metadata::TerminalOutputRecord>>,
    kill_requested: bool,
    reader_closed: bool,
    reader_drain_finished: bool,
    reader_drain_deadline: Option<tokio::time::Instant>,
    child_exit: Option<ChildExitResult>,
    initial_editor: Option<InitialEditorPrompt>,
    control_rx: mpsc::Receiver<RuntimeCommand>,
    kill_rx: tokio::sync::watch::Receiver<bool>,
    exit_observed_tx: Option<tokio::sync::mpsc::UnboundedSender<()>>,
    driver_rx: mpsc::Receiver<DriverEvent>,
    child_exit_rx: tokio::sync::mpsc::UnboundedReceiver<ChildExitResult>,
    persist_tx: mpsc::Sender<Vec<crate::metadata::TerminalOutputRecord>>,
    persist_writer: tokio::task::JoinHandle<()>,
    reader_handle: PtyReaderHandle,
}

impl SessionDriver {
    fn close_for_termination(&self, cause: waiter::Termination) {
        // Evaluation revocation can block. Close the report first.
        self.report_guard.close(cause);
        self.revocation.close();
    }

    fn terminate_child(&self, cause: waiter::Termination) {
        self.close_for_termination(cause);
        let _ = self.killer.lock().unwrap().kill();
    }

    fn request_kill(&mut self) {
        self.kill_requested = true;
        if let Some(write) = &self.pending_write {
            write.cancel();
        }
        self.terminate_child(waiter::Termination::Stop);
    }

    fn drain_rejected_commands(&mut self) {
        while let Some(command) = self.pending_commands.pop_front() {
            reject_runtime_command(command);
        }
        self.control_rx.close();
        while let Ok(command) = self.control_rx.try_recv() {
            reject_runtime_command(command);
        }
        if let Some(write) = &self.pending_write {
            write.cancel();
        }
    }

    fn next_pending_command(&mut self) -> Option<RuntimeCommand> {
        let Some(initial) = self
            .initial_editor
            .as_mut()
            .filter(|initial| initial.pending())
        else {
            return self.pending_commands.pop_front();
        };
        // Resize/kill are control operations, not prompt text.
        // They must remain responsive even if earlier input is
        // waiting for the editor to become ready.
        if let Some(index) = self
            .pending_commands
            .iter()
            .position(|command| !matches!(command, RuntimeCommand::Input { .. }))
        {
            self.pending_commands.remove(index)
        } else {
            initial.next_command(tokio::time::Instant::now(), !self.driver_rx.is_empty())
        }
    }

    fn dispatch_runtime_command(&mut self, command: RuntimeCommand) -> bool {
        match command {
            RuntimeCommand::Input { data, accepted } => {
                self.pending_write = Some(PendingPtyWrite::start(
                    self.writer
                        .take()
                        .expect("idle PTY writer must be available"),
                    data,
                    accepted,
                    self.kill_rx.clone(),
                ));
                false
            }
            RuntimeCommand::Resize {
                rows,
                cols,
                accepted,
            } => {
                let resize_result = self
                    .master
                    .lock()
                    .unwrap()
                    .resize(PtySize {
                        rows,
                        cols,
                        pixel_width: 0,
                        pixel_height: 0,
                    })
                    .map_err(|_| ());
                let result = resize_result.map(|()| {
                    apply_runtime_size_to_state(&self.state, &self.id, rows, cols);
                    schedule_terminal_size_persist(&self.state, &self.id, rows, cols)
                });
                if let Some(accepted) = accepted {
                    let _ = accepted.send(result);
                }
                true
            }
            #[cfg(test)]
            RuntimeCommand::Kill => {
                self.kill_requested = true;
                self.terminate_child(waiter::Termination::Stop);
                true
            }
        }
    }

    fn poll_pending_kill_and_commands(&mut self) -> bool {
        // Observe stop before dispatching another ordered command, even
        // when write completion and the watch notification become ready
        // together. No queued input may start after stopping is requested.
        if self.child_exit.is_none() && !self.kill_requested && *self.kill_rx.borrow() {
            self.request_kill();
        }
        if self.child_exit.is_none() && self.kill_requested {
            self.drain_rejected_commands();
            return false;
        }
        if self.pending_write.is_some() || self.child_exit.is_some() {
            return false;
        }
        match self.next_pending_command() {
            Some(command) => self.dispatch_runtime_command(command),
            None => false,
        }
    }

    #[cfg(all(test, unix))]
    fn is_idle_for_managed_color_reply(&self) -> bool {
        !self.kill_requested
            && self.child_exit.is_none()
            && !self.reader_closed
            && !self.reader_drain_finished
            && self.pending_write.is_none()
            && self.pending_commands.is_empty()
            && self.control_rx.is_empty()
            && self.driver_rx.is_empty()
            && self.initial_editor.is_none()
    }

    #[cfg(all(test, unix))]
    fn try_dispatch_managed_color_reply(&mut self) -> bool {
        if !self.is_idle_for_managed_color_reply() {
            return false;
        }
        let Some((binding, writer)) = self.managed_replies.as_mut() else {
            return false;
        };
        let Some((deadline, query)) = self.color_reply_queue.take(std::time::Instant::now()) else {
            return false;
        };
        if let Some(reply) =
            super::terminal_color_write::FixedColorReply::for_query(*binding, query)
        {
            writer.try_reply(&reply, || {
                self.control_rx.is_empty()
                    && self.driver_rx.is_empty()
                    && can_dispatch_color_reply(
                        &self.state,
                        &self.id,
                        self.run_generation,
                        &self.kill_rx,
                        &self.reader_handle.cancel,
                        self.managed_child_exited.as_deref(),
                    )
                    && std::time::Instant::now() < deadline
            });
        }
        true
    }

    fn initial_editor_deadline(&self) -> Option<tokio::time::Instant> {
        self.initial_editor
            .as_ref()
            .filter(|initial| {
                self.driver_rx.is_empty() || tokio::time::Instant::now() >= initial.timeout
            })
            .and_then(InitialEditorPrompt::deadline)
    }

    fn can_receive_control_command(&self) -> bool {
        if self.pending_write.is_some() || self.kill_requested || self.child_exit.is_some() {
            return false;
        }
        if self.pending_commands.is_empty() {
            return true;
        }
        self.initial_editor
            .as_ref()
            .is_some_and(InitialEditorPrompt::pending)
            && self.pending_commands.len() < CONTROL_CHANNEL_CAPACITY
    }

    fn is_live_without_kill(&self) -> bool {
        !self.kill_requested && !*self.kill_rx.borrow() && self.child_exit.is_none()
    }

    fn handle_native_observer_failure(&mut self) {
        self.native_failure_handled = true;
        self.native_server_failed = matches!(
            *self
                .native_observer
                .as_mut()
                .expect("native owner")
                .failed
                .borrow_and_update(),
            Some(NativeObserverFailure::ServerExited)
        );
        self.kill_requested = true;
        self.terminate_child(waiter::Termination::Failure);
    }

    async fn handle_pending_write_result(
        &mut self,
        result: Result<(Box<dyn Write + Send>, PtyWriteOutcome), tokio::task::JoinError>,
    ) {
        self.pending_write = None;
        let Ok((returned_writer, _outcome)) = result else {
            if self.child_exit.is_none() {
                tracing::warn!("PTY writer task failed");
                self.kill_requested = true;
                self.terminate_child(waiter::Termination::Failure);
            }
            return;
        };
        // Application-retained reporting is a separate integration.
        self.writer = Some(returned_writer);
        if let Some(initial) = &mut self.initial_editor {
            if !initial.write_completed(tokio::time::Instant::now()) && self.is_live_without_kill()
            {
                self.initial_prompt_failed = true;
                self.kill_requested = true;
                self.terminate_child(waiter::Termination::Failure);
            }
        }
        if self
            .initial_editor
            .as_ref()
            .is_none_or(|initial| initial.pending())
        {
            return;
        }
        let initial = self
            .initial_editor
            .take()
            .expect("completed initial prompt");
        if self.is_live_without_kill() {
            let state = self.state.clone();
            let id = self.id.clone();
            let run_generation = self.run_generation;
            let startup_grace_ends_at = self.startup_grace_ends_at;
            let now = tokio::time::Instant::now();
            let _ = tokio::task::spawn_blocking(move || {
                complete_initial_editor_prompt(
                    &state,
                    &id,
                    run_generation,
                    initial,
                    now,
                    startup_grace_ends_at,
                );
            })
            .await;
        }
    }

    async fn handle_codex_mailbox_tick(&mut self) {
        let owns_live_runtime = self
            .state
            .sessions
            .lock()
            .unwrap()
            .get(&self.id)
            .is_some_and(|handle| {
                handle.runtime.run_generation() == self.run_generation
                    && handle.info.lifecycle == "alive"
                    && handle.info.lifecycle_phase == "active"
            });
        if !owns_live_runtime {
            return;
        }
        let Some(mailbox) = self.codex_mailbox.as_mut() else {
            return;
        };
        mailbox
            .tick(
                self.state.clone(),
                &self.id,
                &self.report_token,
                self.run_generation,
            )
            .await;
        self.codex_report_interval.pass_completed(mailbox.relay());
    }

    fn handle_kill_watch_change(
        &mut self,
        kill_change: Result<(), tokio::sync::watch::error::RecvError>,
    ) -> bool {
        match kill_change {
            Ok(()) if *self.kill_rx.borrow() => {
                self.request_kill();
                true
            }
            Ok(()) => true,
            Err(_) => {
                self.close_for_termination(waiter::Termination::Failure);
                false
            }
        }
    }

    fn handle_child_exit(&mut self, exit: Option<ChildExitResult>) {
        self.revocation.close();
        self.child_exit = Some(
            exit.unwrap_or_else(|| Err("child wait task ended without an exit result".into())),
        );
        if let Some(handle) = self.state.sessions.lock().unwrap().get_mut(&self.id) {
            handle.runtime.resize_closed = true;
        }
        self.drain_rejected_commands();
        if !self.reader_closed {
            self.reader_drain_deadline =
                Some(tokio::time::Instant::now() + READER_EXIT_DRAIN_GRACE);
        }
        if let Some(tx) = self.exit_observed_tx.take() {
            let _ = tx.send(());
        }
    }

    fn handle_persist_reserve(
        &mut self,
        reserve: Result<
            mpsc::OwnedPermit<Vec<crate::metadata::TerminalOutputRecord>>,
            mpsc::error::SendError<()>,
        >,
    ) {
        match reserve {
            Ok(permit) => {
                permit.send(
                    self.pending_persist_batches
                        .pop_front()
                        .expect("pending persist batches should exist when reserve branch runs"),
                );
            }
            Err(_) => {
                self.pending_persist_batches.clear();
            }
        }
    }

    fn handle_reader_drain_timeout(&mut self) {
        // Descendants can inherit the PTY slave and keep the reader
        // open after the direct child exits. Close the receiver to
        // stop admitting new output, then drain what was already
        // queued before finalizing so the lifecycle remains bounded.
        self.driver_rx.close();
        self.reader_handle.cancel.store(true, Ordering::Release);
        self.reader_drain_finished = true;
        self.reader_drain_deadline = None;
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_output_to_session_state(
        state: &Arc<AppState>,
        id: &str,
        run_generation: RuntimeGeneration,
        startup_grace_ends_at: tokio::time::Instant,
        data: &[u8],
        text: &str,
        stripped: &str,
        raw_persist_lines: &[crate::metadata::TerminalOutputRecord],
        carried_split: Option<CarriedSplit>,
        command_row: Option<usize>,
        working_boundary: Option<WorkingBoundary>,
        output_at: Option<String>,
    ) -> OutputSessionUpdate {
        let mut update = OutputSessionUpdate {
            promoted_working: false,
            output_recency_to_persist: None,
            output_flush_delay: None,
            output_recency_target: None,
        };
        let mut sessions = state.sessions.lock().unwrap();
        let Some(handle) = sessions
            .get_mut(id)
            .filter(|handle| handle.runtime.run_generation() == run_generation)
        else {
            return update;
        };
        if let Some(output_at) = output_at {
            let output_persist_at = tokio::time::Instant::now();
            handle.info.last_output_at = Some(output_at.clone());
            state.updates.output_changed();
            if handle.runtime.output_recency_reader.is_some() {
                update.output_recency_to_persist = handle
                    .runtime
                    .record_output_recency(output_at, output_persist_at);
                update.output_flush_delay = handle
                    .runtime
                    .schedule_output_recency_flush(output_persist_at);
                if update.output_recency_to_persist.is_some() || update.output_flush_delay.is_some()
                {
                    update.output_recency_target = handle.runtime.output_recency_target(id);
                }
            }
        }
        // ADR 0065: reassemble hard-wrapped rows before they enter the shared
        // buffer, so every consumer of `output_buffer` sees logical lines.
        // Physical rows still reach the append-only terminal history below.
        let base_lines = handle.capacity.output_lines_seen;
        let base_bytes = handle.capacity.scan_bytes_seen;
        let command_boundary = command_row.and_then(|index| {
            // A row can span reads, but its newline is in this read. Partial
            // records follow all terminated rows in drain_persist_records.
            text.match_indices('\n')
                .nth(index)
                .map(|(offset, _)| (index + 1, offset + 1))
        });
        let mut published = 0usize;
        let publish_live_range =
            |handle: &mut crate::SessionHandle, published: &mut usize, end: usize| {
                let end = end.min(raw_persist_lines.len());
                if end <= *published {
                    return;
                }
                if let Some(carried) = carried_split.as_ref() {
                    if *published <= carried.replace_index {
                        if end <= carried.replace_index {
                            *published = end;
                            return;
                        }
                        if let Some(record) = carried.replacement.as_ref() {
                            publish_peon_records(handle, std::slice::from_ref(record));
                        }
                        *published = (carried.replace_index + 1).min(raw_persist_lines.len());
                    }
                }
                if end > *published {
                    publish_peon_records(handle, &raw_persist_lines[*published..end]);
                    *published = end;
                }
            };
        let apply_working =
            |handle: &mut crate::SessionHandle, published: &mut usize, working: WorkingBoundary| {
                publish_live_range(handle, published, working.rows);
                if let Some((pre_work, post_work, delimiter)) = working.straddling {
                    if !pre_work.is_empty() && !peon::strip_ansi(&pre_work).trim().is_empty() {
                        publish_peon_records(
                            handle,
                            &[crate::metadata::TerminalOutputRecord::raw(pre_work, "")],
                        );
                    }
                    flush_pending_wrap(handle);
                    handle.capacity.rearm_session_only_work_recheck_at(
                        handle.output_buffer.revision(),
                        base_lines + working.rows as u64,
                        base_bytes + working.bytes as u64,
                    );
                    publish_peon_records(
                        handle,
                        &[crate::metadata::TerminalOutputRecord::raw(
                            post_work, delimiter,
                        )],
                    );
                    *published = (*published).max((working.rows + 1).min(raw_persist_lines.len()));
                } else {
                    flush_pending_wrap(handle);
                    handle.capacity.rearm_session_only_work_recheck_at(
                        handle.output_buffer.revision(),
                        base_lines + working.rows as u64,
                        base_bytes + working.bytes as u64,
                    );
                }
            };
        let apply_command = |handle: &mut crate::SessionHandle,
                             published: &mut usize,
                             rows: usize,
                             bytes: usize| {
            publish_live_range(handle, published, rows);
            // A narrow terminal can hold the quota and command together.
            // Finish that line so a later short row cannot revive the warning.
            flush_pending_wrap(handle);
            handle.capacity.record_antigravity_progress(
                handle.output_buffer.revision(),
                base_bytes + bytes as u64,
            );
        };
        match (working_boundary, command_boundary) {
            (Some(working), Some((c_rows, c_bytes)))
                if (working.rows, working.bytes) <= (c_rows, c_bytes) =>
            {
                apply_working(handle, &mut published, working);
                apply_command(handle, &mut published, c_rows, c_bytes);
            }
            (Some(working), Some((c_rows, c_bytes))) => {
                apply_command(handle, &mut published, c_rows, c_bytes);
                apply_working(handle, &mut published, working);
            }
            (Some(working), None) => {
                apply_working(handle, &mut published, working);
            }
            (None, Some((c_rows, c_bytes))) => {
                apply_command(handle, &mut published, c_rows, c_bytes);
            }
            (None, None) => {}
        }
        publish_live_range(handle, &mut published, raw_persist_lines.len());
        // Deliberately physical: `output_lines_seen` counts persisted rows,
        // not the fewer logical lines pushed into `output_buffer` above
        // (ADR 0065 Consequences).
        handle
            .capacity
            .record_output(raw_persist_lines.len() as u64, text.len() as u64);
        if handle
            .info
            .harness_id
            .as_deref()
            .or(handle.info.harness.as_deref())
            == Some("claude-code")
        {
            handle.runtime.claude_background.observe_chunk(
                &handle.scan_buf,
                text,
                std::time::Instant::now(),
            );
        }
        handle.scan_buf.push_str(text);
        const MAX_SCAN: usize = 8192;
        peon::truncate_usage_scan_buffer(&mut handle.scan_buf, MAX_SCAN);
        let has_qualifying_work_signal = consume_pending_work_signal(
            &mut handle.pending_work_signal,
            stripped,
            tokio::time::Instant::now(),
        );
        if should_infer_working(
            &handle.info.lifecycle,
            has_qualifying_work_signal,
            handle.active_work_hook
                || handle.runtime.terminal_status_active
                || handle.runtime.claude_native,
            startup_grace_ends_at,
        ) {
            update.promoted_working = true;
        }
        let cursor = handle.runtime.replay.push(data.to_vec());
        let _ = handle.runtime.output_tx.send(RuntimeEvent::Output {
            cursor,
            chunk: data.to_vec(),
        });
        update
    }

    fn schedule_output_recency_persist(&self, update: OutputSessionUpdate) {
        let Some(target) = update.output_recency_target else {
            return;
        };
        let state = self.state.clone();
        if let Some(timestamp) = update.output_recency_to_persist {
            tokio::task::spawn_blocking(move || {
                crate::session_application::SessionApplication::new(state)
                    .persist_output_recency(target, timestamp);
            });
        } else if let Some(delay) = update.output_flush_delay {
            tokio::spawn(async move {
                tokio::time::sleep(delay).await;
                tokio::task::spawn_blocking(move || {
                    persist_pending_output_recency(&state, target);
                });
            });
        }
    }

    // A single read can include both a command and a later Idle frame.
    // Evaluate the command under the status in force when its row ended.
    async fn apply_statuses_in_order(
        state: &Arc<AppState>,
        id: &str,
        run_generation: RuntimeGeneration,
        terminal_status_reader: &mut Option<super::terminal_status::Reader>,
        data: &[u8],
        rows: &[crate::metadata::TerminalOutputRecord],
    ) -> StatusScanOutcome {
        if terminal_status_reader.is_none() {
            return StatusScanOutcome::default();
        }
        let mut start = 0;
        let mut outcome = StatusScanOutcome::default();
        let newlines = data
            .iter()
            .enumerate()
            .filter_map(|(i, b)| (*b == b'\n').then_some(i + 1));
        for (index, (row, end)) in rows.iter().zip(newlines).enumerate() {
            if !antigravity_command_row(row) {
                continue;
            }
            if let Some(work_end) = Self::apply_terminal_statuses(
                state,
                id,
                run_generation,
                terminal_status_reader,
                &data[start..end],
            )
            .await
            {
                outcome.antigravity_work_end = Some(start + work_end);
            }
            start = end;
            let profile = super::terminal_status::Profile::Antigravity;
            let sessions = state.sessions.lock().unwrap();
            if sessions.get(id).is_some_and(|handle| {
                handle.runtime.run_generation() == run_generation
                    && handle.runtime.terminal_status_profile == Some(profile)
                    && handle.runtime.terminal_status_active
                    && handle.info.attention_origin() == Some(profile.origin())
                    && handle.info.attention.as_deref() == Some("working")
            }) {
                outcome.command_row = Some(index);
            }
        }
        if let Some(work_end) = Self::apply_terminal_statuses(
            state,
            id,
            run_generation,
            terminal_status_reader,
            &data[start..],
        )
        .await
        {
            outcome.antigravity_work_end = Some(start + work_end);
        }
        outcome
    }

    async fn apply_terminal_statuses(
        state: &Arc<AppState>,
        id: &str,
        run_generation: RuntimeGeneration,
        terminal_status_reader: &mut Option<super::terminal_status::Reader>,
        data: &[u8],
    ) -> Option<usize> {
        let Some(reader) = terminal_status_reader.as_mut() else {
            return None;
        };
        let statuses = reader.feed_with_ends(data);
        if statuses.is_empty() {
            return None;
        }
        let state = state.clone();
        let id = id.to_string();
        tokio::task::spawn_blocking(move || {
            let app = crate::session_application::SessionApplication::new(state);
            let mut last_rearmed_end = None;
            for (status, end) in statuses {
                let (_, rearmed) =
                    app.apply_terminal_status_for_output(&id, run_generation, status);
                if rearmed {
                    last_rearmed_end = Some(end);
                }
            }
            last_rearmed_end
        })
        .await
        .ok()
        .flatten()
    }

    async fn persist_output_side_effects(
        &mut self,
        raw_persist_lines: Vec<crate::metadata::TerminalOutputRecord>,
        promoted_working: bool,
    ) {
        if self.state.peon.config.enabled {
            self.state
                .peon
                .last_output
                .write()
                .unwrap()
                .insert(self.id.clone(), tokio::time::Instant::now());
            self.state
                .peon
                .last_inference
                .write()
                .unwrap()
                .remove(&self.id);
        }
        // Harness reports remain authoritative. This is only a fallback for
        // agents that print a conventional plan path without sending an
        // explicit planPath report.
        if let Some(plan_path) = raw_persist_lines
            .iter()
            .find_map(|line| plan_handoff::printed_plan_path(line.text()))
        {
            let state = self.state.clone();
            let id = self.id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                crate::session_application::SessionApplication::new(state)
                    .persist_printed_plan_fallback(&id, &plan_path);
            })
            .await;
        }
        if promoted_working {
            let state = self.state.clone();
            let id = self.id.clone();
            let run_generation = self.run_generation;
            let _ = tokio::task::spawn_blocking(move || {
                crate::session_application::SessionApplication::new(state)
                    .persist_process_transition(
                        &id,
                        Some(run_generation),
                        ProcessTransition::CommittedWorking,
                    );
            })
            .await;
        }
        if !raw_persist_lines.is_empty() {
            match self.persist_tx.try_send(raw_persist_lines) {
                Ok(()) => {}
                Err(tokio::sync::mpsc::error::TrySendError::Full(lines)) => {
                    self.pending_persist_batches.push_back(lines);
                }
                Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {}
            }
        }
    }

    async fn handle_driver_output(&mut self, output: DriverOutput) {
        let data = output.data;
        #[cfg(all(test, unix))]
        if self.managed_replies.is_some() {
            self.color_reply_queue
                .observe(&data, output.read_at, std::time::Instant::now());
        }
        let (raw_persist_lines, update) = ingest_driver_output_chunk(
            &self.state,
            &self.id,
            self.run_generation,
            self.startup_grace_ends_at,
            &mut self.persist_buffer,
            &mut self.persist_working_split,
            &mut self.pending_utf8,
            &mut self.terminal_status_reader,
            &mut self.initial_editor,
            &data,
        )
        .await;
        let promoted_working = update.promoted_working;
        self.schedule_output_recency_persist(update);
        self.persist_output_side_effects(raw_persist_lines, promoted_working)
            .await;
    }

    async fn handle_driver_event(&mut self, event: DriverEvent) {
        match event {
            DriverEvent::Output(output) => self.handle_driver_output(output).await,
            DriverEvent::ReaderClosed => {
                self.reader_closed = true;
                self.reader_drain_finished = true;
                self.reader_drain_deadline = None;
                #[cfg(all(test, unix))]
                if self.managed_replies.take().is_some() {
                    self.color_reply_queue = Default::default();
                }
            }
        }
    }

    async fn await_reader_shutdown(reader_handle: PtyReaderHandle, reader_closed: bool) {
        #[cfg(unix)]
        {
            let _ = reader_closed;
            if reader_handle.task.await.is_err() {
                tracing::warn!("PTY reader task failed to join");
            }
        }
        #[cfg(windows)]
        {
            let _ = reader_closed;
            let cancel_deadline = tokio::time::Instant::now() + WINDOWS_READER_CANCEL_GRACE;
            let mut last_cancel_error = None;
            while !reader_handle.thread_state.lock().unwrap().finished
                && tokio::time::Instant::now() < cancel_deadline
            {
                if let Some(error) = cancel_synchronous_reader(&reader_handle.thread_state) {
                    last_cancel_error = Some(error);
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            if reader_handle.thread_state.lock().unwrap().finished {
                if reader_handle.task.await.is_err() {
                    tracing::warn!("PTY reader task failed to join");
                }
            } else {
                tracing::error!(
                    cancel_error_kind = ?last_cancel_error.map(|error| error.kind()),
                    "Windows PTY reader did not stop within its cancellation grace"
                );
                drop(reader_handle.task);
            }
        }
        #[cfg(all(not(unix), not(windows)))]
        if reader_closed {
            if reader_handle.task.await.is_err() {
                tracing::warn!("PTY reader task failed to join");
            }
        }
    }

    fn flush_trailing_persist_buffer(
        state: &Arc<AppState>,
        id: &str,
        persist_buffer: &[u8],
        persist_working_split: Option<usize>,
        final_persist_batches: &mut VecDeque<Vec<crate::metadata::TerminalOutputRecord>>,
    ) {
        if persist_buffer.is_empty() {
            return;
        }
        let trailing = crate::metadata::TerminalOutputRecord::raw(
            String::from_utf8_lossy(persist_buffer).into_owned(),
            "",
        );
        let live_slice =
            match persist_working_split.filter(|&offset| offset <= persist_buffer.len()) {
                Some(offset) => &persist_buffer[offset..],
                None => persist_buffer,
            };
        {
            let mut sessions = state.sessions.lock().unwrap();
            if let Some(handle) = sessions.get_mut(id) {
                if !live_slice.is_empty() {
                    let live_trailing = crate::metadata::TerminalOutputRecord::raw(
                        String::from_utf8_lossy(live_slice).into_owned(),
                        "",
                    );
                    let reassembled = reassemble_peon_records(
                        &mut handle.runtime.pending_wrap_prefix,
                        std::slice::from_ref(&live_trailing),
                        handle.runtime.last_cols,
                    );
                    for line in reassembled {
                        handle.runtime.next_prompt.clear();
                        handle.runtime.peon_output_revision = handle.output_buffer.push(line);
                    }
                }
                // The bytes were already counted when their PTY read chunks
                // updated `scan_buf`; finalization adds only the newly
                // persisted physical row.
                handle.capacity.record_output(1, 0);
            }
        }
        final_persist_batches.push_back(vec![trailing]);
    }

    async fn finalize_exit(mut self) {
        self.driver_rx.close();
        self.reader_handle.cancel.store(true, Ordering::Release);
        Self::await_reader_shutdown(self.reader_handle, self.reader_closed).await;
        if let Some(observer) = self.native_observer.as_mut() {
            if let Some(failure) = observer.shutdown().await {
                self.report_guard.close(waiter::Termination::Failure);
                self.native_server_failed |= failure == NativeObserverFailure::ServerExited;
            }
        }
        let exit = self
            .child_exit
            .take()
            .expect("child exit should be present");
        if let Some(mailbox) = self.codex_mailbox.as_mut() {
            let run = self.run_generation;
            let _ = mailbox
                .drain(self.state.clone(), &self.id, &self.report_token, run)
                .await;
        }

        let mut final_persist_batches = std::mem::take(&mut self.pending_persist_batches);
        Self::flush_trailing_persist_buffer(
            &self.state,
            &self.id,
            &self.persist_buffer,
            self.persist_working_split,
            &mut final_persist_batches,
        );

        let (failure, status) = classify_driver_exit_outcome(
            exit,
            self.initial_prompt_failed,
            self.native_server_failed,
            self.kill_requested,
        );
        if !handle_runtime_exit(&self.state, &self.id, self.run_generation, status).await {
            drop(self.persist_tx);
            return;
        }
        self.report_guard.0.take();
        let event = match failure {
            Some((code, message)) => RuntimeEvent::Error {
                code: code.into(),
                message,
            },
            None => RuntimeEvent::Ended {
                status: status.into(),
            },
        };
        let _ = self.output_tx.send(event);

        let trim_state = self.state;
        let trim_id = self.id;
        let persist_tx = self.persist_tx;
        let persist_writer = self.persist_writer;
        #[cfg(test)]
        let diagnostic_cleanup_tx = self.diagnostic_cleanup_tx;
        tokio::spawn(async move {
            while let Some(lines) = final_persist_batches.pop_front() {
                let _ = persist_tx.send(lines).await;
            }
            drop(persist_tx);
            let _ = persist_writer.await;
            let _ = tokio::task::spawn_blocking(move || {
                crate::session_application::SessionApplication::new(trim_state)
                    .trim_terminal_output(&trim_id);
            })
            .await;
            #[cfg(test)]
            if let Some(tx) = diagnostic_cleanup_tx {
                tx.send_replace(true);
            }
        });
    }

    async fn run(mut self) {
        #[cfg(test)]
        if let Some(release) = self.driver_release.take() {
            tokio::time::timeout(std::time::Duration::from_secs(15), release.notified())
                .await
                .expect("test must release the PTY driver");
        }

        loop {
            if self.poll_pending_kill_and_commands() {
                continue;
            }
            #[cfg(all(test, unix))]
            if self.try_dispatch_managed_color_reply() {
                continue;
            }
            let initial_deadline = self.initial_editor_deadline();
            let wait_initial = initial_deadline.is_some()
                && self.pending_write.is_none()
                && !self.kill_requested
                && self.child_exit.is_none();
            let can_receive_control = self.can_receive_control_command();
            let can_receive_driver = should_receive_driver_events(
                self.pending_persist_batches.len(),
                self.child_exit.is_some(),
                self.reader_drain_finished,
            );
            tokio::select! {
                _ = tokio::time::sleep_until(initial_deadline.unwrap_or_else(tokio::time::Instant::now)), if wait_initial => {}
                _ = async { self.native_observer.as_mut().expect("native owner").failed.changed().await }, if self.native_observer.is_some() && !self.native_failure_handled => {
                    self.handle_native_observer_failure();
                }
                result = async { self.pending_write.as_mut().expect("pending write").finish_join().await }, if self.pending_write.is_some() => {
                    self.handle_pending_write_result(result).await;
                }
                _ = self.codex_report_interval.tick(), if self.codex_mailbox.is_some() => {
                    self.handle_codex_mailbox_tick().await;
                }
                kill_change = self.kill_rx.changed(), if self.child_exit.is_none() => {
                    if !self.handle_kill_watch_change(kill_change) {
                        break;
                    }
                }
                exit = self.child_exit_rx.recv(), if self.child_exit.is_none() => {
                    self.handle_child_exit(exit);
                }
                reserve = self.persist_tx.clone().reserve_owned(), if !self.pending_persist_batches.is_empty() => {
                    self.handle_persist_reserve(reserve);
                }
                _ = tokio::time::sleep_until(self.reader_drain_deadline.unwrap_or_else(|| {
                    tokio::time::Instant::now() + READER_EXIT_DRAIN_GRACE
                })), if self.reader_drain_deadline.is_some() => {
                    self.handle_reader_drain_timeout();
                }
                Some(command) = self.control_rx.recv(), if can_receive_control => {
                    self.pending_commands.push_back(command);
                }
                Some(event) = self.driver_rx.recv(), if can_receive_driver => {
                    self.handle_driver_event(event).await;
                }
                else => {
                    self.close_for_termination(waiter::Termination::Failure);
                    break;
                }
            }
            if should_finalize_driver_exit(
                self.child_exit.as_ref(),
                self.reader_drain_finished,
                !self.driver_rx.is_empty(),
            ) {
                self.finalize_exit().await;
                break;
            }
        }
    }
}

fn apply_instruction_scope_before_spawn(
    guard: &StartupGuard,
    instruction_scope: Option<&super::worktree_instructions::PreparedScope>,
    built: &mut BuiltPtyCommand,
    command: &harness::CommandSpec,
    #[cfg(all(test, unix))] instruction_fixture: Option<
        &Arc<super::worktree_instructions::testing::RuntimeFixture>,
    >,
) -> Result<(), StartupError> {
    // No await between final qualification/selection and PTY spawn. Scope and
    // argv are applied together, so asset drift retains the original command.
    if let Some(scope) = instruction_scope {
        if guard.is_cancelled() {
            guard.revocation.close();
            clear_workflow_report_token_if_matches(&guard.id, &built.report_token);
            return Err(StartupError::cancelled(
                "session runtime was replaced before instruction-scoped spawn",
            ));
        }
        scope.apply(&mut built.cmd, command);
    }
    #[cfg(all(test, unix))]
    if let Some(fixture) = instruction_fixture {
        fixture.capture(&built.cmd);
        clear_workflow_report_token_if_matches(&guard.id, &built.report_token);
        return Err("instruction fixture stopped at PTY spawn boundary".into());
    }
    Ok(())
}

async fn run_session_runtime(
    state: Arc<AppState>,
    mut launch: SessionRuntimeLaunch,
    extras: RuntimeStartExtras,
    captured: Option<RuntimeStartup>,
) -> Result<(), StartupError> {
    let startup = captured.ok_or_else(|| "session runtime handle is not installed".to_string())?;
    let guard = StartupGuard {
        state: state.clone(),
        id: launch.id.clone(),
        run_generation: startup.run_generation,
        kill_rx: launch.kill_rx,
        revocation: startup.revocation,
    };
    guard.check_cancelled("session runtime was deleted during startup")?;

    let terminal_status_profile = prepare_terminal_status_profile(
        startup.is_codex_session,
        startup.terminal_status_request,
        &mut launch.command,
        #[cfg(test)]
        startup.terminal_status_fixture,
    )
    .await;
    let instruction_scope = prepare_instruction_scope(
        startup.worktree_instruction_request,
        #[cfg(all(test, unix))]
        startup.instruction_fixture.as_ref(),
    )
    .await?;
    let native_selection = resolve_native_launch_plan(
        startup.is_codex_session,
        &launch.command,
        &state.integration_probe_cache,
        #[cfg(test)]
        extras.native_fixture,
    )
    .await?;
    guard.check_cancelled("session runtime was deleted during startup")?;

    isolate_codex_launch_if_needed(
        &guard,
        startup.is_codex_session,
        native_selection.plan.is_some(),
        &mut launch.command,
    )
    .await?;
    let (initial_size, pending_commands) = capture_startup_runtime_state(
        &state,
        &launch.id,
        &mut launch.control_rx,
        launch.initial_size,
    )
    .await;
    guard.check_cancelled("session runtime was deleted during startup")?;
    install_terminal_status_profile(&guard, terminal_status_profile)?;

    let pair = open_startup_pty(
        initial_size,
        #[cfg(test)]
        startup.startup_fault,
    )?;
    #[cfg(all(test, unix))]
    let managed_color = prepare_managed_color_replies(startup.terminal_color, pair.master.as_ref());

    let mut built = build_pty_command_and_env(
        &state,
        &launch.id,
        &launch.command,
        PtyCommandEnvOptions {
            is_codex_session: startup.is_codex_session,
            terminal_color_mode: startup.terminal_color.map(|color| color.mode),
            terminal_status_profile,
            managed_worktree_root: startup.managed_worktree_root,
            reporter_dir: super::agent_reporting::installed_reporter_dir(),
            #[cfg(test)]
            fixture_env: native_selection.fixture_env,
        },
    )
    .await?;
    set_workflow_report_token(&launch.id, built.report_token.clone());

    let mut native =
        start_native_codex_for_pty(&guard, native_selection.plan, &launch.command, &mut built)
            .await?;
    apply_instruction_scope_before_spawn(
        &guard,
        instruction_scope.as_ref(),
        &mut built,
        &launch.command,
        #[cfg(all(test, unix))]
        startup.instruction_fixture.as_ref(),
    )?;
    let report_token = built.report_token.clone();
    let codex_hook_report_relay = built.codex_hook_report_relay.take();
    let spawned = spawn_pty_child_and_io(
        &guard,
        pair,
        built,
        &mut native,
        #[cfg(test)]
        startup.startup_fault,
    )
    .await?;

    #[cfg(test)]
    let writer = wrap_test_pty_writer(
        &state,
        &launch.id,
        startup.run_generation,
        spawned.writer,
        #[cfg(unix)]
        managed_color.replies.as_ref(),
    );
    #[cfg(not(test))]
    let writer = spawned.writer;

    let master = Arc::new(Mutex::new(spawned.master));
    let killer = Arc::new(Mutex::new(spawned.child.clone_killer()));
    let (driver_tx, driver_rx) = make_driver_event_channel();
    #[cfg(unix)]
    let reader_pty_fd = master.lock().unwrap().as_raw_fd();
    let reader_handle = spawn_pty_reader_task(
        spawned.reader,
        driver_tx,
        #[cfg(unix)]
        reader_pty_fd,
        #[cfg(all(test, unix))]
        managed_color.replies.is_some(),
    );
    let report_guard = waiter::DriverGuard(startup.waiter.as_ref().map(waiter::Waiter::revoker));
    let child_exit_rx = spawn_child_exit_waiter(
        spawned.claude_owner,
        startup.waiter,
        spawned.child,
        #[cfg(all(test, unix))]
        managed_color.child_exited.clone(),
    );
    let (persist_tx, persist_writer) =
        spawn_output_persist_writer(state.clone(), launch.id.clone());
    let native_observer =
        start_native_observer_control(&state, &launch.id, startup.run_generation, native);
    #[cfg(test)]
    let diagnostic_cleanup_tx = install_diagnostic_cleanup_channel(&state, &launch.id);

    let mut pending_commands = VecDeque::from(pending_commands);
    let initial_editor = init_initial_editor(
        &state,
        &launch.id,
        startup.run_generation,
        spawned.startup_grace_ends_at,
        launch.initial_prompt,
        (startup.has_initial_editor, startup.initial_editor_harness),
        &mut pending_commands,
    );
    let codex_report_interval =
        super::codex_hook_report_relay::MailboxPoller::new(codex_hook_report_relay.as_ref());

    let driver = SessionDriver {
        state: state.clone(),
        id: launch.id.clone(),
        run_generation: startup.run_generation,
        startup_grace_ends_at: spawned.startup_grace_ends_at,
        output_tx: launch.output_tx,
        master,
        killer,
        report_guard,
        revocation: guard.revocation,
        #[cfg(test)]
        driver_release: startup.driver_release,
        #[cfg(test)]
        diagnostic_cleanup_tx,
        native_observer,
        native_failure_handled: false,
        native_server_failed: false,
        initial_prompt_failed: false,
        codex_mailbox: codex_hook_report_relay
            .map(super::codex_hook_report_relay::MailboxReader::new),
        report_token,
        codex_report_interval,
        writer: Some(writer),
        pending_write: None,
        #[cfg(all(test, unix))]
        managed_replies: managed_color.replies,
        #[cfg(all(test, unix))]
        managed_child_exited: managed_color.child_exited,
        #[cfg(all(test, unix))]
        color_reply_queue: super::terminal_color_write::ColorReplyQueue::default(),
        pending_commands,
        persist_buffer: Vec::new(),
        persist_working_split: None,
        pending_utf8: Vec::new(),
        terminal_status_reader: terminal_status_profile.map(super::terminal_status::Reader::new),
        pending_persist_batches: VecDeque::new(),
        kill_requested: false,
        reader_closed: false,
        reader_drain_finished: false,
        reader_drain_deadline: None,
        child_exit: None,
        initial_editor,
        control_rx: launch.control_rx,
        kill_rx: guard.kill_rx,
        exit_observed_tx: extras.exit_observed_tx,
        driver_rx,
        child_exit_rx,
        persist_tx,
        persist_writer,
        reader_handle,
    };
    let driver_task = tokio::spawn(driver.run());

    #[cfg(test)]
    {
        let mut sessions = state.sessions.lock().unwrap();
        if let Some(handle) = sessions
            .get_mut(&launch.id)
            .filter(|h| h.runtime.run_generation() == startup.run_generation)
        {
            handle.runtime.evaluation_driver_abort = Some(driver_task.abort_handle());
        }
    }
    drop(driver_task); // Dropping JoinHandle detaches; only tests retain an abort handle.

    // Give request-cancellation regressions a deterministic post-spawn window
    // after the child and driver are established but before the caller commits
    // its admission guard. This is test-only; production startup remains
    // uninterrupted here.
    #[cfg(test)]
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness;
    use crate::test_support::test_session_info;
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::AtomicU16;
    use std::sync::{Arc, Mutex, RwLock};
    use std::time::Duration;

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn claude_root_comparison_tracks_waiter_without_reaping() {
        use crate::runtime::prompt_authority::{BindResult, PromptAuthorityRegistry};
        use std::time::Instant;
        let pair = portable_pty::native_pty_system()
            .openpty(portable_pty::PtySize::default())
            .unwrap();
        let mut command = portable_pty::CommandBuilder::new("/bin/sh");
        command.env_clear();
        command.args(["-c", r#"/bin/stty raw -echo && printf R && IFS= read -r line && [ "$line" = finish ] && exit 37"#]);
        let child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        // Wait until the slave has finished configuring the terminal.
        let mut output = pair.master.try_clone_reader().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(Instant::now() < deadline, "PTY did not become ready");
            match poll_pty_fd(pair.master.as_raw_fd()) {
                PtyPollStatus::Ready => break,
                PtyPollStatus::Continue => continue,
                PtyPollStatus::Break => panic!("PTY closed before readiness"),
            }
        }
        let mut ready = [0];
        output.read_exact(&mut ready).unwrap();
        assert_eq!(ready, *b"R");
        let mut input = pair.master.take_writer().unwrap();
        let registry = PromptAuthorityRegistry::default();
        registry.issue_with_native_id("s", "claude-code", "gen", Some("old"));
        let owner = registry
            .attach_claude_root("s", "gen", child.as_ref())
            .unwrap();
        assert!(registry
            .attach_claude_root("s", "gen", child.as_ref())
            .is_none());
        let mut exit = spawn_child_exit_waiter(Some(owner), None, child, None);
        let sample = || registry.sample_claude_root("s", "gen");
        let end = || {
            registry.observe_claude_clear_end(
                "s",
                "gen",
                "old",
                std::time::Instant::now(),
                sample(),
            )
        };
        let start = |root| {
            registry
                .observe_claude_clear_start("s", "gen", "new", root)
                .map(|pair| pair.root_matched)
        };
        let mut before = sample().unwrap();
        before.inventory_start = Some(42);
        assert!(registry.observe_claude_clear_end(
            "s",
            "gen",
            "old",
            std::time::Instant::now(),
            Some(before)
        ));
        let mut after = sample().unwrap();
        after.inventory_start = Some(42);
        assert!(
            registry
                .observe_claude_clear_start("s", "gen", "new", Some(after))
                .unwrap()
                .inventory_matched
        );
        assert!(sample().is_some());
        assert!(registry.sample_claude_root("s", "wrong").is_none());
        let early = sample();
        assert!(end());
        assert_eq!(start(early), Some(false));
        assert!(end());
        assert_eq!(
            registry.observe_claude_clear_start("s", "gen", "old", sample()),
            None
        );
        assert_eq!(start(sample()), Some(true));
        assert_eq!(start(sample()), None);
        assert!(end());
        assert_eq!(start(None), Some(false));
        let mut wrong_epoch = sample().unwrap();
        wrong_epoch.epoch += 1;
        assert!(registry.observe_claude_clear_end(
            "s",
            "gen",
            "old",
            std::time::Instant::now(),
            Some(wrong_epoch)
        ));
        assert_eq!(start(sample()), Some(false));
        assert!(end());
        let stale = sample();
        input.write_all(b"finish\n").unwrap();
        let status = tokio::time::timeout(std::time::Duration::from_secs(5), exit.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(status.exit_code(), 37);
        assert!(sample().is_none());
        assert_eq!(start(stale), Some(false));
        assert_eq!(
            registry.register_native_id("s", "claude-code", "gen", "new", true, None),
            BindResult::Rejected
        );
        assert_eq!(registry.epoch("s"), Some(0));
    }

    #[cfg(unix)]
    #[test]
    fn terminal_color_driver_requires_current_live_unstopped_runtime() {
        let id = "managed-color-authority";
        let state = test_state_with_runtime_session(id);
        let generation = state.sessions.lock().unwrap()[id].runtime.run_generation();
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let reader_closed = AtomicBool::new(false);
        let child_exited = AtomicBool::new(false);
        let allowed = || {
            can_dispatch_color_reply(
                &state,
                id,
                generation,
                &stop_rx,
                &reader_closed,
                Some(&child_exited),
            )
        };
        assert!(allowed());
        {
            let _busy = state.sessions.lock().unwrap();
            assert!(!allowed());
        }
        reader_closed.store(true, Ordering::Release);
        assert!(!allowed());
        reader_closed.store(false, Ordering::Release);
        child_exited.store(true, Ordering::Release);
        assert!(!allowed());
        child_exited.store(false, Ordering::Release);
        stop_tx.send_replace(true);
        assert!(!allowed());
        stop_tx.send_replace(false);
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime =
            SessionRuntime::live(24, 80).0;
        assert!(!allowed());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn terminal_color_pending_reply_is_dropped_after_shell_exit() {
        use super::super::terminal_color::{
            TerminalColorBinding, TerminalColorMode, TerminalColorReplyPalette,
        };
        use super::super::terminal_color_write::{
            open_test_pty, ColorReplyQueue, FixedColorReply, NonblockingPty,
        };
        use std::io::ErrorKind;
        use std::os::fd::AsFd;
        use std::process::{Command, Stdio};
        use std::time::Instant;

        let id = "managed-color-exit";
        let state = test_state_with_runtime_session(id);
        let generation = state.sessions.lock().unwrap()[id].runtime.run_generation();
        let (_stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let reader_closed = AtomicBool::new(false);
        let child_exited = AtomicBool::new(false);
        let eligible = || {
            can_dispatch_color_reply(
                &state,
                id,
                generation,
                &stop_rx,
                &reader_closed,
                Some(&child_exited),
            )
        };

        let (mut master, slave) = open_test_pty();
        let mut writer = NonblockingPty::prepare(master.as_fd()).unwrap();
        // Use the slave as stdio without making the Shell a session leader.
        // On macOS a session leader's exit can make the master reject input.
        let mut child = Command::new("/bin/sh")
            .args([
                "-c",
                r#"stty raw -echo -iexten -echonl && printf '\033]11;?\007' && IFS= read -r token && [ "$token" = finish ]"#,
            ])
            .stdin(Stdio::from(slave.try_clone().unwrap()))
            .stdout(Stdio::from(slave.try_clone().unwrap()))
            .spawn()
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        let mut bytes = [0; 7];
        let mut read = 0;
        while read < bytes.len() && tokio::time::Instant::now() < deadline {
            match master.read(&mut bytes[read..]) {
                Ok(0) => break,
                Ok(n) => read += n,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("reading Shell query: {error}");
                }
            }
        }
        if bytes != *b"\x1b]11;?\x07" {
            let _ = child.kill();
            let _ = child.wait();
            panic!("expected the fresh Shell query, read {bytes:?}");
        }

        let now = Instant::now();
        let mut queue = ColorReplyQueue::default();
        queue.observe(&bytes, now, now);
        let eligible_before_finish = eligible();
        let finish_input = master.write_all(b"finish\n");
        if finish_input.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        finish_input.unwrap();
        let exited = tokio::time::timeout(Duration::from_secs(2), async {
            while child.try_wait()?.is_none() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            Ok::<(), std::io::Error>(())
        })
        .await;
        if !matches!(exited, Ok(Ok(()))) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("Shell did not exit after the finish input: {exited:?}");
        }
        // The child's wait status is cached, so the shared waiter can publish
        // the same real exit without blocking past the test deadline.
        let status = wait_for_color_child_exit(&mut child, Some(&child_exited)).unwrap();
        assert!(status.success());
        assert!(eligible_before_finish);

        // Keep the queue clock fixed to test exit independently of expiry.
        let (_, query) = queue
            .take(now)
            .expect("the original query is still pending");
        let reply = FixedColorReply::for_query(
            TerminalColorBinding {
                mode: TerminalColorMode::Dark,
                reply_palette: Some(TerminalColorReplyPalette::PhosphorV1),
            },
            query,
        )
        .unwrap();
        assert!(!writer.try_reply(&reply, eligible));
        // The parent still holds the slave. A valid reply could be written,
        // so closing the child did not make the exit-gate assertion vacuous.
        assert!(writer.try_reply(&reply, || true));
        drop(slave);
    }

    #[cfg(unix)]
    struct TerminalColorFixtureProgress {
        pending: &'static str,
        output_bytes: usize,
    }

    #[cfg(unix)]
    async fn collect_terminal_color_fixture_until(
        events: &mut broadcast::Receiver<RuntimeEvent>,
        marker: &'static str,
        progress: &mut TerminalColorFixtureProgress,
    ) -> String {
        progress.pending = marker.trim_end_matches('\n');
        let mut captured = Vec::new();
        loop {
            match events.recv().await.unwrap() {
                RuntimeEvent::Output { chunk, .. } => {
                    progress.output_bytes += chunk.len();
                    captured.extend(chunk);
                }
                event => panic!("terminal stopped before {marker}: {event:?}"),
            }
            let text = String::from_utf8_lossy(&captured);
            if text.contains(marker) {
                return text.into_owned();
            }
        }
    }

    #[cfg(unix)]
    fn confirm_terminal_color_fixture_completion(
        result: Result<(), tokio::time::error::Elapsed>,
        progress: &TerminalColorFixtureProgress,
        cleanup_wait_finished: bool,
    ) {
        result.unwrap_or_else(|error| {
            panic!(
                "managed shell did not receive the exact fresh replies: {error:?}, pending={:?}, output_bytes={}, cleanup_wait_finished={cleanup_wait_finished}",
                progress.pending, progress.output_bytes,
            )
        });
    }

    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    #[should_panic(
        expected = "pending=\"ready-for-input\", output_bytes=3, cleanup_wait_finished=true"
    )]
    async fn terminal_color_fixture_timeout_retains_partial_stage_evidence() {
        let (tx, mut events) = broadcast::channel(4);
        tx.send(RuntimeEvent::Output {
            cursor: 0,
            chunk: b"abc".to_vec(),
        })
        .unwrap();
        let mut progress = TerminalColorFixtureProgress {
            pending: "not-started",
            output_bytes: 0,
        };
        let result = tokio::time::timeout(
            Duration::from_millis(20),
            collect_terminal_color_fixture_until(&mut events, "ready-for-input\n", &mut progress),
        )
        .await;
        assert!(result.is_err());
        confirm_terminal_color_fixture_completion(result.map(|_| ()), &progress, true);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn terminal_color_driver_replies_to_fresh_output_and_never_to_replay() {
        use super::super::terminal_color::{
            TerminalColorBinding, TerminalColorMode, TerminalColorReplyPalette,
        };
        use futures_util::FutureExt;
        use std::panic::AssertUnwindSafe;

        let dir = tempfile::tempdir().unwrap();
        let id = "managed-color-driver";
        let state = test_state_with_runtime_session(id);
        let (mut runtime, control_rx) = SessionRuntime::live(24, 80);
        runtime.terminal_color = Some(TerminalColorBinding {
            mode: TerminalColorMode::Light,
            reply_palette: Some(TerminalColorReplyPalette::PhosphorV1),
        });
        let output = runtime.output_tx.clone();
        let mut events = output.subscribe();
        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.runtime = runtime;
            handle.kill_tx = kill_tx.clone();
        }
        let script = r#"
            stty raw -echo -iexten -echonl || exit 1
            printf '\033[?2004h'
            printf '\033]11;?\007'
            printf 'background='
            dd bs=1 count=25 2>/dev/null | od -An -v -tx1
            printf '\nready-for-input\n'
            token=$(dd bs=1 count=1 2>/dev/null)
            printf 'evict-input=%s\n' "$token"
            token=$(dd bs=1 count=1 2>/dev/null)
            printf 'input=%s size=' "$token"
            stty size
            printf '\033]10;?\033\\'
            printf 'foreground='
            dd bs=1 count=25 2>/dev/null | od -An -v -tx1
            printf '\nready-for-recovery\n'
            token=$(dd bs=1 count=1 2>/dev/null)
            printf 'recovery-input=%s\n' "$token"
            stty icanon echo || exit 2
            printf '\033]11;?\007\ncanonical-ready\n'
            IFS= read -r token
            printf 'canonical-input=%s\n' "$token"
            stty raw -echo -iexten -echonl || exit 3
            printf '\033]10;#112233\007\033]11;?\007'
            printf '\nafter-setter\n'
            token=$(dd bs=1 count=1 2>/dev/null)
            printf 'last-input=%s\n' "$token"
        "#;
        start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: id.into(),
                command: harness::CommandSpec {
                    program: "/bin/sh".into(),
                    args: vec!["-c".into(), script.into()],
                    cwd: dir.path().to_string_lossy().into_owned(),
                },
                initial_prompt: None,
                control_rx,
                output_tx: output,
                kill_rx,
                initial_size: PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        )
        .await
        .unwrap();

        fn hex_bytes(bytes: &[u8]) -> String {
            bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<Vec<_>>()
                .join("")
        }
        fn compact(text: &str) -> String {
            text.chars()
                .filter(|ch| !ch.is_ascii_whitespace())
                .collect()
        }

        // Keep fixed stage/byte receipts outside the cancellable observation.
        // They describe only what this synthetic test observed, not the cause.
        let mut progress = TerminalColorFixtureProgress {
            pending: "not-started",
            output_bytes: 0,
        };
        let observed = AssertUnwindSafe(tokio::time::timeout(Duration::from_secs(5), async {
            let first = collect_terminal_color_fixture_until(
                &mut events,
                "ready-for-input\n",
                &mut progress,
            )
            .await;
            assert!(
                compact(&first).contains(&format!(
                    "background={}",
                    hex_bytes(b"\x1b]11;rgb:f7f7/f8f8/f9f9\x1b\\")
                )),
                "{first:?}"
            );
            progress.pending = "attachment-replay";
            for _ in 0..2 {
                let attachment = claim_renderer_attachment(&state, id, true)
                    .ok()
                    .expect("managed attachment");
                let replay = attachment
                    .replay_chunks
                    .iter()
                    .flat_map(|(_, bytes)| bytes.iter().copied())
                    .collect::<Vec<_>>();
                assert!(replay.windows(7).any(|bytes| bytes == b"\x1b]11;?\x07"));
                let recovery = recover_attachment_output(
                    &state,
                    id,
                    &attachment.runtime_identity,
                    attachment.generation,
                    attachment.replay_from,
                )
                .expect("recover retained original output");
                assert_eq!(recovery.to, attachment.replay_to);
                assert!(recovery.checkpoint.is_none());
                assert_eq!(recovery.chunks.concat(), replay);
                release_attachment(
                    &state,
                    id,
                    &attachment.runtime_identity,
                    attachment.generation,
                );
            }
            // Evict startup output through the real reader and ReplayBuffer
            // push. The Shell waits after this marker, so the first retained
            // cursor for the next stage is independent of PTY chunking.
            state
                .sessions
                .lock()
                .unwrap()
                .get_mut(id)
                .unwrap()
                .runtime
                .replay
                .capacity = 0;
            progress.pending = "send-eviction-input";
            send_runtime_command(
                &state,
                id,
                RuntimeCommand::Input {
                    data: "g".into(),
                    accepted: None,
                },
            )
            .await
            .unwrap();
            collect_terminal_color_fixture_until(&mut events, "evict-input=g\n", &mut progress)
                .await;
            let retained_from = {
                let mut sessions = state.sessions.lock().unwrap();
                let replay = &mut sessions.get_mut(id).unwrap().runtime.replay;
                assert_eq!(replay.start_cursor(), replay.next_cursor());
                replay.capacity = DEFAULT_REPLAY_CAPACITY;
                replay.start_cursor()
            };
            assert!(retained_from > 0);
            progress.pending = "resize";
            apply_runtime_size_without_waiting_for_persistence(&state, id, 31, 97)
                .await
                .unwrap();
            progress.pending = "send-ordinary-input";
            send_runtime_command(
                &state,
                id,
                RuntimeCommand::Input {
                    data: "x".into(),
                    accepted: None,
                },
            )
            .await
            .unwrap();
            let second = collect_terminal_color_fixture_until(
                &mut events,
                "ready-for-recovery\n",
                &mut progress,
            )
            .await;
            assert!(compact(&second).contains("input=xsize=3197"), "{second:?}");
            assert!(
                compact(&second).contains(&format!(
                    "foreground={}",
                    hex_bytes(b"\x1b]10;rgb:1f1f/2323/2828\x1b\\")
                )),
                "{second:?}"
            );
            progress.pending = "gap-recovery";
            let attachment = claim_renderer_attachment(&state, id, true)
                .ok()
                .expect("managed gap-recovery attachment");
            let recovery = recover_attachment_output(
                &state,
                id,
                &attachment.runtime_identity,
                attachment.generation,
                0,
            )
            .expect("recover across an evicted prefix");
            assert_eq!(recovery.retained_from, retained_from);
            assert_eq!(recovery.to, attachment.replay_to);
            assert_eq!(
                recovery.checkpoint.as_deref(),
                Some(b"\x1b[?2004h".as_slice())
            );
            let retained = recovery.chunks.concat();
            assert_eq!(retained, second.as_bytes());
            assert!(retained.windows(8).any(|bytes| bytes == b"\x1b]10;?\x1b\\"));
            progress.pending = "send-recovery-input";
            send_runtime_command(
                &state,
                id,
                RuntimeCommand::Input {
                    data: "r".into(),
                    accepted: None,
                },
            )
            .await
            .unwrap();
            let after_recovery = collect_terminal_color_fixture_until(
                &mut events,
                "canonical-ready\n",
                &mut progress,
            )
            .await;
            assert!(
                after_recovery.contains("recovery-input=r\n"),
                "{after_recovery:?}"
            );
            progress.pending = "send-canonical-input";
            send_runtime_command(
                &state,
                id,
                RuntimeCommand::Input {
                    data: "c\n".into(),
                    accepted: None,
                },
            )
            .await
            .unwrap();
            let after_setter =
                collect_terminal_color_fixture_until(&mut events, "after-setter", &mut progress)
                    .await;
            assert!(
                after_setter.contains("canonical-input=c"),
                "{after_setter:?}"
            );
            progress.pending = "send-final-input";
            send_runtime_command(
                &state,
                id,
                RuntimeCommand::Input {
                    data: "y".into(),
                    accepted: None,
                },
            )
            .await
            .unwrap();
            let last =
                collect_terminal_color_fixture_until(&mut events, "last-input=y", &mut progress)
                    .await;
            assert!(last.contains("last-input=y"), "{last:?}");
        }))
        .catch_unwind()
        .await;
        // Stop and drain while the current-thread executor can still poll the
        // driver. A failed assertion may leave the child waiting on input.
        kill_tx.send_replace(true);
        let cleanup = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match events.recv().await {
                    Ok(RuntimeEvent::Output { .. })
                    | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    _ => break,
                }
            }
        })
        .await;
        match observed {
            // This flag means the existing drain wait settled, not that an
            // independent OS child-exit observation was made.
            Ok(result) => {
                confirm_terminal_color_fixture_completion(result, &progress, cleanup.is_ok())
            }
            Err(panic) => std::panic::resume_unwind(panic),
        }
        cleanup.expect("managed Shell fixture did not stop");
    }

    #[test]
    fn initial_prompt_uses_enter_to_submit_and_preserves_embedded_newlines() {
        for (prompt, expected) in [
            ("fix the bug", "fix the bug\r"),
            ("first line\nsecond line", "first line\nsecond line\r"),
        ] {
            let RuntimeCommand::Input { data, .. } = initial_prompt_command(prompt) else {
                panic!("initial prompt must be terminal input");
            };
            assert_eq!(data.as_bytes(), expected.as_bytes());
        }
    }

    #[test]
    fn opencode_initial_paste_waits_past_the_tui_input_reader_startup_window() {
        // OpenCode v2.0.32 enables bracketed paste ~0.1s after spawn but does
        // not start reading input until the first real render ~1.1s in; every
        // byte written in between is silently discarded. The paste must not
        // fire during that dead window even when startup output is quiet.
        let now = tokio::time::Instant::now();
        let mut initial = InitialEditorPrompt::new(
            "find new work".into(),
            now,
            now,
            initial_editor_paste_settle(Some("opencode")),
        );
        initial.observe_output(b"\x1b[?2004h", now);
        assert!(
            initial
                .next_command(now + Duration::from_millis(300), false)
                .is_none(),
            "quiet output inside the dead window must not trigger the paste"
        );
        let RuntimeCommand::Input { data, .. } = initial
            .next_command(now + Duration::from_millis(1600), false)
            .expect("paste must fire once the floor has passed")
        else {
            panic!("initial paste must be terminal input");
        };
        assert_eq!(data, "\x1b[200~find new work\x1b[201~");
    }

    #[test]
    fn claude_initial_paste_waits_past_the_tui_input_drop_window() {
        // Claude Code enables bracketed paste ~0.3s after spawn but drops
        // input written for a while afterwards (measured: sends <=0.5s after
        // paste-enable vanish). Without waiting, the prompt never arrives.
        let now = tokio::time::Instant::now();
        let mut initial = InitialEditorPrompt::new(
            "find new work".into(),
            now,
            now,
            initial_editor_paste_settle(Some("claude-code")),
        );
        initial.observe_output(b"\x1b[?2004h", now);
        assert!(
            initial
                .next_command(now + Duration::from_millis(300), false)
                .is_none(),
            "quiet output inside the dead window must not trigger the paste"
        );
        let RuntimeCommand::Input { data, .. } = initial
            .next_command(now + Duration::from_millis(1600), false)
            .expect("paste must fire once the floor has passed")
        else {
            panic!("initial paste must be terminal input");
        };
        assert_eq!(data, "\x1b[200~find new work\x1b[201~");
    }

    #[test]
    fn claude_initial_paste_never_enters_the_trust_chooser() {
        // Captured from Claude Code 2.1.292 in an untrusted folder: the
        // chooser enables bracketed paste, defaults to "No, exit", and
        // tears down with ESC[?2004l once the user decides.
        let now = tokio::time::Instant::now();
        let mut initial = InitialEditorPrompt::new(
            "find new work".into(),
            now,
            now,
            initial_editor_paste_settle(Some("claude-code")),
        )
        .with_trust_prompt_hold();
        initial.observe_output(
            b"\x1b[?2004h\x1b[1mQuick\x1b[1Csafety\x1b[1Ccheck\x1b[0m: Is this a project you created or one you trust?\r\n\xe2\x9d\xaf No, exit\r\nYes, I\x1b[1Ctrust\x1b[1Cthis\x1b[1Cfolder",
            now,
        );
        // Neither the settle nor the 10s hard timeout may deliver into it.
        for secs in [2u64, 11, 120] {
            assert!(
                initial
                    .next_command(now + Duration::from_secs(secs), false)
                    .is_none(),
                "no delivery while the trust chooser is showing ({secs}s)"
            );
        }
        // User decides; the real editor starts and enables paste again.
        let decided = now + Duration::from_secs(130);
        initial.observe_output(b"\x1b[?2004l", decided);
        initial.observe_output(b"\x1b[?2004h", decided + Duration::from_millis(500));
        assert!(initial
            .next_command(decided + Duration::from_millis(1000), false)
            .is_none());
        let RuntimeCommand::Input { data, .. } = initial
            .next_command(decided + Duration::from_millis(2100), false)
            .expect("paste must fire in the real editor")
        else {
            panic!("initial paste must be terminal input");
        };
        assert_eq!(data, "\x1b[200~find new work\x1b[201~");
    }

    #[test]
    fn codex_initial_paste_keeps_the_200ms_quiet_settle() {
        let now = tokio::time::Instant::now();
        let mut initial = InitialEditorPrompt::new(
            "find new work".into(),
            now,
            now,
            initial_editor_paste_settle(Some("codex")),
        );
        initial.observe_output(b"\x1b[?2004h", now);
        let RuntimeCommand::Input { data, .. } = initial
            .next_command(now + Duration::from_millis(300), false)
            .expect("codex has no input-drop window; quiet settle applies")
        else {
            panic!("initial paste must be terminal input");
        };
        assert_eq!(data, "\x1b[200~find new work\x1b[201~");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn initial_prompt_waits_for_editor_and_precedes_queued_input() {
        let dir = tempfile::tempdir().unwrap();
        let id = "initial-prompt-ready";
        let state = test_state_with_runtime_session(id);
        let (runtime, control_rx) = SessionRuntime::live(24, 80);
        let output = runtime.output_tx.clone();
        let mut events = output.subscribe();
        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.info.harness_id = Some("opencode".into());
            handle.pending_work_signal = Some(arm_pending_work_signal(
                "first\nsecond",
                tokio::time::Instant::now() - Duration::from_secs(11),
                Duration::ZERO,
            ));
            handle.runtime = runtime;
            handle.kill_tx = kill_tx;
        }
        // Model a TUI which starts in cooked mode, then enables raw paste input.
        // Fragment the readiness escape to exercise PTY chunk boundaries. The
        // editor must be ready well inside the two-second startup grace so the
        // accepted submission lands on the signal-replacement path: OpenCode's
        // 1.5s paste floor already consumes most of it.
        let expected = b"\x1b[200~first\nsecond\x1b[201~\rnext\r";
        let script = format!(
            "sleep 0.1; stty raw -echo; printf '\\033[?20'; printf '04h'; printf 'DELIVERED:'; dd bs=1 count={} 2>/dev/null | od -An -tx1",
            expected.len()
        );
        start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: id.into(),
                command: harness::CommandSpec {
                    program: "/bin/sh".into(),
                    args: vec!["-c".into(), script],
                    cwd: dir.path().to_string_lossy().into_owned(),
                },
                initial_prompt: Some("first\nsecond".into()),
                control_rx,
                output_tx: output,
                kill_rx,
                initial_size: PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        )
        .await
        .unwrap();
        send_runtime_command(
            &state,
            id,
            RuntimeCommand::Input {
                data: "next\r".into(),
                accepted: None,
            },
        )
        .await
        .unwrap();
        let resized = tokio::time::timeout(
            Duration::from_millis(300),
            apply_runtime_size_without_waiting_for_persistence(&state, id, 33, 99),
        )
        .await;
        if resized.is_err() {
            let _ = send_runtime_command(&state, id, RuntimeCommand::Kill).await;
        }
        assert_eq!(
            resized,
            Ok(Ok(())),
            "resize must bypass initial and queued input while the editor starts"
        );
        assert_eq!(state.sessions.lock().unwrap()[id].runtime.last_cols, 99);
        let mut transcript = Vec::new();
        let completed = tokio::time::timeout(Duration::from_secs(3), async {
            while let Ok(event) = events.recv().await {
                match event {
                    RuntimeEvent::Output { chunk, .. } => transcript.extend(chunk),
                    RuntimeEvent::Ended { .. } => break,
                    _ => {}
                }
            }
        })
        .await;
        let _ = send_runtime_command(&state, id, RuntimeCommand::Kill).await;
        assert!(
            completed.is_ok(),
            "initial prompt was lost or not submitted: {}",
            String::from_utf8_lossy(&transcript)
        );
        let text = String::from_utf8_lossy(&transcript);
        let delivered = text
            .split("DELIVERED:")
            .nth(1)
            .expect("fixture reached editor");
        let hex: String = delivered.split_whitespace().collect();
        assert_eq!(
            hex,
            "1b5b3230307e66697273740a7365636f6e641b5b3230317e0d6e6578740d"
        );
        let sessions = state.sessions.lock().unwrap();
        let signal = sessions[id]
            .pending_work_signal
            .as_ref()
            .expect("submission must replace an expired startup work signal");
        assert!(signal.expires_at > tokio::time::Instant::now() + Duration::from_secs(8));
    }

    #[test]
    fn initial_editor_paste_has_separate_enter_after_write_and_no_retry() {
        let now = tokio::time::Instant::now();
        let mut initial = InitialEditorPrompt::new("hello".into(), now, now, INITIAL_EDITOR_SETTLE);
        assert!(initial.next_command(now, false).is_none());
        initial.observe_output(b"banner\x1b[?20", now);
        assert!(initial
            .next_command(now + Duration::from_secs(1), false)
            .is_none());
        initial.observe_output(b"04h", now + Duration::from_secs(1));
        let paste_at = now + Duration::from_millis(1201);
        let Some(RuntimeCommand::Input { data, accepted }) = initial.next_command(paste_at, false)
        else {
            panic!("editor must receive the paste");
        };
        assert_eq!(data, "\x1b[200~hello\x1b[201~");
        // A slow writer must not consume the submission gap.
        let written_at = now + Duration::from_secs(2);
        assert!(initial.next_command(written_at, false).is_none());
        accepted.unwrap().send(Ok(())).unwrap();
        assert!(initial.write_completed(written_at));
        assert!(initial
            .next_command(written_at + Duration::from_millis(120), false)
            .is_none());
        let Some(RuntimeCommand::Input { data, .. }) =
            initial.next_command(written_at + Duration::from_millis(201), false)
        else {
            panic!("editor must receive Enter after paste processing");
        };
        assert_eq!(data, "\r");
        assert!(!initial.pending());
        initial.observe_output(b"\x1b[?2004h", now + Duration::from_secs(3));
        assert!(initial
            .next_command(now + Duration::from_secs(20), false)
            .is_none());
    }

    #[test]
    fn initial_editor_falls_back_once_if_paste_mode_is_disabled_or_absent() {
        for output in [b"banner".as_slice(), b"\x1b[?2004h\x1b[?2004l".as_slice()] {
            let now = tokio::time::Instant::now();
            let mut initial =
                InitialEditorPrompt::new("hello".into(), now, now, INITIAL_EDITOR_SETTLE);
            initial.observe_output(output, now);
            assert!(initial
                .next_command(now + Duration::from_secs(9), false)
                .is_none());
            let Some(RuntimeCommand::Input { data, .. }) =
                initial.next_command(now + Duration::from_secs(11), false)
            else {
                panic!("plain terminal override must not be blocked forever");
            };
            assert_eq!(data, "hello\r");
            assert!(!initial.pending());
            assert!(initial
                .next_command(now + Duration::from_secs(12), false)
                .is_none());
        }
    }

    #[test]
    fn initial_response_does_not_promote_live_attention_when_metadata_write_fails() {
        let root = tempfile::tempdir().unwrap();
        let id = "initial-response-persist-failure";
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let source = test_state_with_runtime_session(id);
        let handle = source.sessions.lock().unwrap().remove(id).unwrap();
        let generation = handle.runtime.run_generation();
        state.sessions.lock().unwrap().insert(id.into(), handle);
        let metadata = crate::test_support::test_session_metadata(
            id,
            "Initial response",
            root.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            store.write_session(&metadata);
            std::fs::create_dir(
                store
                    .sessions_dir()
                    .join(format!("{id}.json.write-blocked")),
            )
            .unwrap();
        }
        let before = state.sessions.lock().unwrap()[id].info.attention.clone();
        let now = tokio::time::Instant::now();
        let mut initial = InitialEditorPrompt::new("hello".into(), now, now, INITIAL_EDITOR_SETTLE);
        initial.submission_accepted = true;
        initial.qualifying_work_output = true;
        assert!(!complete_initial_editor_prompt(
            &state,
            id,
            generation,
            initial,
            now,
            now - Duration::from_secs(1)
        ));
        assert_eq!(state.sessions.lock().unwrap()[id].info.attention, before);
    }

    #[test]
    fn initial_response_before_write_acknowledgement_is_retained_until_acceptance() {
        for (prompt, response, accepted, should_promote, delay) in [
            (
                "hello",
                b"Thinking...".as_slice(),
                Ok(()),
                true,
                Duration::from_millis(1),
            ),
            (
                "hello",
                b"Thinking...".as_slice(),
                Err(()),
                false,
                Duration::from_millis(1),
            ),
            (
                "hello",
                b"hello".as_slice(),
                Ok(()),
                false,
                Duration::from_millis(1),
            ),
            (
                "hello",
                b"Thinking...".as_slice(),
                Ok(()),
                true,
                Duration::from_secs(11),
            ),
            (
                "",
                b"Thinking...".as_slice(),
                Ok(()),
                false,
                Duration::from_millis(1),
            ),
        ] {
            let id = "early-initial-response";
            let state = test_state_with_runtime_session(id);
            let generation = state.sessions.lock().unwrap()[id].runtime.run_generation();
            let now = tokio::time::Instant::now();
            let mut initial = InitialEditorPrompt::new(
                prompt.into(),
                now - Duration::from_secs(20),
                now - Duration::from_secs(1),
                INITIAL_EDITOR_SETTLE,
            );
            let Some(RuntimeCommand::Input {
                accepted: Some(acknowledge),
                ..
            }) = initial.next_command(now, false)
            else {
                panic!("fallback submission must expose its write result");
            };
            // Deterministically model the output select branch winning first.
            initial.observe_output(response, now + delay);
            assert_ne!(
                state.sessions.lock().unwrap()[id]
                    .info
                    .observed_status
                    .as_deref(),
                Some("working")
            );
            acknowledge.send(accepted).unwrap();
            assert_eq!(
                initial.write_completed(now + delay + Duration::from_millis(1)),
                accepted.is_ok()
            );
            let promoted = complete_initial_editor_prompt(
                &state,
                id,
                generation,
                initial,
                now + delay + Duration::from_millis(1),
                now - Duration::from_secs(1),
            );
            assert_eq!(
                promoted, should_promote,
                "early non-echo response evidence must be applied only after successful submission"
            );
            if prompt.is_empty() {
                assert!(state.sessions.lock().unwrap()[id]
                    .pending_work_signal
                    .is_none());
            }
            assert_eq!(
                state.sessions.lock().unwrap()[id]
                    .info
                    .observed_status
                    .as_deref()
                    == Some("working"),
                should_promote
            );
        }
    }

    #[tokio::test]
    async fn initial_partial_paste_write_failure_cannot_send_enter_or_arm_work() {
        struct PartialFailure(Arc<Mutex<Vec<u8>>>);
        impl Write for PartialFailure {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                let mut delivered = self.0.lock().unwrap();
                if delivered.is_empty() {
                    delivered.push(bytes[0]);
                    Ok(1)
                } else {
                    Err(std::io::ErrorKind::BrokenPipe.into())
                }
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let now = tokio::time::Instant::now();
        let mut initial = InitialEditorPrompt::new("hello".into(), now, now, INITIAL_EDITOR_SETTLE);
        initial.observe_output(b"\x1b[?2004h", now);
        let Some(RuntimeCommand::Input { data, accepted }) =
            initial.next_command(now + Duration::from_millis(201), false)
        else {
            panic!("ready editor must receive paste");
        };
        assert!(
            accepted.is_some(),
            "paste delivery must have a result before Enter can be sent"
        );
        let delivered = Arc::new(Mutex::new(Vec::new()));
        let mut write = PendingPtyWrite::start(
            Box::new(PartialFailure(delivered.clone())),
            data,
            accepted,
            tokio::sync::watch::channel(false).1,
        );
        (&mut write.task).await.unwrap();
        assert!(!initial.write_completed(now + Duration::from_millis(202)));
        assert!(initial
            .next_command(now + Duration::from_secs(1), false)
            .is_none());
        assert!(!initial.pending());
        assert!(initial.submitted.is_none());
        assert_eq!(*delivered.lock().unwrap(), b"\x1b");
    }

    #[test]
    fn initial_settle_deadline_waits_for_queued_output_before_dispatch() {
        let now = tokio::time::Instant::now();
        let mut initial = InitialEditorPrompt::new("hello".into(), now, now, INITIAL_EDITOR_SETTLE);
        initial.observe_output(b"\x1b[?2004h", now);
        assert!(initial.next_command(now + Duration::from_millis(201), true).is_none(), "queued startup output must be observed before the expired settle timer can dispatch paste");
        initial.observe_output(b"still rendering", now + Duration::from_millis(201));
        assert!(initial
            .next_command(now + Duration::from_millis(300), false)
            .is_none());
        assert!(initial
            .next_command(now + Duration::from_millis(402), false)
            .is_some());
        let mut fallback =
            InitialEditorPrompt::new("hello".into(), now, now, INITIAL_EDITOR_SETTLE);
        assert!(
            fallback
                .next_command(now + Duration::from_secs(11), true)
                .is_some(),
            "continuous output must not defeat the hard fallback bound"
        );
    }

    #[test]
    fn initial_final_write_rejection_is_a_delivery_failure_in_both_modes() {
        for paste_mode in [false, true] {
            let now = tokio::time::Instant::now();
            let mut initial =
                InitialEditorPrompt::new("hello".into(), now, now, INITIAL_EDITOR_SETTLE);
            if paste_mode {
                initial.observe_output(b"\x1b[?2004h", now);
                let Some(RuntimeCommand::Input {
                    accepted: Some(accepted),
                    ..
                }) = initial.next_command(now + Duration::from_millis(201), false)
                else {
                    panic!("paste command");
                };
                accepted.send(Ok(())).unwrap();
                assert!(initial.write_completed(now + Duration::from_millis(202)));
            }
            let Some(RuntimeCommand::Input {
                accepted: Some(accepted),
                ..
            }) = initial.next_command(now + Duration::from_secs(11), false)
            else {
                panic!("final submission command");
            };
            accepted.send(Err(())).unwrap();
            assert!(
                !initial.write_completed(now + Duration::from_secs(12)),
                "rejected Enter/fallback must reach the driver's fatal delivery path"
            );
            let id = "failed-final-submission";
            let state = test_state_with_runtime_session(id);
            let generation = state.sessions.lock().unwrap()[id].runtime.run_generation();
            assert!(!complete_initial_editor_prompt(
                &state,
                id,
                generation,
                initial,
                now + Duration::from_secs(12),
                now
            ));
            assert!(state.sessions.lock().unwrap()[id]
                .pending_work_signal
                .is_none());
        }
    }

    fn acknowledge_resize_as_startup(
        state: Arc<AppState>,
        session_id: String,
        mut control_rx: mpsc::Receiver<RuntimeCommand>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let Some(RuntimeCommand::Resize {
                rows,
                cols,
                accepted,
            }) = control_rx.recv().await
            else {
                panic!("resize command should be received");
            };
            apply_runtime_size_to_state(&state, &session_id, rows, cols);
            let persistence = schedule_terminal_size_persist(&state, &session_id, rows, cols);
            if let Some(accepted) = accepted {
                let _ = accepted.send(Ok(persistence));
            }
        })
    }

    struct GatedPtyWriter {
        delivered: Arc<Mutex<Vec<u8>>>,
        entered: Option<tokio::sync::oneshot::Sender<()>>,
        released: std::sync::mpsc::Receiver<()>,
        gate_on_flush: bool,
        fail_flush: bool,
        partial: bool,
    }

    impl GatedPtyWriter {
        fn pause(&mut self) -> std::io::Result<()> {
            if let Some(entered) = self.entered.take() {
                let _ = entered.send(());
                self.released
                    .recv_timeout(Duration::from_secs(2))
                    .map_err(|_| {
                        std::io::Error::new(std::io::ErrorKind::TimedOut, "writer gate timed out")
                    })?;
            }
            Ok(())
        }
    }

    impl Write for GatedPtyWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let count = if self.partial { 1 } else { bytes.len() };
            self.delivered
                .lock()
                .unwrap()
                .extend_from_slice(&bytes[..count]);
            if !self.gate_on_flush {
                self.pause()?;
            }
            Ok(count)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            if self.gate_on_flush {
                self.pause()?;
            }
            if self.fail_flush {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "target exited",
                ))
            } else {
                Ok(())
            }
        }
    }

    #[tokio::test]
    async fn pty_delivery_complete_prompt_cannot_become_retryable() {
        for (gate_on_flush, fail_flush, cancel) in [
            (false, false, true),
            (true, false, true),
            (true, true, false),
        ] {
            let delivered = Arc::new(Mutex::new(Vec::new()));
            let (entered, entered_rx) = tokio::sync::oneshot::channel();
            let (released, released_rx) = std::sync::mpsc::channel();
            let (accepted, accepted_rx) = tokio::sync::oneshot::channel();
            let mut write = PendingPtyWrite::start(
                Box::new(GatedPtyWriter {
                    delivered: delivered.clone(),
                    entered: Some(entered),
                    released: released_rx,
                    gate_on_flush,
                    fail_flush,
                    partial: false,
                }),
                "work\r".into(),
                Some(accepted),
                tokio::sync::watch::channel(false).1,
            );
            tokio::time::timeout(Duration::from_secs(2), entered_rx)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(*delivered.lock().unwrap(), b"work\r");
            if cancel {
                write.cancel();
            }
            released.send(()).unwrap();
            let acknowledgement = tokio::time::timeout(Duration::from_secs(2), accepted_rx)
                .await
                .unwrap()
                .unwrap();
            (&mut write.task).await.unwrap();
            assert_eq!(
                acknowledgement,
                Ok(()),
                "complete prompt must retain its reservation"
            );
        }
    }

    #[tokio::test]
    async fn pty_delivery_cancellation_stops_incomplete_prompt() {
        let delivered = Arc::new(Mutex::new(Vec::new()));
        let (entered, entered_rx) = tokio::sync::oneshot::channel();
        let (released, released_rx) = std::sync::mpsc::channel();
        let (accepted, accepted_rx) = tokio::sync::oneshot::channel();
        let mut write = PendingPtyWrite::start(
            Box::new(GatedPtyWriter {
                delivered: delivered.clone(),
                entered: Some(entered),
                released: released_rx,
                gate_on_flush: false,
                fail_flush: false,
                partial: true,
            }),
            "work\r".into(),
            Some(accepted),
            tokio::sync::watch::channel(false).1,
        );
        tokio::time::timeout(Duration::from_secs(2), entered_rx)
            .await
            .unwrap()
            .unwrap();
        write.cancel();
        released.send(()).unwrap();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), accepted_rx)
                .await
                .unwrap()
                .unwrap(),
            Err(())
        );
        (&mut write.task).await.unwrap();
        assert_eq!(*delivered.lock().unwrap(), b"w");
    }

    #[tokio::test]
    async fn pty_delivery_stop_before_writer_dispatch_rejects_input() {
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        stop_tx.send_replace(true);
        let delivered = Arc::new(Mutex::new(Vec::new()));
        let (_, released_rx) = std::sync::mpsc::channel();
        let (accepted, accepted_rx) = tokio::sync::oneshot::channel();
        let mut write = PendingPtyWrite::start(
            Box::new(GatedPtyWriter {
                delivered: delivered.clone(),
                entered: None,
                released: released_rx,
                gate_on_flush: false,
                fail_flush: false,
                partial: false,
            }),
            "work\r".into(),
            Some(accepted),
            stop_rx,
        );
        assert_eq!(accepted_rx.await.unwrap(), Err(()));
        (&mut write.task).await.unwrap();
        assert!(delivered.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn pty_delivery_stop_is_retained_before_startup_subscribes() {
        let id = "stop-before-startup";
        let state = test_state_with_runtime_session(id);
        assert_eq!(
            send_runtime_command(&state, id, RuntimeCommand::Kill).await,
            Ok(())
        );
        assert!(*state.sessions.lock().unwrap()[id]
            .kill_tx
            .subscribe()
            .borrow());
    }

    #[cfg(unix)]
    async fn wait_until_path_exists(path: &std::path::Path, deadline: tokio::time::Instant) {
        while !path.exists() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    #[cfg(unix)]
    async fn assert_pid_exits(pid: i32, deadline: tokio::time::Instant, message: &str) {
        while unsafe { libc::kill(pid, 0) } == 0 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "{message}");
    }

    #[cfg(unix)]
    async fn trigger_owned_native_lifecycle_scenario(
        scenario: usize,
        state: &Arc<AppState>,
        id: &str,
        server_pid: i32,
        tui_pid: i32,
    ) {
        if scenario == 4 {
            state.sessions.lock().unwrap()[id]
                .runtime
                .native_observer_pause
                .as_ref()
                .expect("native observer pause control")
                .send_replace(true);
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        }
        match scenario {
            1 => {
                let claim = claim_attachment(state, id).unwrap();
                release_attachment(state, id, &claim.runtime_identity, claim.generation);
                tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                assert_eq!(unsafe { libc::kill(tui_pid, 0) }, 0, "detach killed TUI");
                assert_eq!(
                    unsafe { libc::kill(server_pid, 0) },
                    0,
                    "detach killed server"
                );
                send_runtime_command(state, id, RuntimeCommand::Kill)
                    .await
                    .unwrap();
            }
            2 | 4 => unsafe {
                libc::kill(server_pid, libc::SIGTERM);
            },
            3 => {
                state.workspace.lock().unwrap().take();
            }
            _ => {}
        }
    }

    #[cfg(unix)]
    async fn recv_terminal_runtime_event(
        events: &mut broadcast::Receiver<RuntimeEvent>,
    ) -> RuntimeEvent {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                match events.recv().await {
                    Ok(event @ RuntimeEvent::Ended { .. })
                    | Ok(event @ RuntimeEvent::Error { .. }) => break event,
                    Ok(RuntimeEvent::Output { .. })
                    | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(error) => {
                        panic!("runtime event stream ended before server failure: {error}")
                    }
                }
            }
        })
        .await
        .expect("native server failure should finalize promptly")
    }

    #[cfg(unix)]
    async fn assert_owned_native_server_failure(
        scenario: usize,
        state: &Arc<AppState>,
        id: &str,
        dir: &std::path::Path,
        pids: (i32, i32),
        events: &mut broadcast::Receiver<RuntimeEvent>,
        deadline: tokio::time::Instant,
    ) {
        let (server_pid, tui_pid) = pids;
        let terminal_event = recv_terminal_runtime_event(events).await;
        assert!(
            matches!(
                terminal_event,
                RuntimeEvent::Error {
                    ref code,
                    message: _
                } if code == "codex_native_server_exited"
            ),
            "unexpected native server exit should reach the terminal as an error, got {terminal_event:?}; scenario={scenario}; server_marker={}; server_pid={server_pid}; tui_pid={tui_pid}; elapsed={:?}; status={}",
            dir.join("server-exited").exists(),
            std::time::Duration::from_secs(5)
                .saturating_sub(deadline.saturating_duration_since(tokio::time::Instant::now())),
            state.sessions.lock().unwrap()[id].info.status,
        );
        while state.sessions.lock().unwrap()[id].info.status != "error"
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(state.sessions.lock().unwrap()[id].info.status, "error");
    }

    #[cfg(unix)]
    async fn run_owned_native_lifecycle_scenario(scenario: usize) {
        let dir = tempfile::tempdir().unwrap();
        let id = format!("native-lifecycle-{}", uuid::Uuid::new_v4());
        let state = test_state_with_runtime_session(&id);
        *state.workspace.lock().unwrap() =
            crate::test_support::test_app_state_with_workspace(dir.path())
                .workspace
                .lock()
                .unwrap()
                .take();
        let authority = crate::taskmaster::publication_lifecycle::testing::Fixture::new();
        let (mut runtime, control_rx) = SessionRuntime::live(24, 80);
        runtime.evaluation_revocation = Some(authority.runtime.clone());
        let output = runtime.output_tx.clone();
        let mut events = output.subscribe();
        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&id).unwrap();
            handle.info.harness = Some("codex".into());
            handle.runtime = runtime;
            handle.kill_tx = kill_tx;
        }
        let (plan, mut environment) = super::super::codex_native::fixture_plan_and_env(
            dir.path(),
            &state.integration_probe_cache,
            true,
        );
        if scenario == 4 {
            environment.push(("FIXTURE_TUI_EXIT_ON_SERVER".into(), "yes".into()));
        }
        if scenario == 0 {
            environment.push(("FIXTURE_TUI_EXIT".into(), "yes".into()));
        }
        start_session_runtime_inner(
            state.clone(),
            SessionRuntimeLaunch {
                id: id.clone(),
                command: crate::harness::CommandSpec {
                    program: "/bin/echo".into(),
                    args: vec!["direct-fallback".into()],
                    cwd: dir.path().to_string_lossy().into_owned(),
                },
                initial_prompt: None,
                control_rx,
                output_tx: output,
                kill_rx,
                initial_size: PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
            RuntimeStartExtras {
                exit_observed_tx: None,
                native_fixture: Some((plan, environment)),
            },
        )
        .await
        .unwrap();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        wait_until_path_exists(&dir.path().join("tui-auth-presence"), deadline).await;
        assert!(
            dir.path().join("tui-auth-presence").exists(),
            "native TUI was not launched"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("tui-auth-presence")).unwrap(),
            "present\n"
        );
        let args = std::fs::read_to_string(dir.path().join("tui-args")).unwrap();
        assert!(args.contains("resume\nsaved-id\n"));
        assert!(!args.contains("--no-daemon"));
        let server_pid: i32 = std::fs::read_to_string(dir.path().join("pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let tui_pid: i32 = std::fs::read_to_string(dir.path().join("tui-pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        trigger_owned_native_lifecycle_scenario(scenario, &state, &id, server_pid, tui_pid).await;
        assert_pid_exits(
            server_pid,
            deadline,
            &format!("server survived scenario {scenario}"),
        )
        .await;
        assert_pid_exits(
            tui_pid,
            deadline,
            &format!("TUI survived scenario {scenario}"),
        )
        .await;
        if scenario == 2 || scenario == 4 {
            assert_owned_native_server_failure(
                scenario,
                &state,
                &id,
                dir.path(),
                (server_pid, tui_pid),
                &mut events,
                deadline,
            )
            .await;
        }
        while super::super::terminal_runtime::has_workflow_report_capability(&id)
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(!super::super::terminal_runtime::has_workflow_report_capability(&id));
        assert!(
            !authority.can_respond(),
            "synthetic native exit/failure must close its exact binding"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn owned_native_lifecycle_exit_detach_server_failure_and_workspace_shutdown() {
        for scenario in 0..5 {
            run_owned_native_lifecycle_scenario(scenario).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn owned_native_cancel_during_readiness_cleans_up_without_tui_or_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let id = format!("native-cancel-{}", uuid::Uuid::new_v4());
        let state = test_state_with_runtime_session(&id);
        let (runtime, control_rx) = SessionRuntime::live(24, 80);
        let output = runtime.output_tx.clone();
        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&id).unwrap();
            handle.info.harness = Some("codex".into());
            handle.runtime = runtime;
            handle.kill_tx = kill_tx.clone();
        }
        let (plan, mut environment) = super::super::codex_native::fixture_plan_and_env(
            dir.path(),
            &state.integration_probe_cache,
            false,
        );
        environment.push(("FIXTURE_MODE".into(), "hang".into()));
        let run = tokio::spawn(start_session_runtime_inner(
            state.clone(),
            SessionRuntimeLaunch {
                id: id.clone(),
                command: crate::harness::CommandSpec {
                    program: "/bin/echo".into(),
                    args: vec!["direct-fallback".into()],
                    cwd: dir.path().to_string_lossy().into_owned(),
                },
                initial_prompt: None,
                control_rx,
                output_tx: output,
                kill_rx,
                initial_size: PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
            RuntimeStartExtras {
                exit_observed_tx: None,
                native_fixture: Some((plan, environment)),
            },
        ));
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        while !dir.path().join("pid").exists() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let pid: i32 = std::fs::read_to_string(dir.path().join("pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(super::super::terminal_runtime::has_workflow_report_capability(&id));
        kill_tx.send_replace(true);
        assert!(tokio::time::timeout_at(deadline, run)
            .await
            .unwrap()
            .unwrap()
            .is_err());
        // Cancellation signals the owned process synchronously, but the
        // dedicated reaper thread may not have collected its zombie yet.
        // Keep cleanup bounded by the same deadline as cancellation itself.
        while unsafe { libc::kill(pid, 0) } == 0 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0);
        assert!(!dir.path().join("tui-pid").exists());
        assert!(!super::super::terminal_runtime::has_workflow_report_capability(&id));
    }

    #[test]
    fn decode_output_chunk_preserves_split_utf8_banner_glyph() {
        let mut pending = Vec::new();

        assert_eq!(decode_output_chunk(&mut pending, b"\xe2\x96"), "");
        assert_eq!(pending, b"\xe2\x96");
        assert_eq!(
            decode_output_chunk(&mut pending, b"\xa0monthly usage limit reached"),
            "■monthly usage limit reached"
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn antigravity_command_completion_requires_native_styling_and_a_finished_row() {
        use crate::metadata::TerminalOutputRecord;
        let prefix = "\x1b[32m●\x1b[m \x1b[1;33mRan\x1b[m ";
        let detail = "\x1b[37m(git status)\x1b[m";
        for count in ["", "2 commands "] {
            let row = format!("{prefix}{count}{detail}");
            assert!(antigravity_command_row(&TerminalOutputRecord::raw(
                &row, "\r\n"
            )));
            assert!(!antigravity_command_row(&TerminalOutputRecord::raw(
                &row, ""
            )));
            assert!(!antigravity_command_row(&TerminalOutputRecord::raw(
                format!("> {row}"),
                "\n"
            )));
        }
        for row in ["● Ran 2 commands (git status)", "Running…", prefix] {
            assert!(!antigravity_command_row(&TerminalOutputRecord::raw(
                row, "\n"
            )));
        }
    }

    #[test]
    fn antigravity_command_completion_recognizes_in_place_ran_and_styled_tool_rows() {
        use crate::metadata::TerminalOutputRecord;
        for row in [
            "\x1b[18D\x1b[33;1mRan\x1b[m \x1b[37m(rg -n foo)\x1b[m",
            "\x1b[4D\x1b[1;33mRan\x1b[m 2 commands \x1b[37m(git status)\x1b[m",
            "\x1b[32m●\x1b[m \x1b[33;1mRan\x1b[m \x1b[37m(git status)\x1b[m",
            "\x1b[32m●\x1b[m \x1b[1;33mEdited\x1b[m 1 file \x1b[37m(src/main.rs)\x1b[m",
            "\x1b[32m●\x1b[m \x1b[1;33mRead\x1b[m 2 files \x1b[37m(a.rs · b.rs)\x1b[m",
            "\x1b[32m●\x1b[m \x1b[1;33mSpawned\x1b[m 1 subagent \x1b[37m(ctrl+o to expand)\x1b[m",
            "\x1b[32m●\x1b[m \x1b[1;33mScheduled\x1b[m 1 timer \x1b[37m(720s: Babysit)\x1b[m",
        ] {
            assert!(
                antigravity_command_row(&TerminalOutputRecord::raw(row, "\r\n")),
                "expected styled Antigravity completed tool row to match: {row:?}"
            );
            assert!(
                !antigravity_command_row(&TerminalOutputRecord::raw(row, "")),
                "unterminated row must not match: {row:?}"
            );
            assert!(
                !antigravity_command_row(&TerminalOutputRecord::raw(format!("> {row}"), "\n")),
                "prompt echo must not match: {row:?}"
            );
        }
        for rejected in [
            "● Edited 1 file (src/main.rs)",
            "Ran (git status)",
            "\x1b[32m●\x1b[m \x1b[1;33mRunning\x1b[m \x1b[37m(git status)\x1b[m",
            "\x1b[fooD\x1b[33;1mRan\x1b[m \x1b[37m(git status)\x1b[m",
            "\x1b[D\x1b[33;1mRan\x1b[m \x1b[37m(git status)\x1b[m",
        ] {
            assert!(
                !antigravity_command_row(&TerminalOutputRecord::raw(rejected, "\n")),
                "unexpected match: {rejected:?}"
            );
        }
    }

    #[tokio::test]
    async fn antigravity_same_read_repaint_working_and_clean_output_clears_capped() {
        let dir = tempfile::tempdir().unwrap();
        let id = "agy-same-read";
        let state = test_state_with_runtime_session(id);
        let metadata_root = dir.path().join("metadata");
        *state.workspace.lock().unwrap() = Some(crate::WorkspaceState {
            adopted_identity: None,
            evaluation_revocation: None,
            path: dir.path().into(),
            metadata: crate::metadata::MetadataStore::new(&metadata_root),
            workflow_observations: crate::workflow_observations::WorkflowObservationStore::open(
                metadata_root.clone(),
            )
            .unwrap(),
            recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                metadata_root,
            )
            .unwrap(),
            lease: None,
        });
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Antigravity same-read test",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.harness = "antigravity".into();
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.terminal_outcome = None;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        let generation = {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.info.harness_id = Some("antigravity".into());
            handle.info.harness = Some("antigravity".into());
            handle.info.lifecycle = "alive".into();
            handle.info.lifecycle_phase = "active".into();
            handle.runtime.last_cols = 200;
            handle.runtime.terminal_status_profile =
                Some(crate::runtime::terminal_status::Profile::Antigravity);
            let initial = "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h.\n";
            handle.output_buffer.push(initial.trim().to_string());
            handle.scan_buf.push_str(initial);
            handle.capacity.record_output(1, initial.len() as u64);
            handle.capacity.at_usage_limit_latched = true;
            handle.capacity.session_only_latch = true;
            handle.runtime.run_generation()
        };

        let mut persist_buffer = Vec::new();
        let mut persist_working_split = None;
        let mut pending_utf8 = Vec::new();
        let mut reader = Some(crate::runtime::terminal_status::Reader::new(
            crate::runtime::terminal_status::Profile::Antigravity,
        ));
        let mut initial_editor = None;

        // One DriverOutput read containing an old quota repaint, a Working
        // OSC 7501 frame, and clean output after Working must clear Capped.
        let same_read_recovery = concat!(
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h.\n",
            "\x1b]7501;state=working:app=antigravity\x07",
            "All done.\n",
        )
        .as_bytes();
        let _ = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            same_read_recovery,
        )
        .await;

        let infos = crate::session_projection::SessionProjection::new(state.clone())
            .list()
            .unwrap();
        let info = infos.iter().find(|s| s.id == id).unwrap();
        assert_eq!(
            info.at_usage_limit,
            Some(false),
            "same-read old quota repaint before Working + clean output after Working must clear Capped"
        );

        // Re-latch and verify a NEW quota warning arriving AFTER Working in
        // the same DriverOutput read still wins and keeps Capped latched.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.capacity.at_usage_limit_latched = true;
            handle.capacity.session_only_latch = true;
            handle.capacity.resume_scan_origin = None;
        }
        let same_read_still_capped = concat!(
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h.\n",
            "\x1b]7501;state=working:app=antigravity\x07",
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 3h.\n",
        )
        .as_bytes();
        let _ = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            same_read_still_capped,
        )
        .await;

        let infos = crate::session_projection::SessionProjection::new(state.clone())
            .list()
            .unwrap();
        let info = infos.iter().find(|s| s.id == id).unwrap();
        assert_eq!(
            info.at_usage_limit,
            Some(true),
            "new quota warning after Working in the same read must keep Capped latched"
        );
        assert_eq!(info.usage_limit_reset_hint.as_deref(), Some("Resets in 3h"));

        // No newline before Working (CR-overwritten TUI row): capacity must
        // honor the Working offset inside the combined row without altering
        // the persisted terminal-history record or dropping a post-Working
        // quota warning on the same row.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.capacity.at_usage_limit_latched = true;
            handle.capacity.session_only_latch = true;
            handle.capacity.resume_scan_origin = None;
        }
        let cr_recovery = concat!(
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h.\r",
            "\x1b]7501;state=working:app=antigravity\x07",
            "All done.\n",
        )
        .as_bytes();
        let (history_rows, _) = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            cr_recovery,
        )
        .await;
        assert_eq!(
            history_rows.len(),
            1,
            "terminal history must retain the single combined physical record unchanged"
        );
        assert!(history_rows[0].text().contains("Individual quota reached"));
        assert!(history_rows[0].text().ends_with("All done."));

        let infos = crate::session_projection::SessionProjection::new(state.clone())
            .list()
            .unwrap();
        let info = infos.iter().find(|s| s.id == id).unwrap();
        assert_eq!(
            info.at_usage_limit,
            Some(false),
            "CR-separated old quota before Working + clean output after Working must clear Capped"
        );

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.capacity.at_usage_limit_latched = true;
            handle.capacity.session_only_latch = true;
            handle.capacity.resume_scan_origin = None;
        }
        let cr_still_capped = concat!(
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h.\r",
            "\x1b]7501;state=working:app=antigravity\x07",
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 4h.\n",
        )
        .as_bytes();
        let _ = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            cr_still_capped,
        )
        .await;
        let infos = crate::session_projection::SessionProjection::new(state.clone())
            .list()
            .unwrap();
        let info = infos.iter().find(|s| s.id == id).unwrap();
        assert_eq!(
            info.at_usage_limit,
            Some(true),
            "new quota warning after Working on a CR-separated row must keep Capped latched"
        );
        assert_eq!(info.usage_limit_reset_hint.as_deref(), Some("Resets in 4h"));

        // Two-read split across `persist_buffer`: Read 1 ends right after the
        // Working OSC frame with no newline; Read 2 terminates the row with
        // clean output. Capacity must preserve the Working split across reads
        // without changing the combined terminal-history record.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.capacity.at_usage_limit_latched = true;
            handle.capacity.session_only_latch = true;
            handle.capacity.resume_scan_origin = None;
        }
        let split_read_1 = concat!(
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h.\r",
            "\x1b]7501;state=working:app=antigravity\x07",
        )
        .as_bytes();
        let (rows_1, _) = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            split_read_1,
        )
        .await;
        assert!(rows_1.is_empty(), "read 1 has no newline yet");

        let (rows_2, _) = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            b"All done.\n",
        )
        .await;
        assert_eq!(
            rows_2.len(),
            1,
            "terminal history must retain the single combined physical record across reads"
        );
        assert!(rows_2[0].text().contains("Individual quota reached"));
        assert!(rows_2[0].text().ends_with("All done."));

        let infos = crate::session_projection::SessionProjection::new(state.clone())
            .list()
            .unwrap();
        let info = infos.iter().find(|s| s.id == id).unwrap();
        assert_eq!(
            info.at_usage_limit,
            Some(false),
            "two-read persist_buffer split with Working then clean output must clear Capped"
        );

        // Two-read split where Read 2 carries a NEW quota warning after Working
        // must keep Capped latched with the new reset hint.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.capacity.at_usage_limit_latched = true;
            handle.capacity.session_only_latch = true;
            handle.capacity.resume_scan_origin = None;
        }
        let _ = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            split_read_1,
        )
        .await;
        let _ = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            b"\xe2\x9a\xa0 Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 5h.\n",
        )
        .await;
        let infos = crate::session_projection::SessionProjection::new(state.clone())
            .list()
            .unwrap();
        let info = infos.iter().find(|s| s.id == id).unwrap();
        assert_eq!(
            info.at_usage_limit,
            Some(true),
            "two-read persist_buffer split with a new post-Working quota warning must keep Capped latched"
        );
        assert_eq!(info.usage_limit_reset_hint.as_deref(), Some("Resets in 5h"));

        // Three-read split where an intermediate read has no newline preserves
        // the Working boundary until the row finally terminates.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.capacity.at_usage_limit_latched = true;
            handle.capacity.session_only_latch = true;
            handle.capacity.resume_scan_origin = None;
        }
        let split_three_1 = concat!(
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h.\r",
            "\x1b]7501;state=working:app=antigravity\x07All ",
        )
        .as_bytes();
        let _ = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            split_three_1,
        )
        .await;
        let _ = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            b"still ",
        )
        .await;
        let _ = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            b"done.\n",
        )
        .await;
        let infos = crate::session_projection::SessionProjection::new(state.clone())
            .list()
            .unwrap();
        let info = infos.iter().find(|s| s.id == id).unwrap();
        assert_eq!(
            info.at_usage_limit,
            Some(false),
            "three-read persist_buffer split must preserve the Working boundary until row termination"
        );

        // 64 KiB (`MAX_PARTIAL_PERSIST_BYTES`) partial flush across a Working
        // frame without a newline must keep the pre-Working partial flush
        // behind `antigravity_progress` and clear Capped once post-Working
        // output terminates.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.capacity.at_usage_limit_latched = true;
            handle.capacity.session_only_latch = true;
            handle.capacity.resume_scan_origin = None;
        }
        let quota_prefix = "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h.\r";
        let mut near_cap = quota_prefix.as_bytes().to_vec();
        near_cap.resize(MAX_PARTIAL_PERSIST_BYTES - 128, b' ');
        let (rows_a, _) = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            &near_cap,
        )
        .await;
        assert!(rows_a.is_empty());

        let mut push_over_cap = vec![b' '; 256];
        push_over_cap.extend_from_slice(b"\x1b]7501;state=working:app=antigravity\x07All done.");
        let (rows_b, _) = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            &push_over_cap,
        )
        .await;
        assert_eq!(rows_b.len(), 1, "exceeding 64 KiB flushes one partial row");

        let _ = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            b"\n",
        )
        .await;
        let infos = crate::session_projection::SessionProjection::new(state.clone())
            .list()
            .unwrap();
        let info = infos.iter().find(|s| s.id == id).unwrap();
        assert_eq!(
            info.at_usage_limit,
            Some(false),
            "64 KiB partial flush before Working must not revive Capped after Working"
        );

        // Exit flush (`flush_trailing_persist_buffer`) must also honor
        // `persist_working_split` for live `output_buffer` while persisting
        // the full unsplit trailing record in terminal history.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.capacity.at_usage_limit_latched = true;
            handle.capacity.session_only_latch = true;
            handle.capacity.resume_scan_origin = None;
        }
        let exit_unterminated = concat!(
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h.\r",
            "\x1b]7501;state=working:app=antigravity\x07All done.",
        )
        .as_bytes();
        let _ = ingest_driver_output_chunk(
            &state,
            id,
            generation,
            tokio::time::Instant::now(),
            &mut persist_buffer,
            &mut persist_working_split,
            &mut pending_utf8,
            &mut reader,
            &mut initial_editor,
            exit_unterminated,
        )
        .await;
        let mut final_batches = VecDeque::new();
        SessionDriver::flush_trailing_persist_buffer(
            &state,
            id,
            &persist_buffer,
            persist_working_split,
            &mut final_batches,
        );
        assert_eq!(final_batches.len(), 1);
        assert!(final_batches[0][0]
            .text()
            .contains("Individual quota reached"));
        assert!(final_batches[0][0].text().ends_with("All done."));
        let infos = crate::session_projection::SessionProjection::new(state.clone())
            .list()
            .unwrap();
        let info = infos.iter().find(|s| s.id == id).unwrap();
        assert_eq!(
            info.at_usage_limit,
            Some(false),
            "exit flush must not revive pre-Working quota bytes after Working"
        );
    }

    pub(super) fn test_state_with_runtime_session(id: &str) -> Arc<crate::AppState> {
        let state = Arc::new(crate::AppState {
            sessions: Default::default(),
            projection_lock: Mutex::new(()),
            input_fence_metrics: Default::default(),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(None),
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

        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.to_string(),
            crate::SessionHandle {
                info: test_session_info(id.to_string(), "Runtime Test", "/tmp", "running", "now"),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: SessionRuntime::detached_test(),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        state
    }

    #[cfg(unix)]
    async fn delete_during_codex_probe(help_exit: u8, deletion_transition_completed: bool) {
        let dir = tempfile::tempdir().unwrap();
        let id = format!("codex-probe-delete-{help_exit}-{deletion_transition_completed}");
        let state = test_state_with_runtime_session(&id);
        let metadata_root = dir.path().join("metadata");
        *state.workspace.lock().unwrap() = Some(crate::WorkspaceState {
            adopted_identity: None,
            evaluation_revocation: None,
            path: dir.path().into(),
            metadata: crate::metadata::MetadataStore::new(&metadata_root),
            workflow_observations: crate::workflow_observations::WorkflowObservationStore::open(
                metadata_root.clone(),
            )
            .unwrap(),
            recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                metadata_root,
            )
            .unwrap(),
            lease: None,
        });
        let mut meta = crate::test_support::test_session_metadata(
            &id,
            "Probe deletion",
            dir.path().display().to_string(),
            "creating",
            "now",
            "now",
        );
        meta.harness = "codex".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let executable = dir.path().join("codex-delete-fixture");
        std::fs::write(
            &executable,
            format!(
                r#"#!/bin/sh
if [ "$1" = --help ]; then
  : > help-started
  while [ ! -f help-release ]; do sleep 0.01; done
  printf '  --no-daemon  independent\n'
  exit {help_exit}
fi
: > launched
"#
            ),
        )
        .unwrap();
        crate::test_support::make_test_executable(&executable);
        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();
        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&id).unwrap();
            handle.info.harness = Some("codex".into());
            handle.info.harness_id = Some("codex".into());
            handle.info.status = "creating".into();
            handle.info.lifecycle_phase = "creating".into();
            handle.runtime = runtime;
            handle.kill_tx = kill_tx;
        }
        let runtime_task = tokio::spawn(start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: id.clone(),
                command: harness::CommandSpec {
                    program: executable.display().to_string(),
                    args: vec![],
                    cwd: dir.path().display().to_string(),
                },
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        ));
        tokio::time::timeout(Duration::from_secs(5), async {
            while !dir.path().join("help-started").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("probe must reach the fixture's release barrier");
        if deletion_transition_completed {
            crate::session_application::SessionApplication::new(state.clone())
                .delete_session(&id)
                .await
                .unwrap();
            assert_eq!(
                state.sessions.lock().unwrap()[&id].info.lifecycle_phase,
                "ending"
            );
        } else {
            // delete_session sends this signal before awaiting its status write.
            state.sessions.lock().unwrap()[&id]
                .kill_tx
                .send(true)
                .unwrap();
            assert_eq!(
                state.sessions.lock().unwrap()[&id].info.lifecycle_phase,
                "creating"
            );
        }
        std::fs::write(dir.path().join("help-release"), "").unwrap();
        assert!(runtime_task.await.unwrap().is_err());
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if state.sessions.lock().unwrap()[&id].info.lifecycle_phase == "ended" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("deleted pre-spawn generation must finalize");
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(sessions[&id].info.status, "killed");
        assert!(!sessions[&id].runtime.startup_spawned());
        assert!(
            !dir.path().join("launched").exists(),
            "deleted probe must not launch the coding tool"
        );
    }

    // Removing failure finalization leaves the deleted generation stuck in ending.
    #[cfg(unix)]
    #[tokio::test]
    async fn codex_failed_probe_finalizes_concurrent_deletion() {
        delete_during_codex_probe(1, true).await;
    }

    // Removing the post-probe deletion gate spawns the already-deleted coding tool.
    #[cfg(unix)]
    #[tokio::test]
    async fn codex_successful_probe_does_not_spawn_after_concurrent_deletion() {
        delete_during_codex_probe(0, true).await;
    }

    // A failed probe must honor the deletion signal before its status write.
    #[cfg(unix)]
    #[tokio::test]
    async fn codex_failed_probe_honors_cancellation_before_status_transition() {
        delete_during_codex_probe(1, false).await;
    }

    // Removing launch isolation would make both PTY children use the first
    // session's reporting environment, as Codex's shared daemon did live.
    #[cfg(unix)]
    #[tokio::test]
    async fn codex_launch_and_resume_keep_separate_reporting_environments() {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("codex-fixture");
        std::fs::write(&executable, r#"#!/bin/sh
if [ "$1" = "--help" ]; then
  printf 'Options:\n      --no-daemon  Run without the shared background server\n'
  exit 0
fi
isolated=no
if [ "$1" = "--no-daemon" ]; then isolated=yes; shift; fi
if [ "$isolated" = no ]; then
  if [ ! -f daemon-env ]; then
    printf '%s\n%s\n' "$ORKWORKS_SESSION_ID" "$ORKWORKS_CODEX_SESSION_REPORT_DIR" > daemon-env
  fi
  cp daemon-env "$ORKWORKS_SESSION_ID.env"
else
  printf '%s\n%s\n' "$ORKWORKS_SESSION_ID" "$ORKWORKS_CODEX_SESSION_REPORT_DIR" > "$ORKWORKS_SESSION_ID.env"
fi
# The parent treats the final args file as readiness for all fixture evidence.
printf '%s\n' "$@" > "$ORKWORKS_SESSION_ID.args.tmp" &&
  mv "$ORKWORKS_SESSION_ID.args.tmp" "$ORKWORKS_SESSION_ID.args"
"#).unwrap();
        crate::test_support::make_test_executable(&executable);
        let mut mailboxes = Vec::new();
        for (id, args) in [
            ("codex-isolated-launch", vec!["--model", "test-model"]),
            ("codex-isolated-resume", vec!["resume", "exact-native-id"]),
        ] {
            let state = test_state_with_runtime_session(id);
            let (runtime, control_rx) =
                SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
            let output_tx = runtime.output_tx.clone();
            {
                let mut sessions = state.sessions.lock().unwrap();
                let handle = sessions.get_mut(id).unwrap();
                handle.info.harness = Some("codex".into());
                handle.info.harness_id = Some("codex".into());
                handle.runtime = runtime;
            }
            let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);
            start_session_runtime(
                state,
                SessionRuntimeLaunch {
                    id: id.into(),
                    command: harness::CommandSpec {
                        program: executable.display().to_string(),
                        args: args.iter().map(|arg| (*arg).into()).collect(),
                        cwd: dir.path().display().to_string(),
                    },
                    initial_prompt: None,
                    control_rx,
                    output_tx,
                    kill_rx,
                    initial_size: PtySize {
                        rows: DEFAULT_TERMINAL_ROWS,
                        cols: DEFAULT_TERMINAL_COLS,
                        pixel_width: 0,
                        pixel_height: 0,
                    },
                },
            )
            .await
            .unwrap();
            let environment_path = dir.path().join(format!("{id}.env"));
            for _ in 0..100 {
                if dir.path().join(format!("{id}.args")).exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let environment = std::fs::read_to_string(environment_path).unwrap();
            let mut fields = environment.lines();
            assert_eq!(fields.next(), Some(id));
            mailboxes.push(fields.next().unwrap().to_string());
            assert_eq!(
                std::fs::read_to_string(dir.path().join(format!("{id}.args"))).unwrap(),
                args.join("\n") + "\n"
            );
        }
        assert_ne!(mailboxes[0], mailboxes[1]);
        assert!(
            !dir.path().join("daemon-env").exists(),
            "no session may seed a shared daemon environment"
        );
    }

    #[tokio::test]
    async fn exit_drain_consumes_a_queued_codex_report() {
        let id = format!("codex-exit-drain-{}", uuid::Uuid::new_v4());
        let state = test_state_with_runtime_session(&id);
        let (generation, token) = {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&id).unwrap();
            handle.info.harness = Some("codex".into());
            handle.info.harness_id = Some("codex".into());
            handle.info.lifecycle = "alive".into();
            handle.info.lifecycle_phase = "active".into();
            (
                handle.runtime.run_generation(),
                "exit-drain-token".to_string(),
            )
        };
        crate::runtime::terminal_runtime::set_workflow_report_token(&id, token.clone());
        let relay = crate::runtime::codex_hook_report_relay::CodexHookReportRelay::new().unwrap();
        let report_path = relay
            .mailbox_path()
            .join(format!("{}.json", uuid::Uuid::new_v4().simple()));
        std::fs::write(
            &report_path,
            serde_json::json!({
                "report": {
                    "harnessSessionId": "queued-before-exit",
                    "source": "codex_hook",
                    "confidence": 0.98,
                    "hookFingerprint": "a".repeat(64)
                }
            })
            .to_string(),
        )
        .unwrap();

        #[cfg(windows)]
        {
            let poller = super::super::codex_hook_report_relay::MailboxPoller::new(Some(&relay));
            drop(poller);
        }
        let mut mailbox = crate::runtime::codex_hook_report_relay::MailboxReader::new(relay);
        let outcome = mailbox.drain(state, &id, &token, generation).await;

        crate::runtime::terminal_runtime::clear_workflow_report_token(&id);
        assert_eq!(outcome.reports_consumed, 1);
        assert!(!report_path.exists(), "exit must drain the queued report");
    }

    #[test]
    fn forgotten_session_cleanup_removes_label_epoch_but_ended_cleanup_preserves_it() {
        let _lease_guard = crate::runtime::peon_runtime::diagnostic_test_guard();
        let state = test_state_with_runtime_session("epoch-cleanup");
        state
            .peon
            .label_epochs
            .write()
            .unwrap()
            .insert("epoch-cleanup".into(), 3);

        crate::session_application::SessionApplication::new(state.clone())
            .clear_ended_session_tracking("epoch-cleanup");
        assert_eq!(
            state.peon.label_epochs.read().unwrap().get("epoch-cleanup"),
            Some(&3)
        );

        crate::session_application::SessionApplication::new(state.clone())
            .clear_forgotten_session_tracking("epoch-cleanup");
        assert!(!state
            .peon
            .label_epochs
            .read()
            .unwrap()
            .contains_key("epoch-cleanup"));
    }

    #[test]
    fn forgotten_session_cleanup_removes_queued_label_work() {
        let state = test_state_with_runtime_session("label-cleanup");
        state.peon.label_hint.write().unwrap().insert(
            "label-cleanup".into(),
            crate::LabelHint {
                text: "hello".into(),
                epoch: 0,
                from_initial_prompt: false,
                context: Vec::new(),
            },
        );
        state
            .peon
            .label_pending
            .write()
            .unwrap()
            .insert("label-cleanup".into());

        crate::session_application::SessionApplication::new(state.clone())
            .clear_forgotten_session_tracking("label-cleanup");

        assert!(!state
            .peon
            .label_hint
            .read()
            .unwrap()
            .contains_key("label-cleanup"));
        assert!(!state
            .peon
            .label_pending
            .read()
            .unwrap()
            .contains("label-cleanup"));
    }

    #[test]
    fn session_runtime_starts_detached() {
        let runtime = SessionRuntime::detached_test();
        assert!(runtime.attached_generation().is_none());
        assert_eq!(runtime.last_size(), (24, 80));
    }

    #[test]
    fn output_recency_updates_live_state_and_coalesces_persistence() {
        let mut runtime = SessionRuntime::detached_test();
        let first = "2026-07-29T10:00:00Z".to_string();
        let second = "2026-07-29T10:00:01Z".to_string();
        let start = tokio::time::Instant::now();

        assert_eq!(
            runtime.record_output_recency(first.clone(), start),
            Some(first.clone())
        );
        assert_eq!(
            runtime
                .record_output_recency(second.clone(), start + std::time::Duration::from_secs(1)),
            None
        );
        assert_eq!(
            runtime.schedule_output_recency_flush(start + std::time::Duration::from_secs(1)),
            Some(std::time::Duration::from_secs(4))
        );
        assert_eq!(
            runtime.flush_output_recency(start + OUTPUT_RECENCY_PERSIST_INTERVAL),
            Some(second)
        );
    }

    #[test]
    fn output_recency_timer_owns_the_write_when_output_arrives_at_the_deadline() {
        use std::time::Duration;

        let mut runtime = SessionRuntime::detached_test();
        let start = tokio::time::Instant::now();
        runtime
            .record_output_recency("first".into(), start)
            .unwrap();
        let next = start + Duration::from_secs(1);
        assert_eq!(runtime.record_output_recency("next".into(), next), None);
        assert_eq!(
            runtime.schedule_output_recency_flush(next),
            Some(Duration::from_secs(4))
        );

        let deadline = start + OUTPUT_RECENCY_PERSIST_INTERVAL;
        assert_eq!(
            runtime.record_output_recency("newest".into(), deadline),
            None
        );
        assert_eq!(
            runtime.flush_output_recency(deadline).as_deref(),
            Some("newest")
        );
    }

    #[test]
    fn output_recency_timer_starts_a_new_persistence_interval() {
        use std::time::Duration;

        let mut runtime = SessionRuntime::detached_test();
        let start = tokio::time::Instant::now();
        runtime
            .record_output_recency("first".into(), start)
            .unwrap();
        let next = start + Duration::from_secs(1);
        assert_eq!(runtime.record_output_recency("next".into(), next), None);
        assert!(runtime.schedule_output_recency_flush(next).is_some());
        let flushed_at = start + OUTPUT_RECENCY_PERSIST_INTERVAL + Duration::from_secs(2);
        assert_eq!(
            runtime.flush_output_recency(flushed_at).as_deref(),
            Some("next")
        );

        let following = flushed_at + Duration::from_millis(250);
        assert_eq!(
            runtime.record_output_recency("following".into(), following),
            None
        );
        assert_eq!(
            runtime.schedule_output_recency_flush(following),
            Some(OUTPUT_RECENCY_PERSIST_INTERVAL - Duration::from_millis(250))
        );
    }

    #[test]
    fn output_recency_retired_timer_leaves_post_reopen_output_pending() {
        use crate::session_application::SessionApplication;
        use std::time::Duration;

        const ID: &str = "recency-reopen-timer";
        const START: &str = "2026-11-19T08:00:00Z";
        const OLD: &str = "2026-11-19T08:00:01Z";
        const NEW: &str = "2026-11-19T08:00:02Z";
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let app = SessionApplication::new(state.clone());
        let generation = app.test_output_recency_generation(ID);
        app.bind_output_recency_store(ID, generation);
        {
            let workspace = state.workspace.lock().unwrap();
            let metadata =
                crate::test_support::test_session_metadata(ID, ID, ".", "running", "now", "now");
            workspace
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata);
        }
        let now = tokio::time::Instant::now();
        let old_target = {
            let mut sessions = state.sessions.lock().unwrap();
            let runtime = &mut sessions.get_mut(ID).unwrap().runtime;
            runtime.record_output_recency(START.into(), now).unwrap();
            assert!(runtime
                .record_output_recency(OLD.into(), now + Duration::from_secs(1))
                .is_none());
            assert!(runtime
                .schedule_output_recency_flush(now + Duration::from_secs(1))
                .is_some());
            runtime.output_recency_target(ID).unwrap()
        };
        let new_target = {
            let mut workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_mut().unwrap();
            ws.metadata = ws.metadata.reopen_with_shared_workspace_memory();
            let mut sessions = state.sessions.lock().unwrap();
            let runtime = &mut sessions.get_mut(ID).unwrap().runtime;
            runtime.rebind_output_recency_store(&ws.metadata.session_reader());
            assert!(runtime
                .record_output_recency(NEW.into(), now + Duration::from_secs(2))
                .is_none());
            assert!(runtime
                .schedule_output_recency_flush(now + Duration::from_secs(2))
                .is_some());
            runtime.output_recency_target(ID).unwrap()
        };

        persist_pending_output_recency(&state, old_target);
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(ID)
            .unwrap()
            .last_output_at
            .is_none());
        persist_pending_output_recency(&state, new_target);
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(ID)
                .unwrap()
                .last_output_at
                .as_deref(),
            Some(NEW)
        );
    }

    #[test]
    fn output_recency_ignores_empty_driver_frames() {
        let timestamp = "2026-07-29T10:00:00Z".to_string();
        assert_eq!(output_recency_timestamp(&[], timestamp.clone()), None);
        assert_eq!(
            output_recency_timestamp(b"progress", timestamp.clone()),
            Some(timestamp),
        );
    }

    #[test]
    fn live_duplicate_attach_is_rejected() {
        let state = test_state_with_runtime_session("runtime-attach");
        let first = claim_attachment(&state, "runtime-attach");
        assert!(first.is_some());
        let second = claim_attachment(&state, "runtime-attach");
        assert!(second.is_none());
    }

    #[test]
    fn stale_cleanup_is_owner_scoped() {
        let state = test_state_with_runtime_session("runtime-release");
        let first = claim_attachment(&state, "runtime-release").unwrap();
        let wrong_generation = first.generation + 1;

        release_attachment(
            &state,
            "runtime-release",
            &first.runtime_identity,
            wrong_generation,
        );
        let still_attached = state
            .sessions
            .lock()
            .unwrap()
            .get("runtime-release")
            .unwrap()
            .runtime
            .attached_generation();
        assert_eq!(still_attached, Some(first.generation));

        release_attachment(
            &state,
            "runtime-release",
            &first.runtime_identity,
            first.generation,
        );
        let detached = state
            .sessions
            .lock()
            .unwrap()
            .get("runtime-release")
            .unwrap()
            .runtime
            .attached_generation();
        assert_eq!(detached, None);
    }

    #[test]
    fn stale_attachment_cleanup_cannot_detach_replacement_runtime() {
        let id = "runtime-replacement-release";
        let state = test_state_with_runtime_session(id);
        let original = claim_attachment(&state, id).unwrap();
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(id).unwrap();
            handle.runtime = SessionRuntime::detached_test();
            handle.terminal_attached = false;
        }
        let replacement = claim_attachment(&state, id).unwrap();
        assert_ne!(original.runtime_identity, replacement.runtime_identity);
        assert_eq!(original.generation, replacement.generation);

        release_attachment(&state, id, &original.runtime_identity, original.generation);

        let sessions = state.sessions.lock().unwrap();
        let handle = &sessions[id];
        assert_eq!(
            handle.runtime.attached_generation(),
            Some(replacement.generation)
        );
        assert!(handle.terminal_attached);
    }

    #[test]
    fn replay_restores_evicted_terminal_interaction_modes() {
        let mut replay = ReplayBuffer::new(2);
        replay.push(b"\x1b[?1049h\x1b[?1003h\x1b[?1006h\x1b[?2004h".to_vec());
        replay.push(b"\x1b[Hfirst frame".to_vec());
        replay.push(b"\x1b[Hsecond frame".to_vec());

        let bytes: Vec<u8> = replay
            .snapshot()
            .into_iter()
            .flat_map(|(_, bytes)| bytes)
            .collect();
        assert!(bytes.windows(8).any(|part| part == b"\x1b[?1049h"));
        assert!(bytes.windows(8).any(|part| part == b"\x1b[?1003h"));
        assert!(bytes.windows(8).any(|part| part == b"\x1b[?1006h"));
        assert!(bytes.windows(8).any(|part| part == b"\x1b[?2004h"));
        assert_eq!(replay.start_cursor(), 1);
        assert_eq!(replay.next_cursor(), 3);
    }

    #[test]
    fn replay_restores_a_mode_sequence_split_at_the_eviction_boundary() {
        let mut replay = ReplayBuffer::new(1);
        replay.push(b"\x1b[?100".to_vec());
        replay.push(b"3hframe".to_vec());
        assert_eq!(replay.snapshot()[0].1, b"\x1b[?1003hframe");
    }

    #[test]
    fn replay_modes_ignore_control_string_payloads_and_keep_the_last_mouse_protocol() {
        let mut replay = ReplayBuffer::new(1);
        replay.push(
            b"\x1b[?1000h\x1b[?1003h\x1b[?2004h\x1b]title [?2004l\x07\x1bP[?1003l\x1b\\".to_vec(),
        );
        replay.push(b"frame".to_vec());
        let bytes = &replay.snapshot()[0].1;
        assert!(bytes.windows(8).any(|part| part == b"\x1b[?1003h"));
        assert!(!bytes.windows(8).any(|part| part == b"\x1b[?1000h"));
        assert!(bytes.windows(8).any(|part| part == b"\x1b[?2004h"));
    }

    #[test]
    fn replay_restores_modes_before_retained_resets_instead_of_after_them() {
        let mut replay = ReplayBuffer::new(1);
        replay.push(b"\x1b[?1049h\x1b[?2004h".to_vec());
        replay.push(b"\x1b[?1049l\x1b[?2004lframe".to_vec());
        let bytes = &replay.snapshot()[0].1;
        let enable = bytes
            .windows(8)
            .position(|part| part == b"\x1b[?1049h")
            .unwrap();
        let disable = bytes
            .windows(8)
            .position(|part| part == b"\x1b[?1049l")
            .unwrap();
        assert!(enable < disable);
        replay.push(b"after reset".to_vec());
        assert_eq!(replay.snapshot()[0].1, b"after reset");
    }

    #[test]
    fn replay_preserves_control_string_parser_state_at_the_eviction_boundary() {
        let mut replay = ReplayBuffer::new(1);
        replay.push(b"\x1b]old title".to_vec());
        replay.push(b"[?1003h\x07frame".to_vec());
        assert_eq!(replay.snapshot()[0].1, b"\x1b][?1003h\x07frame");
    }

    #[test]
    fn replay_interaction_modes_match_continuous_xterm_after_eviction() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let cases: &[(&str, &[&[u8]])] = &[
            (
                "codex fullscreen input",
                &[
                    b"\x1b[?1049h\x1b[?1003h\x1b[?1006h\x1b[?2004h",
                    b"\x1b[Hframe",
                ],
            ),
            ("split private mode", &[b"\x1b[?100", b"3hframe"]),
            (
                "retained mode disable",
                &[b"\x1b[?1049h\x1b[?2004h", b"\x1b[?1049l\x1b[?2004lframe"],
            ),
            (
                "aliases and exclusive protocols",
                &[
                    b"\x1b[?47h\x1b[?1000h\x1b[?1003h\x1b[?1016h\x1b[?1006h",
                    b"frame",
                ],
            ),
            (
                "reset evicted",
                &[b"\x1b[?1049h\x1b[?1003h\x1b[?2004h\x1bc", b"frame"],
            ),
            (
                "soft reset",
                &[b"\x1b[?1049h\x1b[?1003h\x1b[?2004h\x1b[!p", b"frame"],
            ),
            (
                "mouse reset clears active protocol",
                &[b"\x1b[?1003h\x1b[?1000l", b"frame"],
            ),
            (
                "encoding reset clears active encoding",
                &[b"\x1b[?1003h\x1b[?1006h\x1b[?1016l", b"frame"],
            ),
            (
                "keyboard and cursor modes",
                &[b"\x1b=\x1b[?1h\x1b[?7l\x1b[?25l\x1b[?1004h", b"frame"],
            ),
            (
                "OSC payload at boundary",
                &[b"\x1b]title", b"[?1003h\x07frame"],
            ),
            (
                "DCS payload at boundary",
                &[b"\x1bP0qpayload", b"[?1003h\x1b\\frame"],
            ),
            ("ESC at boundary", &[b"\x1b", b"[?2004hframe"]),
            (
                "escaped control-string terminator",
                &[b"\x1b]title\x1b", b"\\frame"],
            ),
            ("cancelled CSI", &[b"\x1b[?2004\x18", b"hframe"]),
            (
                "multi-parameter mode",
                &[b"\x1b[?1049;1003;1006;2004h", b"frame"],
            ),
            (
                "unsupported mode is not restored",
                &[b"\x1b[?9999h", b"frame"],
            ),
            ("UTF8 C1 CSI", &[b"\xc2\x9b?1003h", b"frame"]),
            ("UTF8 C1 OSC", &[b"\xc2\x9dtitle", b"[?1003h\xc2\x9cframe"]),
            (
                "UTF8 C1 interrupts OSC",
                &[b"\x1b]title\xc2\x9b?1003h", b"frame"],
            ),
            ("split UTF8 C1", &[b"\xc2", b"\x9b?1003hframe"]),
            ("raw C1 is invalid UTF8", &[b"\x9b?1003h", b"frame"]),
        ];
        let fixtures: Vec<_> = cases.iter().map(|(name, chunks)| {
            let mut replay = ReplayBuffer::new(1);
            for bytes in *chunks {
                replay.push(bytes.to_vec());
            }
            serde_json::json!({
                "name": name,
                "continuous": chunks,
                "replay": replay.snapshot().into_iter().map(|(_, bytes)| bytes).collect::<Vec<_>>(),
            })
        }).collect();
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/tests/fixtures/terminalReplayModes.mjs");
        let mut child = Command::new("node")
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("Node and desktop dependencies are required for the xterm replay regression");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&fixtures).unwrap())
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(
            result.status.success(),
            "xterm replay mismatch: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    #[test]
    fn replay_cursor_advances_monotonically() {
        let mut replay = ReplayBuffer::new(3);
        let first = replay.push(vec![1]);
        let second = replay.push(vec![2]);
        let third = replay.push(vec![3]);

        assert!(first < second);
        assert!(second < third);
        assert_eq!(replay.next_cursor(), third + 1);
    }

    #[test]
    fn startup_grace_keeps_visible_output_idle() {
        assert!(!should_infer_working(
            "alive",
            false,
            false,
            tokio::time::Instant::now() + STARTUP_ATTENTION_GRACE,
        ));
    }

    #[test]
    fn qualifying_signal_after_startup_grace_is_working() {
        assert!(should_infer_working(
            "alive",
            true,
            false,
            tokio::time::Instant::now() - std::time::Duration::from_millis(1),
        ));
    }

    #[test]
    fn qualifying_signal_can_resume_working() {
        assert!(should_infer_working(
            "alive",
            true,
            false,
            tokio::time::Instant::now() - std::time::Duration::from_millis(1),
        ));
    }

    #[tokio::test]
    async fn send_runtime_command_blocks_until_capacity_available_then_succeeds() {
        let session_id = "runtime-capacity-test";
        let state = test_state_with_runtime_session(session_id);
        let (runtime, mut control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        {
            let mut sessions = state.sessions.lock().unwrap();
            sessions.get_mut(session_id).unwrap().runtime = runtime;
        }

        // Fill the bounded channel to capacity without draining it.
        for _ in 0..CONTROL_CHANNEL_CAPACITY {
            send_runtime_command(
                &state,
                session_id,
                RuntimeCommand::Input {
                    data: "x".into(),
                    accepted: None,
                },
            )
            .await
            .unwrap();
        }

        // The channel is now full; one more send should not resolve until something drains it.
        let state_clone = state.clone();
        let blocked_send = tokio::spawn(async move {
            send_runtime_command(
                &state_clone,
                session_id,
                RuntimeCommand::Input {
                    data: "overflow".into(),
                    accepted: None,
                },
            )
            .await
        });

        let mut blocked_send = blocked_send;
        assert!(
            tokio::time::timeout(Duration::from_millis(10), &mut blocked_send)
                .await
                .is_err(),
            "send on a full bounded channel should not resolve while the channel is full"
        );

        // Draining one slot should let the pending send complete.
        let _ = control_rx.recv().await;
        let result = tokio::time::timeout(Duration::from_secs(1), blocked_send)
            .await
            .expect("blocked send should complete once a slot frees up")
            .unwrap();
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn startup_buffer_caps_input_bytes() {
        let session_id = "startup-buffer-cap";
        let state = test_state_with_runtime_session(session_id);
        let (tx, mut rx) = mpsc::channel(3);
        let chunk = "x".repeat(STARTUP_PENDING_INPUT_BYTES / 2);
        for _ in 0..3 {
            tx.send(RuntimeCommand::Input {
                data: chunk.clone(),
                accepted: None,
            })
            .await
            .unwrap();
        }
        drop(tx);

        let (_, pending) = capture_startup_runtime_state(
            &state,
            session_id,
            &mut rx,
            PtySize {
                rows: DEFAULT_TERMINAL_ROWS,
                cols: DEFAULT_TERMINAL_COLS,
                pixel_width: 0,
                pixel_height: 0,
            },
        )
        .await;

        assert_eq!(pending.len(), 2);
    }

    #[tokio::test]
    async fn startup_resize_updates_shared_width_before_acknowledging() {
        let session_id = "startup-resize-ack-order";
        let state = test_state_with_runtime_session(session_id);
        let (runtime, mut control_rx) = SessionRuntime::live(24, 80);
        let control_tx = runtime.control_tx.clone();
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(session_id)
            .unwrap()
            .runtime = runtime;
        let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel();
        control_tx
            .send(RuntimeCommand::Resize {
                rows: 55,
                cols: 210,
                accepted: Some(accepted_tx),
            })
            .await
            .unwrap();

        let (initial_size, _) = capture_startup_runtime_state(
            &state,
            session_id,
            &mut control_rx,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
        )
        .await;
        assert_eq!((initial_size.rows, initial_size.cols), (55, 210));
        accepted_rx.await.unwrap().unwrap();
        assert_eq!(
            state.sessions.lock().unwrap()[session_id]
                .runtime
                .last_size(),
            (55, 210),
            "output reassembly must see the startup width before the resize acknowledgment"
        );
    }

    #[test]
    fn observer_only_output_cannot_resume_finished_states() {
        let past_grace = tokio::time::Instant::now() - std::time::Duration::from_millis(1);
        for status in [
            "idle",
            "waiting_for_input",
            "blocked",
            "failed",
            "stale",
            "done",
        ] {
            assert!(
                !should_infer_working("alive", false, false, past_grace),
                "observer-only output should not resume {status} to working"
            );
        }
    }

    #[test]
    fn split_echo_does_not_qualify_until_new_visible_output_arrives() {
        let now = tokio::time::Instant::now();
        let mut signal = Some(arm_pending_work_signal(
            "fix status",
            now,
            std::time::Duration::ZERO,
        ));
        assert!(!consume_pending_work_signal(&mut signal, "fix ", now));
        assert!(!consume_pending_work_signal(&mut signal, "status\r\n", now));
        assert!(consume_pending_work_signal(&mut signal, "Thinking…", now));
    }

    #[test]
    fn one_leading_line_ending_is_ignored_when_matching_echo() {
        let now = tokio::time::Instant::now();
        for leading in ['\r', '\n'] {
            let mut signal = Some(arm_pending_work_signal(
                "fix",
                now,
                std::time::Duration::ZERO,
            ));

            assert!(!consume_pending_work_signal(
                &mut signal,
                &format!("{leading}fix"),
                now,
            ));
            assert!(consume_pending_work_signal(&mut signal, "Thinking…", now));
        }
    }

    #[test]
    fn ansi_only_output_and_expired_submission_do_not_qualify() {
        let now = tokio::time::Instant::now();
        let mut signal = Some(arm_pending_work_signal(
            "fix",
            now,
            std::time::Duration::ZERO,
        ));
        assert!(!consume_pending_work_signal(&mut signal, "\x1b[2K\r", now));
        assert!(!consume_pending_work_signal(
            &mut signal,
            "model output",
            now + std::time::Duration::from_secs(10),
        ));
        assert!(
            signal.is_none(),
            "expired signal must be cleared, not rechecked forever"
        );
    }

    #[test]
    fn ansi_only_output_preserves_pending_echo_for_following_output() {
        let now = tokio::time::Instant::now();
        let mut signal = Some(arm_pending_work_signal(
            "fix",
            now,
            std::time::Duration::ZERO,
        ));

        assert!(!consume_pending_work_signal(&mut signal, "\x1b[2K\r", now));
        assert!(!consume_pending_work_signal(&mut signal, "fix\r\n", now));
        assert!(consume_pending_work_signal(&mut signal, "Thinking…", now));
    }

    #[test]
    fn control_only_output_does_not_qualify_as_visible() {
        let now = tokio::time::Instant::now();
        let mut signal = Some(arm_pending_work_signal(
            "fix",
            now,
            std::time::Duration::ZERO,
        ));
        assert!(!consume_pending_work_signal(&mut signal, "fix\r\n", now));
        // A bare BEL (or other C0 control byte) surviving ANSI-stripping must
        // not be mistaken for genuine model output.
        assert!(!consume_pending_work_signal(&mut signal, "\x07", now));
        assert!(consume_pending_work_signal(&mut signal, "Thinking…", now));
    }

    #[test]
    fn banner_output_during_banner_grace_does_not_consume_initial_prompt_signal() {
        let now = tokio::time::Instant::now();
        let mut signal = Some(arm_pending_work_signal(
            "fix status",
            now,
            STARTUP_ATTENTION_GRACE,
        ));
        assert!(!consume_pending_work_signal(
            &mut signal,
            "\r\nnvm is not compatible with the npm config\r\n",
            now,
        ));
        assert!(
            signal.is_some(),
            "banner output during the grace must leave the signal armed"
        );
        let after_grace = now + STARTUP_ATTENTION_GRACE + std::time::Duration::from_millis(100);
        assert!(consume_pending_work_signal(
            &mut signal,
            "Thinking…",
            after_grace
        ));
        assert!(signal.is_none());
    }

    #[test]
    fn visible_output_after_banner_grace_consumes_signal_as_before() {
        let now = tokio::time::Instant::now();
        let mut signal = Some(arm_pending_work_signal("fix", now, STARTUP_ATTENTION_GRACE));
        let after_grace = now + STARTUP_ATTENTION_GRACE + std::time::Duration::from_millis(100);
        assert!(consume_pending_work_signal(
            &mut signal,
            "profile banner",
            after_grace
        ));
        assert!(signal.is_none());
    }

    #[test]
    fn banner_tail_straddling_grace_boundary_consumes_on_post_grace_chunk() {
        let now = tokio::time::Instant::now();
        let mut signal = Some(arm_pending_work_signal("fix", now, STARTUP_ATTENTION_GRACE));
        // Known limitation, pinned deliberately: a banner slow enough to
        // straddle the grace boundary burns the signal on its post-grace
        // tail. The grace bounds promotion delay; it cannot classify a
        // boundary-spanning chunk as banner vs harness output.
        assert!(!consume_pending_work_signal(
            &mut signal,
            "\r\nnvm is not compatible",
            now + STARTUP_ATTENTION_GRACE - std::time::Duration::from_millis(100),
        ));
        assert!(consume_pending_work_signal(
            &mut signal,
            " with the npm config\r\n",
            now + STARTUP_ATTENTION_GRACE + std::time::Duration::from_millis(100),
        ));
        assert!(signal.is_none());
    }

    #[test]
    fn banner_grace_extends_to_post_spawn_startup_horizon() {
        let now = tokio::time::Instant::now();
        let mut signal = Some(arm_pending_work_signal(
            "fix",
            now,
            std::time::Duration::ZERO,
        ));
        // Spawn setup consumed wall-clock time between arming and the
        // runtime computing its startup horizon; the grace deadline must
        // move with it or output landing in the gap consumes the signal
        // while promotion is still blocked.
        let spawn_delay = std::time::Duration::from_millis(150);
        let startup_grace_ends_at = now + spawn_delay + STARTUP_ATTENTION_GRACE;
        align_banner_grace_with_startup(&mut signal, startup_grace_ends_at);
        assert!(!consume_pending_work_signal(
            &mut signal,
            "banner",
            startup_grace_ends_at - std::time::Duration::from_millis(100),
        ));
        assert!(
            signal.is_some(),
            "output inside the post-spawn startup grace must not consume the signal"
        );
        assert!(consume_pending_work_signal(
            &mut signal,
            "Thinking…",
            startup_grace_ends_at + std::time::Duration::from_millis(100),
        ));
        assert!(signal.is_none());
    }

    #[test]
    fn prompt_echo_still_trims_during_banner_grace() {
        let now = tokio::time::Instant::now();
        let mut signal = Some(arm_pending_work_signal(
            "fix status",
            now,
            STARTUP_ATTENTION_GRACE,
        ));
        assert!(!consume_pending_work_signal(&mut signal, "fix ", now));
        assert!(!consume_pending_work_signal(&mut signal, "banner", now));
        let after_grace = now + STARTUP_ATTENTION_GRACE + std::time::Duration::from_millis(100);
        assert!(consume_pending_work_signal(
            &mut signal,
            "Thinking…",
            after_grace
        ));
    }

    #[test]
    fn submitted_terminal_input_immediately_marks_live_session_working_without_pending_signal() {
        let session_id = "terminal-input-work-signal";
        let state = test_state_with_runtime_session(session_id);

        assert!(crate::runtime::terminal_runtime::record_terminal_input(
            &state, session_id, "fix\r"
        )
        .is_some());
        let sessions = state.sessions.lock().unwrap();
        let handle = &sessions[session_id];
        assert_eq!(handle.info.attention.as_deref(), Some("working"));
        assert!(handle.pending_work_signal.is_none());
    }

    #[test]
    fn ansi_arrow_key_does_not_commit_working() {
        let session_id = "single-key-arrow-key";
        let state = test_state_with_runtime_session(session_id);

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.info.attention = Some("needs_you".into());
            handle.info.metadata_source = Some("agent".into());
        }

        // collect_input_line parses ESC [ A as a control sequence: it consumes
        // the printable bytes '[' and 'A' from the raw frame without pushing
        // either into the in-progress line buffer, so `buf_grew` is false and
        // the single-key commit gate in `mark_committed_input_working` must
        // not fire merely because the raw frame contains printable bytes.
        crate::runtime::terminal_runtime::record_terminal_input(&state, session_id, "\x1b[A");

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[session_id].info.attention.as_deref(),
            Some("needs_you"),
            "ANSI arrow-key input must not commit the working transition"
        );
    }

    #[test]
    fn newline_input_keeps_working_without_pending_signal() {
        let session_id = "multi-char-enter";
        let state = test_state_with_runtime_session(session_id);

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.info.attention = Some("needs_you".into());
            handle.info.metadata_source = Some("agent".into());
        }

        assert!(
            crate::runtime::terminal_runtime::record_terminal_input(&state, session_id, "fix")
                .is_none()
        );
        crate::runtime::terminal_runtime::record_terminal_input(&state, session_id, "\r")
            .expect("Enter submits the line and record_terminal_input returns Some(())");
        let sessions = state.sessions.lock().unwrap();
        let handle = &sessions[session_id];
        assert_eq!(handle.info.attention.as_deref(), Some("working"));
        assert!(handle.pending_work_signal.is_none());
    }

    #[test]
    fn single_key_is_a_no_op_when_attention_is_already_working() {
        let session_id = "single-key-no-noise-on-working";
        let state = test_state_with_runtime_session(session_id);

        // Session is already working (process-sourced — e.g. the model IS generating).
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.info.attention = Some("working".into());
            handle.info.metadata_source = Some("process".into());
        }

        // A printable keystroke arrives mid-working. The single-key commit
        // gate requires attention == needs_you, so this must be a no-op —
        // no noise re-triggered on an already-working session.
        assert!(
            crate::runtime::terminal_runtime::record_terminal_input(&state, session_id, "y")
                .is_none()
        );

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[session_id].info.attention.as_deref(),
            Some("working")
        );
        assert_eq!(
            sessions[session_id].info.metadata_source.as_deref(),
            Some("process"),
            "keystroke during working must not touch metadata_source"
        );
    }

    #[test]
    fn bare_keystroke_preserves_peon_sourced_needs_you() {
        let session_id = "single-key-not-for-peon-needs-you";
        let state = test_state_with_runtime_session(session_id);

        // A Peon-inferred prompt must remain visible while the user is still
        // composing input.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.info.attention = Some("needs_you".into());
            handle.info.observed_status = Some("waiting_for_input".into());
            handle.info.metadata_source = Some("peon".into());
        }

        assert!(
            crate::runtime::terminal_runtime::record_terminal_input(&state, session_id, "y")
                .is_none()
        );

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[session_id].info.attention.as_deref(),
            Some("needs_you"),
            "Peon-sourced needs_you is out of the narrow single-key commit's scope"
        );
        assert_eq!(
            sessions[session_id].info.observed_status.as_deref(),
            Some("waiting_for_input")
        );
    }

    #[test]
    fn bare_keystroke_preserves_hook_sourced_needs_you() {
        let session_id = "single-key-not-for-capable-hook";
        let state = test_state_with_runtime_session(session_id);

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.active_work_hook = true;
            handle.info.attention = Some("needs_you".into());
            handle.info.observed_status = Some("waiting_for_input".into());
            handle.info.metadata_source = Some("agent".into());
        }

        assert!(
            crate::runtime::terminal_runtime::record_terminal_input(&state, session_id, "y")
                .is_none()
        );

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[session_id].info.attention.as_deref(),
            Some("needs_you")
        );
        assert_eq!(
            sessions[session_id].info.observed_status.as_deref(),
            Some("waiting_for_input")
        );
        assert!(
            sessions[session_id].pending_work_signal.is_none(),
            "bare input must not create an output-gated working transition"
        );
    }

    /// Pins the fix for the false-positive "working while still composing"
    /// bug: a bare printable keystroke on a hookless, agent-hook-sourced
    /// `needs_you` (Claude Code's Notification path) now commits the working
    /// transition immediately, the same way an Enter-terminated line does —
    /// it no longer arms a signal that waits for the *next visible PTY
    /// output* to confirm. That output-confirmation step was the actual bug:
    /// Claude Code's own TUI redraws its input box on every keystroke, so the
    /// "confirming" output was routinely just the keystroke's own on-screen
    /// echo, not genuine model output, and the transition fired one keystroke
    /// into composing a reply — before the reply was even submitted.
    #[test]
    fn bare_keystroke_commits_working_immediately_for_hookless_agent_sourced_needs_you() {
        let session_id = "single-key-commits-for-hookless-agent-needs-you";
        let state = test_state_with_runtime_session(session_id);

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            // `test_state_with_runtime_session` defaults `active_work_hook=false`.
            handle.info.attention = Some("needs_you".into());
            handle.info.observed_status = Some("waiting_for_input".into());
            handle.info.metadata_source = Some("agent".into());
            handle.info.metadata_confidence = Some(0.8);
            handle.info.needs_user_input = Some(true);
            handle.info.detected_question = Some("Proceed?".into());
            handle.info.suggested_options = Some(vec!["yes".into(), "no".into()]);
        }

        assert!(
            crate::runtime::terminal_runtime::record_terminal_input(&state, session_id, "y")
                .is_none(),
            "bare input does not complete a line — record_terminal_input returns None for it"
        );

        let sessions = state.sessions.lock().unwrap();
        let handle = &sessions[session_id];
        assert_eq!(
            handle.info.attention.as_deref(),
            Some("working"),
            "a single committed keystroke must commit working immediately, with no PTY output wait"
        );
        assert_eq!(handle.info.observed_status.as_deref(), Some("working"));
        assert_eq!(handle.info.attention_source(), Some("process"));
        assert_eq!(handle.info.attention_confidence(), Some(1.0));
        assert_eq!(
            handle.info.needs_user_input, None,
            "the answered prompt's question fields must clear on commit"
        );
        assert_eq!(handle.info.detected_question, None);
        assert!(handle.info.suggested_options.is_none());
    }

    #[tokio::test]
    async fn submitted_input_at_hook_sourced_needs_you_is_working_before_visible_output() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "single-key-e2e-promote";
        let state = test_state_with_runtime_session(session_id);
        let metadata_root = dir.path().join(".orkworks-test");
        *state.workspace.lock().unwrap() = Some(crate::WorkspaceState {
            adopted_identity: None,
            evaluation_revocation: None,
            path: dir.path().to_path_buf(),
            metadata: crate::metadata::MetadataStore::new(&metadata_root),
            workflow_observations: crate::workflow_observations::WorkflowObservationStore::open(
                metadata_root.clone(),
            )
            .expect("open workflow observation store"),
            recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                metadata_root.clone(),
            )
            .expect("open recommendation store"),
            lease: None,
        });

        // Simulate a hook report: needs_you, metadata_source=agent. Persist the
        // same state to disk so the runtime's output handler — which only
        // writes back via the metadata store when workspace is wired — finds a
        // base session record to merge into.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.info.attention = Some("needs_you".into());
            handle.info.observed_status = Some("waiting_for_input".into());
            handle.info.metadata_source = Some("agent".into());
            handle.info.lifecycle = "alive".into();
        }
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = crate::test_support::test_session_metadata(
                session_id,
                "Runtime Test",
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
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        // An accepted submitted line is sufficient evidence of resumed work;
        // no PTY output is needed to clear the prompt.
        assert!(
            crate::runtime::terminal_runtime::record_terminal_input(&state, session_id, "y\r")
                .is_some()
        );

        {
            let sessions = state.sessions.lock().unwrap();
            assert_eq!(
                sessions[session_id].info.attention.as_deref(),
                Some("working")
            );
            assert!(sessions[session_id].pending_work_signal.is_none());
        }

        // Spin up a real PTY that sleeps briefly (past the 2s startup grace)
        // then emits visible output. The output flows through
        // start_session_runtime's DriverEvent::Output handler, which calls
        // consume_pending_work_signal and promotes attention to working +
        // metadata_source to process.
        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();
        let mut events = output_tx.subscribe();

        #[cfg(windows)]
        let command =
            windows_startup_fixture(dir.path(), "windows_submitted_attention_fixture_child");
        #[cfg(not(windows))]
        let command = harness::CommandSpec {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "sleep 2.2; printf 'model-output-after-single-key\\n'; sleep 1".into(),
            ],
            cwd: dir.path().display().to_string(),
        };

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.runtime = runtime;
        }

        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        )
        .await
        .unwrap();

        // Wait for the model-output marker to arrive. 3s window covers the 2.2s
        // sleep + printf + runtime latency.
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match events.recv().await {
                    Ok(RuntimeEvent::Output { chunk, .. })
                        if String::from_utf8_lossy(&chunk)
                            .contains("model-output-after-single-key") =>
                    {
                        break;
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => panic!("unexpected runtime event error: {error}"),
                }
            }
        })
        .await
        .expect("model output should arrive within the 3s window");

        // Yield once so the runtime's output handler finishes its multi-lock
        // sequence (sessions lock for the in-memory promoted_working write, then
        // the workspace lock for the persisted metadata write-back).
        tokio::task::yield_now().await;

        let sessions = state.sessions.lock().unwrap();
        let handle = sessions.get(session_id).unwrap();
        assert_eq!(
            handle.info.attention.as_deref(),
            Some("working"),
            "later output must not undo the immediate input transition"
        );
        assert!(
            handle.pending_work_signal.is_none(),
            "accepted input must not leave an output-gated work signal behind"
        );
        drop(sessions);

        // The metadata transition is also immediate; later output merely leaves
        // that current state intact.
        let ws = state.workspace.lock().unwrap();
        let meta = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .expect("session metadata should be persisted after promotion");
        assert_eq!(
            meta.attention.as_deref(),
            Some("working"),
            "persisted attention must reflect the immediate transition"
        );
        assert_eq!(
            meta.attention_source(),
            "process",
            "committed input sets attention source before output"
        );
        drop(ws);

        let _ = kill_tx.send(true);
    }

    /// Wires a workspace store onto `test_state_with_runtime_session`'s state
    /// so the ingestion loop's write-back paths have somewhere to persist.
    fn ingestion_test_workspace(state: &Arc<crate::AppState>, dir: &tempfile::TempDir) {
        let metadata_root = dir.path().join(".orkworks-test");
        *state.workspace.lock().unwrap() = Some(crate::WorkspaceState {
            adopted_identity: None,
            evaluation_revocation: None,
            path: dir.path().to_path_buf(),
            metadata: crate::metadata::MetadataStore::new(&metadata_root),
            workflow_observations: crate::workflow_observations::WorkflowObservationStore::open(
                metadata_root.clone(),
            )
            .expect("open workflow observation store"),
            recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                metadata_root.clone(),
            )
            .expect("open recommendation store"),
            lease: None,
        });
        let ws = state.workspace.lock().unwrap();
        let meta = crate::test_support::test_session_metadata(
            "ingest-rejoin",
            "Runtime Test",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        ws.as_ref().unwrap().metadata.write_session(&meta);
    }

    #[cfg(windows)]
    fn confirm_hard_wrap_preparation(
        cwd: &std::path::Path,
        result: Result<
            (crate::probe_process::CapturedOutput, bool),
            crate::probe_process::ProbeError,
        >,
    ) {
        let stage = if cwd.join("wrap-prepare-compiled").is_file() {
            "compile-completed"
        } else if cwd.join("wrap-prepare-entered").is_file() {
            "compile-entered"
        } else {
            "script-entry-not-observed"
        };
        let assembly_present = cwd.join("wrap-fixture.dll").is_file();
        let (output, prepared) = result.unwrap_or_else(|error| {
            panic!("prepare hard-wrap fixture assembly outside the PTY: {error:?}, stage={stage}, assembly_present={assembly_present}")
        });
        assert!(
            prepared && assembly_present,
            "hard-wrap fixture assembly preparation failed: stage={stage}, process_success={prepared}, assembly_present={assembly_present}, stdout_bytes={}, stderr_bytes={}",
            output.stdout.len(),
            output.stderr.len(),
        );
    }

    #[cfg(windows)]
    async fn windows_hard_wrap_fixture(
        cwd: &std::path::Path,
        payload: &str,
        hold_open: bool,
    ) -> harness::CommandSpec {
        std::fs::write(cwd.join("wrap-payload.txt"), payload).expect("write hard-wrap fixture");
        let root = std::env::var_os("SystemRoot").expect("Windows system root");
        let program =
            std::path::Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(r"tests\fixtures\windows-terminal-wrap.ps1");
        let mut args = vec![
            "-NoLogo".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-ExecutionPolicy".into(),
            "Bypass".into(),
            "-File".into(),
            script
                .to_str()
                .expect("hard-wrap fixture script path")
                .into(),
        ];
        // The child must exercise console transport, not C# compiler startup.
        // Prepare the owned fixture DLL outside the PTY with bounded cleanup.
        let mut prepare = std::process::Command::new(&program);
        prepare.args(&args).arg("-Prepare").current_dir(cwd);
        let result = crate::probe_process::run_allowing_failure(
            &mut prepare,
            crate::probe_process::ProbePolicy {
                max_bytes: 8 * 1024,
                reject_overflow: true,
                require_success: false,
            },
            Duration::from_secs(30),
        )
        .await;
        confirm_hard_wrap_preparation(cwd, result);
        if hold_open {
            args.push("-HoldOpen".into());
        }
        harness::CommandSpec {
            program: program.to_str().expect("Windows PowerShell path").into(),
            args,
            cwd: cwd.display().to_string(),
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_hard_wrap_fixture_prepares_assembly_before_launch() {
        let dir = tempfile::tempdir().unwrap();
        let command = windows_hard_wrap_fixture(dir.path(), "fixture", false).await;
        assert!(dir.path().join("wrap-fixture.dll").is_file());
        assert!(dir.path().join("wrap-prepare-entered").is_file());
        assert!(dir.path().join("wrap-prepare-compiled").is_file());
        assert!(!dir.path().join("wrap-progress.txt").exists());
        assert!(!command.args.iter().any(|arg| arg == "-Prepare"));
    }

    #[cfg(windows)]
    #[test]
    fn hard_wrap_preparation_timeout_retains_observed_stage() {
        let dir = tempfile::tempdir().unwrap();
        for (receipt, stage, assembly_present) in [
            (None, "script-entry-not-observed", false),
            (Some("wrap-prepare-entered"), "compile-entered", false),
            (Some("wrap-prepare-compiled"), "compile-completed", true),
        ] {
            if let Some(receipt) = receipt {
                std::fs::write(dir.path().join(receipt), b"").unwrap();
            }
            if assembly_present {
                std::fs::write(dir.path().join("wrap-fixture.dll"), b"").unwrap();
            }
            let failure = std::panic::catch_unwind(|| {
                confirm_hard_wrap_preparation(
                    dir.path(),
                    Err(crate::probe_process::ProbeError::Timeout),
                );
            })
            .expect_err("preparation failure must remain a failure");
            assert_eq!(
                failure.downcast_ref::<String>().unwrap(),
                &format!("prepare hard-wrap fixture assembly outside the PTY: Timeout, stage={stage}, assembly_present={assembly_present}")
            );
        }
    }

    #[cfg(windows)]
    async fn collect_hard_wrap_output(
        mut events: tokio::sync::broadcast::Receiver<RuntimeEvent>,
        mut exit_observed: mpsc::UnboundedReceiver<()>,
        cwd: &std::path::Path,
        limit: Duration,
    ) -> Vec<u8> {
        let mut captured = Vec::new();
        let completion = tokio::time::timeout(limit, async {
            loop {
                match events
                    .recv()
                    .await
                    .expect("complete hard-wrap fixture events")
                {
                    RuntimeEvent::Output { chunk, .. } => captured.extend(chunk),
                    RuntimeEvent::Ended { status } => {
                        assert_eq!(status, "ended");
                        break;
                    }
                    event @ RuntimeEvent::Error { .. } => {
                        panic!(
                            "hard-wrap fixture failed: {event:?}, output={:?}",
                            String::from_utf8_lossy(&captured)
                        )
                    }
                }
            }
        })
        .await;
        if completion.is_err() {
            let progress = std::fs::read_to_string(cwd.join("wrap-progress.txt"))
                .unwrap_or_else(|error| format!("unavailable ({:?})", error.kind()));
            panic!(
                "hard-wrap fixture completion event timed out: captured_bytes={}, child_exit_observed={:?}, progress={}",
                captured.len(),
                exit_observed.try_recv(),
                progress
            );
        }
        captured
    }

    #[cfg(windows)]
    #[tokio::test]
    #[should_panic(
        expected = "captured_bytes=3, child_exit_observed=Ok(()), progress=payload-written"
    )]
    async fn hard_wrap_completion_timeout_retains_observed_output() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("wrap-progress.txt"), "payload-written").unwrap();
        let (tx, events) = tokio::sync::broadcast::channel(4);
        tx.send(RuntimeEvent::Output {
            cursor: 0,
            chunk: b"abc".to_vec(),
        })
        .unwrap();
        let (exit_tx, exit_rx) = mpsc::unbounded_channel();
        exit_tx.send(()).unwrap();
        let _ =
            collect_hard_wrap_output(events, exit_rx, dir.path(), Duration::from_millis(20)).await;
    }

    fn hard_wrap_logical_lines(snapshot: Vec<String>) -> Vec<String> {
        // The Windows console contributes its own VT startup and shutdown controls.
        #[cfg(windows)]
        let snapshot = snapshot
            .iter()
            .map(|line| peon::strip_ansi(line).trim().to_owned())
            .filter(|line| !line.is_empty())
            .collect();
        snapshot
    }

    #[tokio::test]
    async fn ingested_hard_wrapped_rows_enter_output_buffer_as_logical_lines() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "ingest-rejoin-logical-lines";
        let state = test_state_with_runtime_session(session_id);
        ingestion_test_workspace(&state, &dir);

        let cols = DEFAULT_TERMINAL_COLS as usize;
        let row = "a".repeat(cols);
        #[cfg(windows)]
        let command =
            windows_hard_wrap_fixture(dir.path(), &format!("{row}\r\ntail\r\nafter\r\n"), false)
                .await;
        #[cfg(not(windows))]
        let command = harness::CommandSpec {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                format!("printf '%s\\n' '{row}' 'tail' 'after'"),
            ],
            cwd: dir.path().display().to_string(),
        };

        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();
        #[cfg(windows)]
        let events = output_tx.subscribe();
        #[cfg(windows)]
        let (exit_observed_tx, exit_observed_rx) = mpsc::unbounded_channel();
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.runtime = runtime;
        }

        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        start_session_runtime_inner(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
            RuntimeStartExtras {
                #[cfg(windows)]
                exit_observed_tx: Some(exit_observed_tx),
                #[cfg(not(windows))]
                exit_observed_tx: None,
                native_fixture: None,
            },
        )
        .await
        .unwrap();

        let joined = format!("{row}tail");
        #[cfg(windows)]
        let captured =
            collect_hard_wrap_output(events, exit_observed_rx, dir.path(), Duration::from_secs(5))
                .await;
        #[cfg(not(windows))]
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let done = {
                    let sessions = state.sessions.lock().unwrap();
                    hard_wrap_logical_lines(sessions[session_id].output_buffer.snapshot())
                        == vec![joined.clone(), "after".to_string()]
                };
                if done {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("rejoined logical lines should appear in the output buffer within 5s");

        let snapshot = state.sessions.lock().unwrap()[session_id]
            .output_buffer
            .snapshot();
        #[cfg(windows)]
        assert_eq!(
            hard_wrap_logical_lines(snapshot),
            vec![joined, "after".to_string()],
            "Windows terminal stream: {:?}",
            String::from_utf8_lossy(&captured)
        );
        #[cfg(not(windows))]
        assert_eq!(snapshot, vec![joined, "after".to_string()]);
        let _ = kill_tx.send(true);
    }

    #[tokio::test]
    async fn a_hard_wrapped_line_straddling_read_chunks_stays_one_logical_line() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "ingest-rejoin-chunk-straddle";
        let state = test_state_with_runtime_session(session_id);
        ingestion_test_workspace(&state, &dir);

        // Row + \n is exactly 512 bytes, so every 4096-byte reader chunk (and
        // every per-line flush) ends on a full-width row whose continuation
        // lands in the next chunk — the held-prefix path runs deterministically.
        let cols: u16 = 511;
        let row_count = 16;
        let row = "a".repeat(usize::from(cols));
        let expected_raw = format!("{}tail", format!("{row}\r\n").repeat(row_count));
        #[cfg(windows)]
        let command = windows_hard_wrap_fixture(dir.path(), &expected_raw, false).await;
        #[cfg(not(windows))]
        let script = format!(
            "awk 'BEGIN{{s=\"\";for(i=0;i<{cols};i++)s=s \"a\";for(i=0;i<{row_count};i++)print s}}';printf tail"
        );
        #[cfg(not(windows))]
        let command = harness::CommandSpec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script],
            cwd: dir.path().display().to_string(),
        };

        let (runtime, control_rx) = SessionRuntime::live(24, cols);
        let output_tx = runtime.output_tx.clone();
        #[cfg(windows)]
        let events = output_tx.subscribe();
        #[cfg(windows)]
        let (exit_observed_tx, exit_observed_rx) = mpsc::unbounded_channel();
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.runtime = runtime;
        }

        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        start_session_runtime_inner(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: 24,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
            RuntimeStartExtras {
                #[cfg(windows)]
                exit_observed_tx: Some(exit_observed_tx),
                #[cfg(not(windows))]
                exit_observed_tx: None,
                native_fixture: None,
            },
        )
        .await
        .unwrap();

        let expected = format!("{}tail", row.repeat(row_count));
        #[cfg(not(windows))]
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let ended = {
                    let sessions = state.sessions.lock().unwrap();
                    sessions[session_id].info.lifecycle_phase == "ended"
                };
                if ended {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the short-lived fixture should end within 10s");

        #[cfg(windows)]
        let captured = collect_hard_wrap_output(
            events,
            exit_observed_rx,
            dir.path(),
            Duration::from_secs(10),
        )
        .await;

        let sessions = state.sessions.lock().unwrap();
        let handle = &sessions[session_id];
        let snapshot = hard_wrap_logical_lines(handle.output_buffer.snapshot());
        assert!(
            snapshot == vec![expected.clone()],
            "logical output differed after exit: expected_chars={}, actual_line_chars={:?}",
            expected.chars().count(),
            snapshot
                .iter()
                .map(|line| line.chars().count())
                .collect::<Vec<_>>(),
        );
        let actual_raw: Vec<u8> = handle
            .runtime
            .replay
            .snapshot()
            .into_iter()
            .flat_map(|(_, chunk)| chunk)
            .collect();
        #[cfg(windows)]
        {
            assert_eq!(
                actual_raw, captured,
                "raw replay must preserve the native PTY stream"
            );
            let raw = std::str::from_utf8(&actual_raw).expect("UTF-8 hard-wrap fixture stream");
            let (prefix, suffix) = raw
                .split_once(expected_raw.as_str())
                .expect("unaltered hard-wrap payload");
            assert!(
                peon::strip_ansi(prefix).trim().is_empty(),
                "unexpected prefix text"
            );
            assert!(
                peon::strip_ansi(suffix).trim().is_empty(),
                "unexpected suffix text"
            );
        }
        #[cfg(not(windows))]
        assert!(
            actual_raw == expected_raw.as_bytes(),
            "raw replay differed after exit: expected_bytes={}, actual_bytes={}, first_mismatch={:?}",
            expected_raw.len(),
            actual_raw.len(),
            actual_raw
                .iter()
                .zip(expected_raw.bytes())
                .position(|(actual, expected)| *actual != expected),
        );
        assert_eq!(
            handle.capacity.scan_bytes_seen,
            actual_raw.len() as u64,
            "finalizing an unterminated row must not count bytes already scanned during PTY reads twice",
        );
        drop(sessions);
        let _ = kill_tx.send(true);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn child_exit_bounds_drain_when_descendant_keeps_pty_open() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "runtime-exit-descendant-pty";
        let state = test_state_with_runtime_session(session_id);
        ingestion_test_workspace(&state, &dir);

        let descendant_pid_path = dir.path().join("descendant.pid");
        let descendant_release_path = dir.path().join("descendant.release");
        let descendant_write_path = dir.path().join("descendant.wrote");
        let script_path = dir.path().join("fork-pty-holder.py");
        let pid_file = format!("{:?}", descendant_pid_path.display().to_string());
        let release_file = format!("{:?}", descendant_release_path.display().to_string());
        let write_file = format!("{:?}", descendant_write_path.display().to_string());
        std::fs::write(
            &script_path,
            format!(
                "import os, signal, time\nsignal.signal(signal.SIGHUP, signal.SIG_IGN)\nchild_pid = os.fork()\nif child_pid == 0:\n while not os.path.exists({release_file}): time.sleep(0.001)\n payload = b'x' * 4095 + b'\\n'\n deadline = time.monotonic() + 5\n first_write = True\n while time.monotonic() < deadline:\n  try:\n   os.write(1, payload)\n   if first_write:\n    open({write_file}, 'w').close()\n    first_write = False\n  except OSError:\n   time.sleep(10)\n   break\n os._exit(0)\nwith open({pid_file}, 'w') as pid_file:\n pid_file.write(str(child_pid))\nos.write(1, b'done\\n')\nopen({release_file}, 'w').close()\nos._exit(0)\n"
            ),
        )
        .unwrap();
        let command = harness::CommandSpec {
            program: "python3".into(),
            args: vec![script_path.display().to_string()],
            cwd: dir.path().display().to_string(),
        };

        let (runtime, control_rx) = SessionRuntime::live(DEFAULT_TERMINAL_ROWS, 80);
        let output_tx = runtime.output_tx.clone();
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(session_id)
            .unwrap()
            .runtime = runtime;

        let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        let started_at = tokio::time::Instant::now();
        start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        )
        .await
        .unwrap();

        let ended = tokio::time::timeout(READER_EXIT_DRAIN_GRACE + Duration::from_secs(2), async {
            loop {
                if state.sessions.lock().unwrap()[session_id]
                    .info
                    .lifecycle_phase
                    == "ended"
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;

        let descendant_pid: i32 = std::fs::read_to_string(&descendant_pid_path)
            .expect("fixture should record the PTY-holding descendant")
            .trim()
            .parse()
            .unwrap();
        let descendant_kept_running = unsafe { libc::kill(descendant_pid, 0) } == 0;
        let descendant_fds = std::fs::read_dir(format!("/proc/{descendant_pid}/fd"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| std::fs::read_link(entry.path()).ok())
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>();
        let descendant_holds_pty = descendant_fds.iter().any(|fd| fd.starts_with("/dev/pts/"));
        if descendant_kept_running {
            let _ = unsafe { libc::kill(descendant_pid, libc::SIGKILL) };
        }

        ended.expect("session exit should remain bounded while a descendant holds the PTY");
        assert!(
            descendant_kept_running,
            "descendant should still hold the PTY at exit"
        );
        assert!(
            descendant_holds_pty,
            "descendant should retain a PTY descriptor at exit; descendant_fds={descendant_fds:?}"
        );
        assert!(
            started_at.elapsed() >= READER_EXIT_DRAIN_GRACE,
            "the runtime should allow the configured reader drain grace; descendant_fds={descendant_fds:?}"
        );
        assert!(
            descendant_write_path.exists(),
            "descendant should write its distinctive payload"
        );
        let descendant_payload_ingested = state.sessions.lock().unwrap()[session_id]
            .output_buffer
            .snapshot()
            .into_iter()
            .any(|line| line.chars().filter(|character| *character == 'x').count() >= 100);
        assert!(
            descendant_payload_ingested,
            "the bounded drain should ingest the descendant's distinctive payload"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn child_exit_cancels_reader_when_silent_descendant_keeps_pty_open() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "runtime-exit-silent-descendant-pty";
        let state = test_state_with_runtime_session(session_id);
        ingestion_test_workspace(&state, &dir);

        let descendant_pid_path = dir.path().join("descendant.pid");
        let script_path = dir.path().join("fork-silent-pty-holder.py");
        let descendant_pid_file = format!("{:?}", descendant_pid_path.display().to_string());
        std::fs::write(
            &script_path,
            format!(
                "import os, signal, time\nsignal.signal(signal.SIGHUP, signal.SIG_IGN)\nchild_pid = os.fork()\nif child_pid == 0:\n with open({descendant_pid_file}, 'w') as pid_file: pid_file.write(str(os.getpid()))\n time.sleep(60)\n os._exit(0)\nos.write(1, b'done\\n')\nos._exit(0)\n"
            ),
        )
        .unwrap();
        let command = harness::CommandSpec {
            program: "python3".into(),
            args: vec![script_path.display().to_string()],
            cwd: dir.path().display().to_string(),
        };

        let (runtime, control_rx) = SessionRuntime::live(DEFAULT_TERMINAL_ROWS, 80);
        let output_tx = runtime.output_tx.clone();
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(session_id)
            .unwrap()
            .runtime = runtime;

        let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        let (exit_observed_tx, mut exit_observed_rx) = tokio::sync::mpsc::unbounded_channel();
        start_session_runtime_inner(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
            RuntimeStartExtras {
                exit_observed_tx: Some(exit_observed_tx),
                native_fixture: None,
            },
        )
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(2), exit_observed_rx.recv())
            .await
            .expect("driver should observe direct child exit")
            .expect("exit observer should remain connected");
        assert_eq!(
            update_runtime_size(&state, session_id, 55, 210).await,
            Err(()),
            "resizes after child exit must be rejected during reader drain"
        );
        assert_eq!(
            state.sessions.lock().unwrap()[session_id]
                .runtime
                .last_size(),
            (DEFAULT_TERMINAL_ROWS, 80),
            "rejected exit-drain resize must preserve the width used for reassembly"
        );
        let workspace = state.workspace.lock().unwrap();
        assert_eq!(
            workspace
                .as_ref()
                .unwrap()
                .metadata
                .read_terminal_size(session_id),
            None,
            "rejected exit-drain resize must not persist an unapplied PTY size"
        );
        drop(workspace);

        let ended = tokio::time::timeout(READER_EXIT_DRAIN_GRACE + Duration::from_secs(2), async {
            loop {
                if state.sessions.lock().unwrap()[session_id]
                    .info
                    .lifecycle_phase
                    == "ended"
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;

        let descendant_pid: i32 = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Ok(pid) = std::fs::read_to_string(&descendant_pid_path) {
                    break pid.trim().parse().unwrap();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("silent PTY-holding descendant should record its pid");
        let descendant_kept_running = unsafe { libc::kill(descendant_pid, 0) } == 0;
        let descendant_fds = std::fs::read_dir(format!("/proc/{descendant_pid}/fd"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| std::fs::read_link(entry.path()).ok())
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>();
        let descendant_holds_pty = descendant_fds.iter().any(|fd| fd.starts_with("/dev/pts/"));
        if descendant_kept_running {
            let _ = unsafe { libc::kill(descendant_pid, libc::SIGKILL) };
        }

        ended.expect("reader cancellation should let session exit finish within its drain bound");
        assert!(
            descendant_kept_running,
            "descendant should remain alive and silent during drain"
        );
        assert!(
            descendant_holds_pty,
            "silent descendant should retain the slave PTY; descendant_fds={descendant_fds:?}"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn late_kill_request_does_not_relabel_natural_child_exit() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "runtime-exit-late-kill";
        let state = test_state_with_runtime_session(session_id);
        ingestion_test_workspace(&state, &dir);

        let parent_pid_path = dir.path().join("parent.pid");
        let descendant_pid_path = dir.path().join("descendant.pid");
        let descendant_release_path = dir.path().join("descendant.release");
        let script_path = dir.path().join("fork-pty-holder.py");
        let parent_pid_file = format!("{:?}", parent_pid_path.display().to_string());
        let descendant_pid_file = format!("{:?}", descendant_pid_path.display().to_string());
        let release_file = format!("{:?}", descendant_release_path.display().to_string());
        std::fs::write(
            &script_path,
            format!(
                "import os, signal, time\nsignal.signal(signal.SIGHUP, signal.SIG_IGN)\nchild_pid = os.fork()\nif child_pid == 0:\n while not os.path.exists({release_file}): time.sleep(0.001)\n os.write(1, b'late\\n')\n time.sleep(10)\n os._exit(0)\nwith open({parent_pid_file}, 'w') as pid_file:\n pid_file.write(str(os.getpid()))\nwith open({descendant_pid_file}, 'w') as pid_file:\n pid_file.write(str(child_pid))\nos.write(1, b'done\\n')\nos._exit(0)\n"
            ),
        )
        .unwrap();
        let command = harness::CommandSpec {
            program: "python3".into(),
            args: vec![script_path.display().to_string()],
            cwd: dir.path().display().to_string(),
        };

        let (runtime, control_rx) = SessionRuntime::live(DEFAULT_TERMINAL_ROWS, 80);
        let output_tx = runtime.output_tx.clone();
        let mut events = output_tx.subscribe();
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(session_id)
            .unwrap()
            .runtime = runtime;

        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        let (exit_observed_tx, mut exit_observed_rx) = tokio::sync::mpsc::unbounded_channel();
        start_session_runtime_inner(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
            RuntimeStartExtras {
                exit_observed_tx: Some(exit_observed_tx),
                native_fixture: None,
            },
        )
        .await
        .unwrap();

        let parent_pid: i32 = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Ok(pid) = std::fs::read_to_string(&parent_pid_path) {
                    break pid.trim().parse().unwrap();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("fixture should record the direct child's PID");
        tokio::time::timeout(Duration::from_secs(2), async {
            while std::path::Path::new(&format!("/proc/{parent_pid}")).exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("direct child should exit while its descendant keeps the PTY open");
        let descendant_pid: i32 = std::fs::read_to_string(&descendant_pid_path)
            .expect("fixture should record the PTY-holding descendant")
            .trim()
            .parse()
            .unwrap();
        assert_eq!(unsafe { libc::kill(descendant_pid, 0) }, 0);
        let descendant_holds_pty = std::fs::read_dir(format!("/proc/{descendant_pid}/fd"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| std::fs::read_link(entry.path()).ok())
            .any(|path| path.starts_with("/dev/pts/"));
        assert!(descendant_holds_pty);
        tokio::time::timeout(Duration::from_secs(2), exit_observed_rx.recv())
            .await
            .expect("driver should observe direct child exit")
            .expect("exit observer should remain connected");
        assert_ne!(
            state.sessions.lock().unwrap()[session_id]
                .info
                .lifecycle_phase,
            "ended",
            "the open descendant PTY should keep the session in its exit-drain window"
        );
        assert!(
            kill_tx.send(true).is_ok(),
            "runtime should still receive the late kill request"
        );
        std::fs::write(&descendant_release_path, "").unwrap();

        let ended_status = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match events.recv().await {
                    Ok(RuntimeEvent::Ended { status }) => break status,
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => panic!("unexpected runtime event error: {error}"),
                }
            }
        })
        .await
        .expect("runtime should finish draining after a late kill request");

        let _ = unsafe { libc::kill(descendant_pid, libc::SIGKILL) };
        assert_eq!(ended_status, "ended");
    }

    #[tokio::test]
    async fn runtime_exit_flushes_a_held_full_width_row_into_output_buffer() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "ingest-rejoin-exit-flush";
        let state = test_state_with_runtime_session(session_id);
        ingestion_test_workspace(&state, &dir);

        let cols = DEFAULT_TERMINAL_COLS as usize;
        let row = "a".repeat(cols);
        #[cfg(windows)]
        let command = windows_hard_wrap_fixture(dir.path(), &format!("{row}\r\n"), true).await;
        #[cfg(not(windows))]
        let command = harness::CommandSpec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), format!("printf '%s\\n' '{row}'")],
            cwd: dir.path().display().to_string(),
        };

        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();
        #[cfg(windows)]
        let events = output_tx.subscribe();
        #[cfg(windows)]
        let (exit_observed_tx, exit_observed_rx) = mpsc::unbounded_channel();
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.runtime = runtime;
        }

        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        start_session_runtime_inner(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
            RuntimeStartExtras {
                #[cfg(windows)]
                exit_observed_tx: Some(exit_observed_tx),
                #[cfg(not(windows))]
                exit_observed_tx: None,
                native_fixture: None,
            },
        )
        .await
        .unwrap();

        #[cfg(windows)]
        {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    {
                        let sessions = state.sessions.lock().unwrap();
                        let handle = &sessions[session_id];
                        if let Some(prefix) = &handle.runtime.pending_wrap_prefix {
                            assert_eq!(peon::strip_ansi(prefix).trim(), row);
                            assert!(handle.output_buffer.snapshot().is_empty());
                            break;
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("Windows fixture should hold a full-width row before exit");
            std::fs::write(dir.path().join("allow-exit"), b"").expect("release hard-wrap fixture");
            let _ = collect_hard_wrap_output(
                events,
                exit_observed_rx,
                dir.path(),
                Duration::from_secs(5),
            )
            .await;
        }

        #[cfg(not(windows))]
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let done = {
                    let sessions = state.sessions.lock().unwrap();
                    !sessions[session_id].output_buffer.snapshot().is_empty()
                };
                if done {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the held full-width row should be flushed into the buffer at runtime exit");

        let snapshot = state.sessions.lock().unwrap()[session_id]
            .output_buffer
            .snapshot();
        assert_eq!(hard_wrap_logical_lines(snapshot), vec![row]);
        let _ = kill_tx.send(true);
    }

    #[test]
    fn long_submission_immediately_marks_working_without_fallback() {
        let session_id = "terminal-input-long-line";
        let state = test_state_with_runtime_session(session_id);
        let long_command = "x".repeat(150);

        crate::runtime::terminal_runtime::record_terminal_input(
            &state,
            session_id,
            &format!("{long_command}\r"),
        )
        .expect("completed terminal input should be accepted");

        let sessions = state.sessions.lock().unwrap();
        assert_eq!(
            sessions[session_id].info.attention.as_deref(),
            Some("working")
        );
        assert!(sessions[session_id].pending_work_signal.is_none());
    }

    #[test]
    fn capable_hook_sessions_never_infer_working_from_pty_output() {
        let past_grace = tokio::time::Instant::now() - std::time::Duration::from_millis(1);

        assert!(!should_infer_working("alive", true, true, past_grace));
    }

    #[test]
    fn terminal_input_overwrites_stale_observed_attention_in_memory_and_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "terminal-input-preserves-attention";
        let state = test_state_with_runtime_session(session_id);
        let metadata_root = dir.path().join(".orkworks-test");
        *state.workspace.lock().unwrap() = Some(crate::WorkspaceState {
            adopted_identity: None,
            evaluation_revocation: None,
            path: dir.path().to_path_buf(),
            metadata: crate::metadata::MetadataStore::new(&metadata_root),
            workflow_observations: crate::workflow_observations::WorkflowObservationStore::open(
                metadata_root.clone(),
            )
            .expect("open workflow observation store"),
            recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                metadata_root.clone(),
            )
            .expect("open recommendation store"),
            lease: None,
        });
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.info.observed_status = Some("waiting_for_input".into());
            handle.info.attention = Some("waiting_for_input".into());
            handle.info.metadata_source = Some("peon".into());
            handle.info.needs_user_input = Some(true);
            handle.info.detected_question = Some("Continue?".into());
            handle.info.suggested_options = Some(vec!["yes".into(), "no".into()]);
        }
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = crate::test_support::test_session_metadata(
                session_id,
                "Runtime Test",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.observed_status = Some("waiting_for_input".into());
            meta.attention = Some("waiting_for_input".into());
            meta.metadata_source = "peon".into();
            meta.needs_user_input = Some(true);
            meta.detected_question = Some("Continue?".into());
            meta.suggested_options = Some(vec!["yes".into(), "no".into()]);
            meta.lifecycle_phase = "active".into();
            meta.lifecycle = "alive".into();
            meta.connectivity = "online".into();
            meta.terminal_outcome = None;
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        crate::runtime::terminal_runtime::record_terminal_input(&state, session_id, "continue\r")
            .expect("completed terminal input should be accepted");

        {
            let sessions = state.sessions.lock().unwrap();
            let handle = &sessions[session_id];
            assert_eq!(handle.info.observed_status.as_deref(), Some("working"));
            assert_eq!(handle.info.attention.as_deref(), Some("working"));
            assert_eq!(handle.info.needs_user_input, None);
            assert_eq!(handle.info.detected_question, None);
            assert_eq!(handle.info.suggested_options, None);
            assert_eq!(handle.runtime.input_generation, 1);
            assert!(handle.runtime.accepted_input_at.is_some());
            assert_eq!(
                handle.runtime.min_peon_output_revision,
                handle.runtime.peon_output_revision
            );
        }
        let ws = state.workspace.lock().unwrap();
        let meta = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(meta.observed_status.as_deref(), Some("working"));
        assert_eq!(meta.attention.as_deref(), Some("working"));
        assert_eq!(meta.needs_user_input, None);
        assert_eq!(meta.detected_question, None);
        assert_eq!(meta.suggested_options, None);
    }

    #[test]
    fn terminal_input_without_observed_status_marks_working_without_churning_seeded_label() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "terminal-input-without-observed-status";
        let state = test_state_with_runtime_session(session_id);
        let metadata_root = dir.path().join(".orkworks-test");
        *state.workspace.lock().unwrap() = Some(crate::WorkspaceState {
            adopted_identity: None,
            evaluation_revocation: None,
            path: dir.path().to_path_buf(),
            metadata: crate::metadata::MetadataStore::new(&metadata_root),
            workflow_observations: crate::workflow_observations::WorkflowObservationStore::open(
                metadata_root.clone(),
            )
            .expect("open workflow observation store"),
            recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                metadata_root.clone(),
            )
            .expect("open recommendation store"),
            lease: None,
        });
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = crate::test_support::test_session_metadata(
                session_id,
                "Runtime Test",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.lifecycle_phase = "active".into();
            meta.lifecycle = "alive".into();
            meta.connectivity = "online".into();
            meta.terminal_outcome = None;
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        let line = "describe the next implementation step";
        let _ = crate::runtime::terminal_runtime::record_terminal_input(
            &state,
            session_id,
            &format!("{line}\r"),
        );

        let sessions = state.sessions.lock().unwrap();
        let handle = &sessions[session_id];
        // The label was already seeded ("Runtime Test" is not the creation
        // placeholder) — further input must not churn it (ADR 0029).
        assert_eq!(handle.info.label, "Runtime Test");
        assert_eq!(handle.info.attention.as_deref(), Some("working"));
        assert_eq!(handle.info.observed_status.as_deref(), Some("working"));
        drop(sessions);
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

        let ws = state.workspace.lock().unwrap();
        let meta = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(meta.label, "Runtime Test");
        assert_eq!(meta.last_user_input.as_deref(), Some(line));
        assert_eq!(meta.attention.as_deref(), Some("working"));
        assert_eq!(meta.observed_status.as_deref(), Some("working"));
    }

    #[tokio::test]
    async fn output_within_startup_grace_is_replayed_without_marking_attention_working() {
        // The output must come within the grace, but after the old deadline that
        // started before the resize wait. `sleep` can take 100 ms too long on
        // macOS, so each attempt corrects for how late the last one was.
        let grace_ends = INITIAL_RESIZE_GRACE + STARTUP_ATTENTION_GRACE;
        let target = grace_ends - INITIAL_RESIZE_GRACE / 2;
        let mut delay = Duration::from_millis(1900);
        for _ in 0..6 {
            let seen = output_after_startup(delay).await;
            if (STARTUP_ATTENTION_GRACE..grace_ends).contains(&seen) {
                return;
            }
            delay = (delay + target).saturating_sub(seen);
        }
        panic!("this computer is too slow to print within the startup grace");
    }

    /// Checks output that comes within the grace, and returns when it came.
    async fn output_after_startup(delay: Duration) -> Duration {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "runtime-startup-grace";
        let state = test_state_with_runtime_session(session_id);

        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();
        let mut events = output_tx.subscribe();

        // start_session_runtime waits INITIAL_RESIZE_GRACE before it spawns the
        // child. The child on Windows always waits 1.9 seconds.
        #[cfg(windows)]
        let command = {
            let _ = delay;
            windows_startup_fixture(dir.path(), "windows_startup_grace_attention_fixture_child")
        };
        #[cfg(not(windows))]
        let command = harness::CommandSpec {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                format!(
                    "sleep {}; printf 'startup-grace-output\\n'; sleep 1",
                    delay.as_secs_f64()
                ),
            ],
            cwd: dir.path().display().to_string(),
        };

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.runtime = runtime;
            handle.pending_work_signal = Some(arm_pending_work_signal(
                "submitted command",
                tokio::time::Instant::now(),
                std::time::Duration::ZERO,
            ));
        }

        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        let launched = std::time::Instant::now();
        start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        )
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match events.recv().await {
                    Ok(RuntimeEvent::Output { chunk, .. })
                        if String::from_utf8_lossy(&chunk).contains("startup-grace-output") =>
                    {
                        break;
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => panic!("unexpected runtime event error: {error}"),
                }
            }
        })
        .await
        .expect("process should emit startup output within the grace window");
        let seen = launched.elapsed();

        let handle = state.sessions.lock().unwrap();
        let session = handle.get(session_id).unwrap();
        assert!(session
            .runtime
            .replay
            .snapshot()
            .iter()
            .any(|(_, chunk)| String::from_utf8_lossy(chunk).contains("startup-grace-output")));
        assert!(session
            .output_buffer
            .snapshot()
            .iter()
            .any(|line| line.contains("startup-grace-output")));
        if seen >= INITIAL_RESIZE_GRACE + STARTUP_ATTENTION_GRACE {
            let _ = kill_tx.send(true);
            return seen;
        }
        assert_ne!(session.info.attention.as_deref(), Some("working"));
        assert_ne!(session.info.observed_status.as_deref(), Some("working"));
        assert!(
            session.pending_work_signal.is_some(),
            "output inside the startup grace must not consume the armed signal; \
             promotion stays possible for post-grace output (issue #390)"
        );
        drop(handle);

        let _ = kill_tx.send(true);
        seen
    }

    #[tokio::test]
    async fn partial_hookless_terminal_input_does_not_promote_before_submission() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "runtime-hookless-working";
        let state = test_state_with_runtime_session(session_id);
        let metadata_root = dir.path().join(".orkworks-test");
        *state.workspace.lock().unwrap() = Some(crate::WorkspaceState {
            adopted_identity: None,
            evaluation_revocation: None,
            path: dir.path().to_path_buf(),
            metadata: crate::metadata::MetadataStore::new(&metadata_root),
            workflow_observations: crate::workflow_observations::WorkflowObservationStore::open(
                metadata_root.clone(),
            )
            .expect("open workflow observation store"),
            recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                metadata_root.clone(),
            )
            .expect("open recommendation store"),
            lease: None,
        });
        {
            let ws = state.workspace.lock().unwrap();
            let mut meta = crate::test_support::test_session_metadata(
                session_id,
                "Runtime Test",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.lifecycle_phase = "active".into();
            meta.lifecycle = "alive".into();
            meta.connectivity = "online".into();
            meta.terminal_outcome = None;
            ws.as_ref().unwrap().metadata.write_session(&meta);
        }

        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();
        let mut events = output_tx.subscribe();
        #[cfg(windows)]
        let command =
            windows_startup_fixture(dir.path(), "windows_partial_attention_fixture_child");
        #[cfg(not(windows))]
        let command = harness::CommandSpec {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "sleep 2.2; printf 'unsolicited-output\\n'; read -r command; printf 'qualifying-output\\n'; sleep 1".into(),
            ],
            cwd: dir.path().display().to_string(),
        };
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.runtime = runtime;
        }

        let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        )
        .await
        .unwrap();

        assert!(crate::runtime::terminal_runtime::record_terminal_input(
            &state, session_id, "work",
        )
        .is_none());
        send_runtime_command(
            &state,
            session_id,
            RuntimeCommand::Input {
                data: "work".into(),
                accepted: None,
            },
        )
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match events.recv().await {
                    Ok(RuntimeEvent::Output { chunk, .. })
                        if String::from_utf8_lossy(&chunk).contains("unsolicited-output") =>
                    {
                        break;
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => panic!("unexpected runtime event error: {error}"),
                }
            }
        })
        .await
        .expect("process should produce unsolicited output after startup grace");
        assert_eq!(
            state.sessions.lock().unwrap()[session_id]
                .info
                .observed_status
                .as_deref(),
            None,
            "accepted partial terminal input must not mark the session working before Enter"
        );

        assert!(crate::runtime::terminal_runtime::record_terminal_input(
            &state, session_id, " now\r",
        )
        .is_some());
        send_runtime_command(
            &state,
            session_id,
            RuntimeCommand::Input {
                data: " now\r".into(),
                accepted: None,
            },
        )
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match events.recv().await {
                    Ok(RuntimeEvent::Output { chunk, .. })
                        if String::from_utf8_lossy(&chunk).contains("qualifying-output") =>
                    {
                        break;
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => panic!("unexpected runtime event error: {error}"),
                }
            }
        })
        .await
        .expect("submitted terminal command should produce qualifying output");

        let sessions = state.sessions.lock().unwrap();
        let handle = sessions.get(session_id).unwrap();
        assert_eq!(handle.info.observed_status.as_deref(), Some("working"));
        assert_eq!(handle.info.attention.as_deref(), Some("working"));
        drop(sessions);

        let ws = state.workspace.lock().unwrap();
        let meta = ws
            .as_ref()
            .unwrap()
            .metadata
            .read_session(session_id)
            .unwrap();
        assert_eq!(meta.observed_status.as_deref(), Some("working"));
        assert_eq!(meta.attention.as_deref(), Some("working"));
        assert_eq!(meta.metadata_source, "process");
    }

    #[tokio::test]
    async fn capable_terminal_input_immediately_marks_working_without_hook_signal() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "runtime-capable-work-signal";
        let state = test_state_with_runtime_session(session_id);
        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();
        let mut events = output_tx.subscribe();
        #[cfg(windows)]
        let command =
            windows_startup_fixture(dir.path(), "windows_capable_attention_fixture_child");
        #[cfg(not(windows))]
        let command = harness::CommandSpec {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "read -r command; printf 'capable-output\\n'; sleep 1".into(),
            ],
            cwd: dir.path().display().to_string(),
        };
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.active_work_hook = true;
            handle.runtime = runtime;
        }

        let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        )
        .await
        .unwrap();

        tokio::time::sleep(STARTUP_ATTENTION_GRACE + Duration::from_millis(50)).await;
        assert!(crate::runtime::terminal_runtime::record_terminal_input(
            &state,
            session_id,
            "work now\r",
        )
        .is_some());
        send_runtime_command(
            &state,
            session_id,
            RuntimeCommand::Input {
                data: "work now\r".into(),
                accepted: None,
            },
        )
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match events.recv().await {
                    Ok(RuntimeEvent::Output { chunk, .. })
                        if String::from_utf8_lossy(&chunk).contains("capable-output") =>
                    {
                        break;
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => panic!("unexpected runtime event error: {error}"),
                }
            }
        })
        .await
        .expect("capable terminal command should produce output");

        let handle = state.sessions.lock().unwrap();
        assert!(handle[session_id].pending_work_signal.is_none());
        assert_eq!(
            handle[session_id].info.observed_status.as_deref(),
            Some("working")
        );
        assert_eq!(
            handle[session_id].info.attention.as_deref(),
            Some("working")
        );
    }

    #[test]
    fn persist_terminal_size_authoritative_call_writes_through_ending_phase() {
        // The terminal-status transition calls the application operation with
        // `authoritative: true`
        // *after* it has already flipped lifecycle_phase to "ending" — it must
        // still write its own size rather than backing off like a live-resize
        // caller would.
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "authoritative-session".to_string();

        let mut info =
            crate::test_support::test_session_info(id.clone(), "Auth", "/tmp", "ended", "t0");
        info.lifecycle_phase = "ending".into();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info,
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: SessionRuntime::detached(40, 120),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        crate::session_application::SessionApplication::new(state.clone())
            .persist_terminal_size(&id, true);

        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        assert_eq!(ws.metadata.read_terminal_size(&id), Some((120, 40)));
    }

    #[test]
    fn persist_terminal_size_non_authoritative_call_always_reads_current_state_not_a_stale_value() {
        // Unlike the pre-fix implementation, this operation takes no cols/rows
        // parameters at all — it re-reads whatever is currently in
        // `handle.runtime` at the moment it actually writes. That structurally
        // rules out the race a deferred (spawn_blocking) live-resize write used
        // to be able to hit: there is no captured value that can go stale while
        // the write is in flight, because nothing is captured across the call.
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "fresh-read-session".to_string();

        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: crate::test_support::test_session_info(
                    id.clone(),
                    "Fresh",
                    "/tmp",
                    "running",
                    "t0",
                ),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: SessionRuntime::detached(24, 80),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        // A newer size lands in-memory (as a real resize would) before this
        // deferred write actually runs.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&id).unwrap();
            handle.runtime.last_rows = 55;
            handle.runtime.last_cols = 210;
        }

        crate::session_application::SessionApplication::new(state.clone())
            .persist_terminal_size(&id, false);

        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        assert_eq!(ws.metadata.read_terminal_size(&id), Some((210, 55)));
    }

    #[tokio::test]
    async fn terminal_size_persistence_is_scheduled_without_waiting_for_workspace_lock() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "background-terminal-size-session".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: crate::test_support::test_session_info(
                    id.clone(),
                    "Background resize",
                    "/tmp",
                    "running",
                    "t0",
                ),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: SessionRuntime::detached(55, 210),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        let workspace = state.workspace.lock().unwrap();
        let mut persist = schedule_terminal_size_persist(&state, &id, 55, 210);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), persist.wait())
                .await
                .is_err(),
            "the persistence worker should be blocked on the held workspace lock, not its caller"
        );
        drop(workspace);
        tokio::time::timeout(Duration::from_secs(1), persist.wait())
            .await
            .expect("persistence should finish after releasing the workspace lock")
            .expect("persistence attempt should succeed");
        let workspace = state.workspace.lock().unwrap();
        assert_eq!(
            workspace.as_ref().unwrap().metadata.read_terminal_size(&id),
            Some((210, 55))
        );
    }

    #[tokio::test]
    async fn terminal_size_persistence_coalesces_while_workspace_lock_is_held() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "coalesced-terminal-size-session".to_string();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: crate::test_support::test_session_info(
                    id.clone(),
                    "Coalesced resize",
                    "/tmp",
                    "running",
                    "t0",
                ),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime: SessionRuntime::detached(55, 210),
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        let workspace = state.workspace.lock().unwrap();
        let mut completions = Vec::new();
        for generation in 0..16_u16 {
            apply_runtime_size_to_state(&state, &id, 55 + generation, 210 + generation);
            completions.push(schedule_terminal_size_persist(
                &state,
                &id,
                55 + generation,
                210 + generation,
            ));
        }

        let persistence = state.sessions.lock().unwrap()[&id]
            .runtime
            .terminal_size_persist
            .clone();
        {
            let persistence = persistence.lock().unwrap();
            assert!(persistence.running, "a persistence worker should be active");
            assert_eq!(persistence.generation, 16);
            assert_eq!(persistence.target_size, Some((225, 70)));
            assert_eq!(persistence.durable_size, None);
        }
        for completion in &mut completions {
            assert!(
                tokio::time::timeout(Duration::from_millis(20), completion.wait())
                    .await
                    .is_err(),
                "resize acknowledgements should wait while metadata persistence is blocked"
            );
        }
        drop(workspace);

        for completion in completions {
            let mut completion = completion;
            tokio::time::timeout(Duration::from_secs(1), completion.wait())
                .await
                .expect("coalesced persistence should finish after releasing the lock")
                .expect("persistence attempt should succeed");
        }
        let workspace = state.workspace.lock().unwrap();
        assert_eq!(
            workspace.as_ref().unwrap().metadata.read_terminal_size(&id),
            Some((225, 70)),
            "the coalesced write should persist the newest dimensions"
        );
        drop(workspace);

        let persistence = state.sessions.lock().unwrap()[&id]
            .runtime
            .terminal_size_persist
            .clone();
        let generation_before_same_size = persistence.lock().unwrap().generation;
        let mut already_durable = schedule_terminal_size_persist(&state, &id, 70, 225);
        tokio::time::timeout(Duration::from_millis(20), already_durable.wait())
            .await
            .expect("already-durable same-size persistence should complete immediately")
            .expect("already-durable same-size persistence should succeed");
        assert_eq!(
            persistence.lock().unwrap().generation,
            generation_before_same_size,
            "an already-durable same-size resize should not schedule another write"
        );
    }

    #[tokio::test]
    async fn update_runtime_size_persists_terminal_size_for_orphan_recovery() {
        // If the daemon restarts mid-session, orphan reconciliation
        // (metadata::reconcile_orphaned_session) has no in-memory runtime handle
        // and never reaches the terminal-status transition that would otherwise
        // write `.terminal-size`. Without a live-resize fallback like this, replay
        // falls back to fit-to-container and misrenders recorded output that used
        // absolute-column cursor addressing computed for the original PTY width.
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "resize-session".to_string();

        let (runtime, control_rx) = SessionRuntime::live(24, 80);
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: crate::test_support::test_session_info(
                    id.clone(),
                    "Resize",
                    "/tmp",
                    "running",
                    "t0",
                ),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        let workspace = state.workspace.lock().unwrap();
        let driver = acknowledge_resize_as_startup(state.clone(), id.clone(), control_rx);
        let mut resize = tokio::spawn({
            let state = state.clone();
            let id = id.clone();
            async move { update_runtime_size(&state, &id, 55, 210).await }
        });
        assert!(
            tokio::time::timeout(Duration::from_millis(20), &mut resize)
                .await
                .is_err(),
            "resize should not be acknowledged to its caller before dimensions are persisted"
        );
        drop(workspace);
        let result = tokio::time::timeout(Duration::from_secs(1), &mut resize)
            .await
            .expect("resize should finish once persistence can acquire the workspace lock")
            .unwrap();
        driver.await.unwrap();
        assert_eq!(result, Ok(()));
        let workspace = state.workspace.lock().unwrap();
        assert_eq!(
            workspace.as_ref().unwrap().metadata.read_terminal_size(&id),
            Some((210, 55))
        );
    }

    #[tokio::test]
    async fn update_runtime_size_does_not_overwrite_terminal_size_after_ending_transition() {
        // A resize message queued before the terminal websocket task noticed the
        // session ended can still reach `update_runtime_size` while the handle
        // lingers in `state.sessions` during the "ending" lifecycle window
        // (bounded by `final_scan_timeout_secs` in `finalize_session_ending`). It
        // must not clobber the authoritative size the terminal-status transition
        // already wrote — the buffered replay bytes were never rendered at this
        // stale resize's dimensions.
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "ending-session".to_string();

        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            ws.metadata.write_terminal_size(&id, 100, 30);
        }

        let mut info =
            crate::test_support::test_session_info(id.clone(), "Ending", "/tmp", "ended", "t0");
        info.lifecycle_phase = "ending".into();
        let (runtime, control_rx) = SessionRuntime::live(30, 100);
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info,
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        let driver = acknowledge_resize_as_startup(state.clone(), id.clone(), control_rx);
        let result = update_runtime_size(&state, &id, 55, 210).await;
        driver.await.unwrap();
        assert_eq!(result, Ok(()));

        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        assert_eq!(ws.metadata.read_terminal_size(&id), Some((100, 30)));
    }

    #[tokio::test]
    async fn update_runtime_size_persists_when_same_size_is_not_yet_durable() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "unchanged-session".to_string();

        let (runtime, control_rx) = SessionRuntime::live(55, 210);
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: crate::test_support::test_session_info(
                    id.clone(),
                    "Unchanged",
                    "/tmp",
                    "running",
                    "t0",
                ),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        let driver = acknowledge_resize_as_startup(state.clone(), id.clone(), control_rx);
        let result = update_runtime_size(&state, &id, 55, 210).await;
        driver.await.unwrap();
        assert_eq!(result, Ok(()));

        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        assert_eq!(ws.metadata.read_terminal_size(&id), Some((210, 55)));
    }

    #[tokio::test]
    async fn terminal_resize_ack_does_not_wait_for_metadata_lock() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "fast-resize-session".to_string();
        let (runtime, control_rx) = SessionRuntime::live(55, 210);
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: crate::test_support::test_session_info(
                    id.clone(),
                    "Fast resize",
                    "/tmp",
                    "running",
                    "t0",
                ),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        let driver = acknowledge_resize_as_startup(state.clone(), id.clone(), control_rx);
        let workspace_guard = state.workspace.lock().unwrap();

        tokio::time::timeout(
            Duration::from_millis(100),
            apply_runtime_size_without_waiting_for_persistence(&state, &id, 55, 210),
        )
        .await
        .expect("terminal resize should not wait for metadata persistence")
        .expect("PTY resize should be acknowledged");
        let persistence_queue = state.sessions.lock().unwrap()[&id]
            .runtime
            .terminal_size_persist
            .clone();
        assert_eq!(
            persistence_queue
                .lock()
                .unwrap()
                .completion
                .receiver_count(),
            0,
            "the terminal socket path should not retain one persistence waiter per resize"
        );
        drop(workspace_guard);
        driver.await.unwrap();
    }

    #[tokio::test]
    async fn runtime_exit_finishes_with_pending_output_recency_when_metadata_lock_is_held() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "held-exit-workspace-lock".to_string();
        let (mut runtime, _control_rx) = SessionRuntime::live(24, 80);
        {
            let workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_ref().unwrap();
            let metadata = crate::test_support::test_session_metadata(
                &id,
                "Held exit",
                "/tmp",
                "running",
                "t0",
                "t0",
            );
            ws.metadata.write_session(&metadata);
            runtime.bind_output_recency_store(ws.metadata.session_reader());
        }
        let now = tokio::time::Instant::now();
        assert!(runtime
            .record_output_recency("2026-11-19T08:00:00Z".into(), now)
            .is_some());
        assert!(runtime
            .record_output_recency("2026-11-19T08:00:01Z".into(), now + Duration::from_secs(1))
            .is_none());
        let generation = runtime.run_generation();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: crate::test_support::test_session_info(
                    id.clone(),
                    "Held exit",
                    "/tmp",
                    "running",
                    "t0",
                ),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        let workspace_guard = state.workspace.lock().unwrap();
        let finalized = tokio::time::timeout(
            EXIT_STATUS_TRANSITION_GRACE * 2 + Duration::from_millis(100),
            handle_runtime_exit(&state, &id, generation, "ended"),
        )
        .await
        .expect("runtime exit must not wait indefinitely for metadata persistence");
        assert!(finalized);
        assert_eq!(
            state.sessions.lock().unwrap()[&id].info.lifecycle_phase,
            "ending"
        );
        drop(workspace_guard);
    }

    #[tokio::test]
    async fn runtime_exit_enters_ending_when_transition_lock_is_held() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "held-exit-transition-lock".to_string();
        let (runtime, _control_rx) = SessionRuntime::live(24, 80);
        let generation = runtime.run_generation();
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: crate::test_support::test_session_info(
                    id.clone(),
                    "Held transition lock",
                    "/tmp",
                    "running",
                    "t0",
                ),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        let mut metadata = crate::test_support::test_session_metadata(
            id.clone(),
            "Held transition lock",
            dir.path().display().to_string(),
            "running",
            "t0",
            "t0",
        );
        metadata.lifecycle_phase = "active".into();
        metadata.lifecycle = "alive".into();
        metadata.observed_status = Some("working".into());
        metadata.metadata_source = "peon".into();
        metadata.metadata_confidence = 0.8;
        metadata.final_observed_status_snapshot = None;
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let transition_guard = state.prompt_transition_lock.lock().unwrap();
        let finalized = tokio::time::timeout(
            EXIT_STATUS_TRANSITION_GRACE * 2,
            handle_runtime_exit(&state, &id, generation, "ended"),
        )
        .await
        .expect("runtime exit must remain bounded while the transition lock is held");
        assert!(
            finalized,
            "the current runtime generation must enter finalization"
        );

        let finalized_after_release = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if state.sessions.lock().unwrap()[&id].info.lifecycle_phase == "ended" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .is_ok();
        let live_phase = state.sessions.lock().unwrap()[&id]
            .info
            .lifecycle_phase
            .clone();
        let stored = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&id)
            .unwrap();
        let stored_phase = stored.lifecycle_phase.clone();
        let stored_status = stored.status.clone();
        let final_snapshot = stored.final_observed_status_snapshot.unwrap();
        drop(transition_guard);

        assert!(
            finalized_after_release,
            "runtime exit should finalize while the transition lock remains held; live={live_phase:?}, metadata={stored_phase:?}"
        );
        assert_eq!(stored_phase, "ended");
        assert_eq!(stored_status, "ended");
        assert_eq!(final_snapshot.value.as_deref(), Some("working"));
        assert_eq!(final_snapshot.source, "peon");
        assert_eq!(final_snapshot.confidence, Some(0.8));
    }

    #[tokio::test]
    async fn update_runtime_size_does_not_commit_when_driver_has_closed_control_channel() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "closed-resize-session".to_string();

        let (mut runtime, control_rx) = SessionRuntime::live(24, 80);
        runtime.resize_closed = true;
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: crate::test_support::test_session_info(
                    id.clone(),
                    "Closed resize",
                    "/tmp",
                    "running",
                    "t0",
                ),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );
        drop(control_rx);

        let result = update_runtime_size(&state, &id, 55, 210).await;
        assert_eq!(result, Err(()));
        assert_eq!(
            state.sessions.lock().unwrap()[&id].runtime.last_size(),
            (24, 80),
            "a rejected resize must not change the width used for output reassembly",
        );
        let ws_guard = state.workspace.lock().unwrap();
        let ws = ws_guard.as_ref().unwrap();
        assert_eq!(ws.metadata.read_terminal_size(&id), None);
    }

    #[tokio::test]
    async fn update_runtime_size_commits_a_resize_applied_before_exit_was_observed() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "applied-resize-before-exit-session".to_string();

        let (runtime, mut control_rx) = SessionRuntime::live(24, 80);
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        state.sessions.lock().unwrap().insert(
            id.clone(),
            crate::SessionHandle {
                info: crate::test_support::test_session_info(
                    id.clone(),
                    "Applied resize",
                    "/tmp",
                    "running",
                    "t0",
                ),
                kill_tx,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                runtime,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: crate::capacity_state::CapacityState::default(),
                active_work_hook: false,
            },
        );

        let driver_state = state.clone();
        let driver_id = id.clone();
        let driver = tokio::spawn(async move {
            let Some(RuntimeCommand::Resize {
                rows,
                cols,
                accepted: Some(accepted),
            }) = control_rx.recv().await
            else {
                panic!("resize command should be received");
            };
            apply_runtime_size_to_state(&driver_state, &driver_id, rows, cols);
            driver_state
                .sessions
                .lock()
                .unwrap()
                .get_mut(&driver_id)
                .unwrap()
                .runtime
                .resize_closed = true;
            let persistence = schedule_terminal_size_persist(&driver_state, &driver_id, rows, cols);
            let _ = accepted.send(Ok(persistence));
        });

        let result = update_runtime_size(&state, &id, 55, 210).await;
        driver.await.unwrap();
        assert_eq!(result, Ok(()));
        assert_eq!(
            state.sessions.lock().unwrap()[&id].runtime.last_size(),
            (55, 210),
            "an already-applied resize remains authoritative when child exit is observed before the caller resumes",
        );
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let persisted = state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_terminal_size(&id);
                if persisted == Some((210, 55)) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("applied live resize should persist asynchronously");
    }

    #[cfg(windows)]
    fn windows_startup_fixture(cwd: &std::path::Path, test: &str) -> harness::CommandSpec {
        harness::CommandSpec {
            program: std::env::current_exe()
                .expect("locate runtime test executable")
                .to_str()
                .expect("runtime test executable path")
                .to_owned(),
            args: vec![
                "--ignored".into(),
                "--exact".into(),
                format!("runtime::session_runtime::tests::{test}"),
            ],
            cwd: cwd.display().to_string(),
        }
    }

    #[cfg(windows)]
    fn windows_attention_write_marker(marker: &str) {
        // Write directly to the spawned child's console, bypassing libtest's
        // print capture so the parent observes the real PTY output.
        use std::io::Write;
        let mut stdout = std::io::stdout().lock();
        writeln!(stdout, "{marker}").unwrap();
        stdout.flush().unwrap();
    }

    #[cfg(windows)]
    fn windows_attention_read_submission() {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        assert_eq!(line.trim_end(), "work now");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "spawned by the native terminal attention test"]
    fn windows_submitted_attention_fixture_child() {
        std::thread::sleep(Duration::from_millis(2200));
        windows_attention_write_marker("model-output-after-single-key");
        std::thread::sleep(Duration::from_secs(1));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "spawned by the native terminal attention test"]
    fn windows_startup_grace_attention_fixture_child() {
        // Separate ConPTY's initial console-title sequence (which can contain
        // a long executable path) from the timed payload's logical row.
        windows_attention_write_marker("fixture-ready");
        std::thread::sleep(Duration::from_millis(1900));
        windows_attention_write_marker("startup-grace-output");
        std::thread::sleep(Duration::from_secs(1));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "spawned by the native terminal attention test"]
    fn windows_partial_attention_fixture_child() {
        std::thread::sleep(Duration::from_millis(2200));
        windows_attention_write_marker("unsolicited-output");
        windows_attention_read_submission();
        windows_attention_write_marker("qualifying-output");
        std::thread::sleep(Duration::from_secs(1));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "spawned by the native terminal attention test"]
    fn windows_capable_attention_fixture_child() {
        windows_attention_read_submission();
        windows_attention_write_marker("capable-output");
        std::thread::sleep(Duration::from_secs(1));
    }

    #[cfg(windows)]
    const STARTUP_FIXTURE_RELEASE: &str = "startup-fixture-release";

    #[cfg(windows)]
    fn wait_for_startup_fixture_release() {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while !std::path::Path::new(STARTUP_FIXTURE_RELEASE).exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "startup fixture parent did not release child"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "spawned by the native runtime startup test"]
    fn windows_startup_size_fixture_child() {
        // The locked dependency graph already enables Win32_System_Console.
        // Keep the qualification-pinned Cargo manifest unchanged.
        use windows_sys::Win32::System::Console::{
            GetConsoleScreenBufferInfo, GetStdHandle, CONSOLE_SCREEN_BUFFER_INFO, STD_OUTPUT_HANDLE,
        };

        let mut screen = CONSOLE_SCREEN_BUFFER_INFO::default();
        // SAFETY: Read the fixture's inherited console handle into a valid
        // writable structure. Neither call changes or takes ownership of it.
        assert_ne!(
            unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut screen) },
            0,
            "read initial console size"
        );
        let rows = screen.srWindow.Bottom - screen.srWindow.Top + 1;
        let cols = screen.srWindow.Right - screen.srWindow.Left + 1;
        std::fs::write("pty-size.tmp", format!("{rows} {cols}")).unwrap();
        std::fs::rename("pty-size.tmp", "pty-size.txt").unwrap();
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "spawned by the native runtime startup test"]
    fn windows_startup_cwd_fixture_child() {
        wait_for_startup_fixture_release();
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "spawned by the native runtime startup test"]
    fn windows_startup_report_token_fixture_child() {
        let token = std::env::var("ORKWORKS_REPORT_TOKEN").expect("fixture report token");
        std::fs::write("report-token.tmp", token).unwrap();
        std::fs::rename("report-token.tmp", "report-token.txt").unwrap();
        wait_for_startup_fixture_release();
    }

    #[tokio::test]
    async fn early_resize_after_start_sets_initial_pty_size_before_spawn() {
        let dir = tempfile::tempdir().unwrap();
        let output_path = dir.path().join("pty-size.txt");
        let session_id = "runtime-size";
        let state = test_state_with_runtime_session(session_id);

        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();
        let control_tx = runtime.control_tx.clone();

        #[cfg(windows)]
        let command = windows_startup_fixture(dir.path(), "windows_startup_size_fixture_child");
        #[cfg(not(windows))]
        let command = harness::CommandSpec {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                // The parent uses the final path as a readiness signal.
                "stty size > pty-size.tmp && mv pty-size.tmp pty-size.txt".into(),
            ],
            cwd: dir.path().display().to_string(),
        };

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.runtime = runtime;
        }

        let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        let runtime_task = tokio::spawn(start_session_runtime(
            state,
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        ));

        // The resize must be absorbed by capture_startup_runtime_state as the
        // initial PTY size, so it is queued before the runtime task is ever
        // polled: #[tokio::test] runs on the current-thread scheduler and the
        // send below completes without a yield point, so the command is
        // already in the control buffer when the task's startup grace recv
        // first runs. A timed sleep cannot establish this ordering — under CI
        // load its deadline can fire after INITIAL_RESIZE_GRACE expires, the
        // PTY spawns at the default size, and the child's `stty` beats the
        // post-spawn resize (observed flake in Main CI run 33470801718).
        control_tx
            .send(RuntimeCommand::Resize {
                rows: 40,
                cols: 120,
                accepted: None,
            })
            .await
            .unwrap();

        runtime_task.await.unwrap().unwrap();

        for _ in 0..20 {
            if output_path.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let size = std::fs::read_to_string(&output_path).unwrap();
        assert_eq!(size.trim(), "40 120");
    }

    #[tokio::test]
    async fn session_pid_is_captured_and_probes_the_real_process_cwd_then_clears_on_exit() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "runtime-live-cwd";
        let state = test_state_with_runtime_session(session_id);

        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();

        #[cfg(windows)]
        let command = windows_startup_fixture(dir.path(), "windows_startup_cwd_fixture_child");
        #[cfg(not(windows))]
        let command = harness::CommandSpec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "sleep 0.3".into()],
            cwd: dir.path().display().to_string(),
        };

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.runtime = runtime;
        }

        let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        let runtime_task = tokio::spawn(start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        ));

        // Spawn happens asynchronously inside the task; poll for the pid to land.
        let pid = {
            let mut found = None;
            for _ in 0..50 {
                if let Some(&pid) = state.session_pids.lock().unwrap().get(session_id) {
                    found = Some(pid);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            found.expect("session_pids should contain the spawned child's pid")
        };

        // Real end-to-end proof (issue #241): the captured pid resolves, via the
        // actual sysinfo-backed probe, to the real cwd the child was spawned in.
        let resolved = crate::procfs::live_cwds(&[pid])
            .remove(&pid)
            .expect("live_cwds should resolve the running child");
        let resolved_path = std::path::PathBuf::from(resolved);
        let expected = dir
            .path()
            .canonicalize()
            .unwrap_or_else(|_| dir.path().to_path_buf());
        assert_eq!(
            resolved_path.canonicalize().unwrap_or(resolved_path),
            expected
        );

        runtime_task.await.unwrap().unwrap();
        #[cfg(windows)]
        std::fs::write(dir.path().join(STARTUP_FIXTURE_RELEASE), []).unwrap();

        // start_session_runtime's own future resolves once initial setup
        // succeeds, not once the child has exited (matches the established
        // pattern in early_resize_after_start_sets_initial_pty_size_before_spawn
        // above); poll for the async exit-driven cleanup to land.
        wait_for_startup_fixture_exit(&state, session_id).await;
    }

    async fn wait_for_startup_fixture_exit(state: &Arc<crate::AppState>, session_id: &str) {
        let mut still_tracked = true;
        for _ in 0..100 {
            if !state.session_pids.lock().unwrap().contains_key(session_id) {
                still_tracked = false;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            !still_tracked,
            "session_pids entry should be cleared once the process has exited"
        );
    }

    #[tokio::test]
    async fn spawned_child_receives_a_verifiable_report_token_via_env() {
        let dir = tempfile::tempdir().unwrap();
        let output_path = dir.path().join("report-token.txt");
        let session_id = "runtime-report-token";
        let state = test_state_with_runtime_session(session_id);

        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();

        #[cfg(windows)]
        let command =
            windows_startup_fixture(dir.path(), "windows_startup_report_token_fixture_child");
        #[cfg(not(windows))]
        let command = harness::CommandSpec {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                // The trailing sleep keeps the child alive past the exit-driven
                // cleanup that would otherwise race with (and could win
                // against) this test's own capability check below.
                format!(
                    "printf '%s' \"$ORKWORKS_REPORT_TOKEN\" > {}; sleep 1",
                    output_path.display()
                ),
            ],
            cwd: dir.path().display().to_string(),
        };

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.runtime = runtime;
        }

        let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        )
        .await
        .unwrap();

        let mut token_from_env = None;
        for _ in 0..50 {
            if let Ok(contents) = std::fs::read_to_string(&output_path) {
                if !contents.is_empty() {
                    token_from_env = Some(contents);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let token_from_env = token_from_env.expect("child should have written its report token");

        assert_eq!(token_from_env.len(), 64);
        assert!(token_from_env.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(
            crate::runtime::terminal_runtime::verify_workflow_report_token(
                session_id,
                &token_from_env
            ),
            "the token the child actually received must match the registered capability"
        );
        #[cfg(windows)]
        std::fs::write(dir.path().join(STARTUP_FIXTURE_RELEASE), []).unwrap();
        #[cfg(windows)]
        wait_for_startup_fixture_exit(&state, session_id).await;
    }

    // Note: "regenerate on resume" is deliberately verified at the
    // capability-registry level
    // (`set_workflow_report_token_replaces_prior_value_on_resume` in
    // terminal_runtime.rs, alongside `new_workflow_report_token_generates_independent_values`
    // and this file's `spawned_child_receives_a_verifiable_report_token_via_env`)
    // rather than by driving two real, sequential PTY spawns through
    // `start_session_runtime` for one session id here. A real resume also
    // resets session lifecycle bookkeeping that lives in the
    // (out-of-scope-for-this-task) `resume_session` HTTP handler before
    // re-entering this function; without replicating that reset, a second
    // direct call races the first run's own asynchronous exit-driven
    // finalization for reasons unrelated to the reporting capability itself.
    // `set_workflow_report_token` unconditionally overwrites any prior entry
    // (see that test), which is the actual mechanism resume relies on.

    #[test]
    fn runtime_debug_remains_available_after_adding_startup_faults() {
        let runtime = SessionRuntime::detached(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let _diagnostic = format!("{runtime:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn startup_faults_classify_pty_io_without_publishing_running() {
        for (fault, expected) in [
            (StartupFault::PtyOpen, Code::PtyOpenFailed),
            (StartupFault::TerminalReader, Code::TerminalIoFailed),
            (StartupFault::TerminalWriter, Code::TerminalIoFailed),
        ] {
            let id = format!("startup-fault-{}", uuid::Uuid::new_v4());
            let state = test_state_with_runtime_session(&id);
            let dir = tempfile::tempdir().unwrap();
            let (mut runtime, control_rx) =
                SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
            runtime.startup_fault = Some(fault);
            let output_tx = runtime.output_tx.clone();
            {
                let mut sessions = state.sessions.lock().unwrap();
                let handle = sessions.get_mut(&id).unwrap();
                handle.info.status = "creating".into();
                handle.info.lifecycle_phase = "creating".into();
                handle.runtime = runtime;
            }
            let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);
            let error = start_session_runtime(
                state.clone(),
                SessionRuntimeLaunch {
                    id: id.clone(),
                    command: harness::CommandSpec {
                        program: "/bin/sh".into(),
                        args: vec!["-c".into(), "exec sleep 10".into()],
                        cwd: dir.path().display().to_string(),
                    },
                    initial_prompt: None,
                    control_rx,
                    output_tx,
                    kill_rx,
                    initial_size: PtySize {
                        rows: DEFAULT_TERMINAL_ROWS,
                        cols: DEFAULT_TERMINAL_COLS,
                        pixel_width: 0,
                        pixel_height: 0,
                    },
                },
            )
            .await
            .unwrap_err();
            assert_eq!(error.code, Some(expected));
            assert_eq!(
                state.sessions.lock().unwrap()[&id].info.status,
                "creating",
                "failed terminal setup must never resolve pending creation as running"
            );
            let safe = crate::startup_failure::StartupFailure::new(
                expected,
                crate::startup_failure::StartupOperation::Launch,
            );
            assert!(!serde_json::to_string(&safe)
                .unwrap()
                .contains("secret-token"));
            assert!(
                !crate::runtime::terminal_runtime::verify_workflow_report_token(
                    &id,
                    "secret-token"
                )
            );
        }
    }

    #[tokio::test]
    async fn os_randomness_failure_aborts_startup_before_spawning_a_child() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "runtime-report-token-forced-failure";
        let state = test_state_with_runtime_session(session_id);

        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();
        {
            let mut sessions = state.sessions.lock().unwrap();
            sessions.get_mut(session_id).unwrap().runtime = runtime;
        }

        let command = harness::CommandSpec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "sleep 5".into()],
            cwd: dir.path().display().to_string(),
        };

        let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        let result = {
            let _force = crate::runtime::terminal_runtime::ForceTokenGenerationFailure::enable();
            start_session_runtime(
                state.clone(),
                SessionRuntimeLaunch {
                    id: session_id.to_string(),
                    command,
                    initial_prompt: None,
                    control_rx,
                    output_tx,
                    kill_rx,
                    initial_size: PtySize {
                        rows: DEFAULT_TERMINAL_ROWS,
                        cols: DEFAULT_TERMINAL_COLS,
                        pixel_width: 0,
                        pixel_height: 0,
                    },
                },
            )
            .await
        };

        assert!(
            result.is_err(),
            "OS randomness failing must fail session startup, not silently spawn with a weak token"
        );
        assert!(
            state.session_pids.lock().unwrap().get(session_id).is_none(),
            "no child process should have been spawned"
        );
        assert!(
            !crate::runtime::terminal_runtime::verify_workflow_report_token(session_id, ""),
            "no capability should have been installed for the failed session"
        );
    }

    fn terminal_fixture_command(cwd: &std::path::Path, script: &str) -> harness::CommandSpec {
        #[cfg(windows)]
        let (program, args) = {
            let root = std::env::var_os("SystemRoot").expect("Windows system root");
            let cmd = std::path::Path::new(&root).join(r"System32\cmd.exe");
            (
                cmd.to_str()
                    .expect("Windows command interpreter path")
                    .to_owned(),
                vec!["/D".into(), "/C".into(), script.into()],
            )
        };
        #[cfg(not(windows))]
        let (program, args) = ("/bin/sh".to_owned(), vec!["-c".into(), script.into()]);
        harness::CommandSpec {
            program,
            args,
            cwd: cwd.display().to_string(),
        }
    }

    #[tokio::test]
    async fn session_exit_clears_pending_input_buffer() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "runtime-exit-clears-input-buf";
        let state = test_state_with_runtime_session(session_id);

        // A stale, unterminated keystroke left over from before the process exited.
        state
            .peon
            .input_buf
            .write()
            .unwrap()
            .insert(session_id.to_string(), "a".into());

        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();
        let mut events = output_tx.subscribe();

        let command = terminal_fixture_command(dir.path(), "exit 0");

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.runtime = runtime;
        }

        let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        let runtime_task = tokio::spawn(start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        ));

        // The event-processing loop (where the input_buf cleanup happens) runs
        // in a task detached from start_session_runtime's own returned future,
        // so wait for the Ended event rather than the outer future resolving.
        tokio::time::timeout(Duration::from_secs(3), async {
            runtime_task
                .await
                .expect("runtime startup task should finish")
                .expect("exit fixture should start");
            loop {
                match events.recv().await {
                    Ok(RuntimeEvent::Ended { .. }) => break,
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(err) => panic!("unexpected runtime event error: {err}"),
                }
            }
        })
        .await
        .expect("ended event should be emitted for a command that exits immediately");

        assert!(state
            .peon
            .input_buf
            .read()
            .unwrap()
            .get(session_id)
            .is_none());
    }

    #[tokio::test]
    async fn session_exit_persists_and_replays_unterminated_output_suffix() {
        use crate::metadata::TerminalOutputRecord;

        let dir = tempfile::tempdir().unwrap();
        let session_id = "runtime-exit-persists-suffix";
        let state = test_state_with_runtime_session(session_id);
        let metadata_root = dir.path().join(".orkworks-test");
        *state.workspace.lock().unwrap() = Some(crate::WorkspaceState {
            adopted_identity: None,
            evaluation_revocation: None,
            path: dir.path().to_path_buf(),
            metadata: crate::metadata::MetadataStore::new(&metadata_root),
            workflow_observations: crate::workflow_observations::WorkflowObservationStore::open(
                metadata_root.clone(),
            )
            .expect("open workflow observation store"),
            recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                metadata_root.clone(),
            )
            .expect("open recommendation store"),
            lease: None,
        });
        let replay_store = crate::metadata::MetadataStore::new(&metadata_root);

        let (runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let output_tx = runtime.output_tx.clone();
        let mut events = output_tx.subscribe();
        #[cfg(windows)]
        let script = {
            std::fs::write(
                dir.path().join("replay-fixture.txt"),
                b"one\r\ntwo\r\nthree",
            )
            .expect("write replay fixture");
            "type replay-fixture.txt"
        };
        #[cfg(not(windows))]
        let script = "printf 'one\\ntwo\\nthree'";
        let command = terminal_fixture_command(dir.path(), script);

        {
            let mut sessions = state.sessions.lock().unwrap();
            sessions.get_mut(session_id).unwrap().runtime = runtime;
        }

        let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        let runtime_task = tokio::spawn(start_session_runtime(
            state,
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        ));

        let captured = tokio::time::timeout(Duration::from_secs(3), async {
            runtime_task
                .await
                .expect("runtime startup task should finish")
                .expect("replay fixture should start");
            let mut captured = Vec::new();
            loop {
                match events.recv().await.expect("complete replay fixture events") {
                    RuntimeEvent::Output { chunk, .. } => captured.extend(chunk),
                    RuntimeEvent::Ended { status } => {
                        assert_eq!(status, "ended");
                        break captured;
                    }
                    event @ RuntimeEvent::Error { .. } => {
                        panic!("replay fixture failed: {event:?}")
                    }
                }
            }
        })
        .await
        .expect("ended event should be emitted for the completed command");

        // ConPTY can add terminal control sequences to the child output.
        let captured = String::from_utf8(captured).expect("UTF-8 replay fixture output");
        let suffix = captured.rsplit('\n').next().unwrap();
        assert!(
            suffix.contains("three"),
            "missing unterminated suffix in {captured:?}"
        );
        #[cfg(not(windows))]
        assert_eq!(suffix, "three");

        let replay = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let replay = replay_store.read_terminal_output(session_id, 10);
                if replay
                    .last()
                    .is_some_and(|record| record.text().contains("three"))
                {
                    break replay;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("persisted replay should contain the final unterminated suffix");

        assert_eq!(replay.last(), Some(&TerminalOutputRecord::raw(suffix, "")));
        let persisted: String = replay
            .iter()
            .flat_map(|record| match record {
                TerminalOutputRecord::Raw { text, delimiter } => {
                    [text.as_str(), delimiter.as_str()]
                }
                TerminalOutputRecord::Legacy(_) => panic!("expected raw replay record"),
            })
            .collect();
        assert_eq!(persisted, captured);
    }

    #[tokio::test]
    async fn runtime_exit_reports_nonzero_child_status() {
        check_nonzero_child_exit(false).await;
    }

    #[tokio::test]
    async fn waiter_closes_before_driver_receives_exit_and_drains_output() {
        check_nonzero_child_exit(true).await;
    }

    async fn check_nonzero_child_exit(observe: bool) {
        let dir = tempfile::tempdir().unwrap();
        let id = "runtime-nonzero-exit";
        let state = test_state_with_runtime_session(id);
        ingestion_test_workspace(&state, &dir);
        let cwd = dir.path().display().to_string();
        let metadata = crate::test_support::test_session_metadata(
            id,
            "Runtime Test",
            cwd.clone(),
            "running",
            "now",
            "now",
        );
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&metadata);

        let (mut runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        let identity = runtime.identity();
        let release = Arc::new(tokio::sync::Notify::new());
        if observe {
            runtime.observe_waiter();
            runtime.driver_release = Some(release.clone());
        }
        let owner = runtime.report_revoker(&identity);
        let output_tx = runtime.output_tx.clone();
        let mut events = output_tx.subscribe();
        state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
        let (_kill_tx, kill_rx) = tokio::sync::watch::channel(false);

        start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: id.into(),
                command: terminal_fixture_command(dir.path(), "echo waiter-output && exit 7"),
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        )
        .await
        .unwrap();

        if observe {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let exited = state.sessions.lock().unwrap()[id]
                        .runtime
                        .waiter_exited(&identity);
                    if exited == Some(true) {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("the waiter must close independently of driver delivery");
            assert!(state.sessions.lock().unwrap()[id]
                .runtime
                .reserve_first_report(&identity, Box::new([1]))
                .is_none());
            assert!(!owner.as_ref().unwrap().revoked());
            release.notify_one();
        }

        let mut output = Vec::new();
        let event = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let event = events.recv().await.expect("terminal output channel");
                match event {
                    RuntimeEvent::Output { chunk, .. } => output.extend(chunk),
                    terminal => break terminal,
                }
            }
        })
        .await
        .expect("nonzero exit must emit a terminal event");
        assert!(String::from_utf8_lossy(&output).contains("waiter-output"));
        assert_eq!(
            owner.map(|handle| handle.revoked()),
            observe.then_some(false)
        );
        assert_eq!(
            event,
            RuntimeEvent::Error {
                code: "pty_child_exit_failed".into(),
                message: "Exited with code 7".into(),
            }
        );

        let outcome = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let metadata = state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .read_session(id)
                    .unwrap();
                if metadata.lifecycle_phase == "ended" {
                    break metadata.terminal_outcome;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("failed child exit must finalize");
        assert_eq!(outcome.as_deref(), Some("error"));
    }

    #[tokio::test]
    async fn backpressure_flooding_runtime_still_exits_promptly_on_kill() {
        let dir = tempfile::tempdir().unwrap();
        let session_id = "runtime-flood";
        let state = test_state_with_runtime_session(session_id);

        let (mut runtime, control_rx) =
            SessionRuntime::live(DEFAULT_TERMINAL_ROWS, DEFAULT_TERMINAL_COLS);
        runtime.observe_waiter();
        let report_owner = runtime.report_revoker(&runtime.identity()).unwrap();
        let output_tx = runtime.output_tx.clone();
        let mut events = output_tx.subscribe();

        #[cfg(windows)]
        let script = "for /L %i in (1,1,100000) do @echo flood%i";
        #[cfg(not(windows))]
        let script = "i=0; while :; do printf 'flood%06d\\n' \"$i\"; i=$((i+1)); done";
        let command = terminal_fixture_command(dir.path(), script);

        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(session_id).unwrap();
            handle.runtime = runtime;
        }

        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        let runtime_task = tokio::spawn(start_session_runtime(
            state,
            SessionRuntimeLaunch {
                id: session_id.to_string(),
                command,
                initial_prompt: None,
                control_rx,
                output_tx,
                kill_rx,
                initial_size: PtySize {
                    rows: DEFAULT_TERMINAL_ROWS,
                    cols: DEFAULT_TERMINAL_COLS,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        ));

        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match events.recv().await {
                    Ok(RuntimeEvent::Output { chunk, .. })
                        if chunk.windows(6).any(|bytes| {
                            bytes.starts_with(b"flood") && bytes[5].is_ascii_digit()
                        }) =>
                    {
                        break;
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(err) => panic!("unexpected runtime event error before kill: {err}"),
                }
            }
        })
        .await
        .expect("flooding process should emit output quickly");

        // Ended follows child exit, reader drain (up to one second), and
        // Windows reader cancellation. Apply the existing kill budget to
        // the entire sequence rather than starting a second one-second clock.
        let kill_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let _ = kill_tx.send(true);

        tokio::time::timeout_at(kill_deadline, runtime_task)
            .await
            .expect("runtime startup must complete within the kill budget")
            .unwrap()
            .unwrap();

        let ended_status = tokio::time::timeout_at(kill_deadline, async {
            loop {
                match events.recv().await {
                    Ok(RuntimeEvent::Ended { status }) => break status,
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(err) => panic!("unexpected runtime event error after kill: {err}"),
                }
            }
        })
        .await
        .expect("kill should stop a flooding runtime and emit Ended within the kill budget");

        assert_eq!(ended_status, "killed");
        assert!(report_owner.revoked());
    }

    #[test]
    fn backpressure_driver_event_channel_is_bounded() {
        let (tx, mut rx) = make_driver_event_channel();

        for _ in 0..DRIVER_EVENT_BUFFER_CAPACITY {
            tx.try_send(DriverEvent::output(vec![1]))
                .expect("driver queue should accept up to its configured capacity");
        }

        assert!(
            matches!(
                tx.try_send(DriverEvent::output(vec![2])),
                Err(tokio::sync::mpsc::error::TrySendError::Full(
                    DriverEvent::Output(_)
                ))
            ),
            "driver queue must apply backpressure once full"
        );

        assert!(matches!(rx.try_recv(), Ok(DriverEvent::Output(_))));
    }

    #[test]
    fn child_exit_drain_waits_for_queued_reader_output() {
        let (tx, mut rx) = make_driver_event_channel();
        let child_exit = Ok(ExitStatus::with_exit_code(0));

        for _ in 0..DRIVER_EVENT_BUFFER_CAPACITY {
            tx.try_send(DriverEvent::output(vec![1]))
                .expect("reader output should fill the bounded driver queue");
        }

        assert!(
            !should_finalize_driver_exit(Some(&child_exit), true, !rx.is_empty()),
            "the drain deadline must not skip reader output already queued under backpressure"
        );

        while rx.try_recv().is_ok() {}
        assert!(should_finalize_driver_exit(
            Some(&child_exit),
            true,
            !rx.is_empty()
        ));
    }

    #[test]
    fn child_exit_drain_keeps_receiving_queued_output_when_persist_backlog_is_full() {
        assert!(!should_receive_driver_events(
            DRIVER_EVENT_BUFFER_CAPACITY,
            true,
            false,
        ));
        assert!(should_receive_driver_events(
            DRIVER_EVENT_BUFFER_CAPACITY,
            true,
            true,
        ));
        assert!(!should_receive_driver_events(
            DRIVER_EVENT_BUFFER_CAPACITY,
            false,
            true,
        ));
    }

    #[tokio::test]
    async fn child_exit_signal_is_delivered_while_output_queue_is_full() {
        let (event_tx, _event_rx) = make_driver_event_channel();
        let (exit_tx, mut exit_rx) = make_child_exit_channel();
        for _ in 0..DRIVER_EVENT_BUFFER_CAPACITY {
            event_tx
                .try_send(DriverEvent::output(vec![1]))
                .expect("output queue should fill to its capacity");
        }

        exit_tx
            .send(Ok(ExitStatus::with_exit_code(7)))
            .expect("lifecycle channel is independent of output backpressure");
        assert_eq!(exit_rx.try_recv().unwrap().unwrap().exit_code(), 7);
    }

    #[test]
    fn wait_error_still_drains_reader_output_before_finalization() {
        let wait_error = Err("wait failed".to_string());
        assert!(!should_finalize_driver_exit(
            Some(&wait_error),
            false,
            false
        ));
        assert!(!should_finalize_driver_exit(Some(&wait_error), true, true));
        assert!(should_finalize_driver_exit(Some(&wait_error), true, false));
    }

    #[test]
    fn backpressure_persist_channel_is_bounded() {
        let (tx, mut rx) = make_persist_channel();

        for _ in 0..PERSIST_QUEUE_CAPACITY {
            tx.try_send(vec!["line".into()])
                .expect("persist queue should accept up to its configured capacity");
        }

        assert!(
            matches!(
                tx.try_send(vec!["overflow".into()]),
                Err(tokio::sync::mpsc::error::TrySendError::Full(_))
            ),
            "persist queue must apply backpressure once full"
        );

        assert!(matches!(rx.try_recv(), Ok(lines) if lines == vec!["line".to_string()]));
    }

    #[test]
    fn persist_records_keep_newline_delimited_output_unchanged() {
        let mut buffer = Vec::new();
        let data = b"one\r\ntwo\nthree";

        assert_eq!(
            drain_persist_records(&mut buffer, data),
            vec![
                crate::metadata::TerminalOutputRecord::raw("one", "\r\n"),
                crate::metadata::TerminalOutputRecord::raw("two", "\n"),
            ],
        );
        assert_eq!(buffer, b"three");
    }

    #[test]
    fn peon_observes_capped_newline_free_redraws_before_exit() {
        let mut buffer = Vec::new();
        let data = vec![b'x'; MAX_PARTIAL_PERSIST_BYTES * 2 + 5];
        let records = drain_persist_records(&mut buffer, &data);
        let mut pending = Some("wrapped-prefix".to_string());
        let output = reassemble_peon_records(&mut pending, &records, 134);

        assert_eq!(output.len(), 2, "partial redraw records must reach Peon");
        assert_eq!(
            output[0],
            format!("wrapped-prefix{}", "x".repeat(MAX_PARTIAL_PERSIST_BYTES))
        );
        assert_eq!(output[1], "x".repeat(MAX_PARTIAL_PERSIST_BYTES));
        assert!(
            pending.is_none(),
            "partial records must not accumulate off-buffer"
        );
        assert_eq!(buffer, b"xxxxx");
    }

    #[test]
    fn peon_records_preserve_newline_wrap_chaining() {
        let mut buffer = Vec::new();
        let data = b"abcdefghij\nklm\nnext\n";
        let records = drain_persist_records(&mut buffer, data);
        let mut pending = None;
        assert_eq!(
            reassemble_peon_records(&mut pending, &records, 10),
            vec!["abcdefghijklm", "next"]
        );
        assert!(pending.is_none());
    }

    #[test]
    fn persist_records_flush_a_newline_free_suffix_at_each_byte_cap() {
        let mut buffer = Vec::new();
        let data = vec![b'x'; MAX_PARTIAL_PERSIST_BYTES * 2 + 5];

        assert_eq!(
            drain_persist_records(&mut buffer, &data),
            vec![
                crate::metadata::TerminalOutputRecord::raw(
                    "x".repeat(MAX_PARTIAL_PERSIST_BYTES),
                    "",
                ),
                crate::metadata::TerminalOutputRecord::raw(
                    "x".repeat(MAX_PARTIAL_PERSIST_BYTES),
                    "",
                ),
            ],
        );
        assert_eq!(buffer, vec![b'x'; 5]);
    }

    #[test]
    fn persist_records_keep_complete_lines_before_flushing_a_capped_suffix() {
        let mut buffer = Vec::new();
        let mut data = b"first\n".to_vec();
        data.extend(vec![b'x'; MAX_PARTIAL_PERSIST_BYTES]);

        assert_eq!(
            drain_persist_records(&mut buffer, &data),
            vec!["first".to_string()],
        );
        assert_eq!(buffer, vec![b'x'; MAX_PARTIAL_PERSIST_BYTES]);
    }

    #[test]
    fn persist_records_keep_an_exact_cap_partial_until_its_newline_arrives() {
        let mut buffer = Vec::new();
        let data = vec![b'x'; MAX_PARTIAL_PERSIST_BYTES];

        assert!(drain_persist_records(&mut buffer, &data).is_empty());
        assert_eq!(buffer, vec![b'x'; MAX_PARTIAL_PERSIST_BYTES]);

        assert_eq!(
            drain_persist_records(&mut buffer, b"\n"),
            vec!["x".repeat(MAX_PARTIAL_PERSIST_BYTES)],
        );
        assert!(buffer.is_empty());
    }

    #[test]
    fn persist_records_keep_crlf_split_across_chunks_intact() {
        let mut buffer = Vec::new();
        let data = b"first\r";

        assert!(drain_persist_records(&mut buffer, data).is_empty());
        assert_eq!(
            drain_persist_records(&mut buffer, b"\nsecond\n"),
            vec![
                crate::metadata::TerminalOutputRecord::raw("first", "\r\n"),
                crate::metadata::TerminalOutputRecord::raw("second", "\n"),
            ],
        );
        assert!(buffer.is_empty());
    }

    #[test]
    fn persist_records_keep_a_split_utf8_character_for_the_next_chunk() {
        let mut buffer = Vec::new();
        let mut data = vec![b'x'; MAX_PARTIAL_PERSIST_BYTES - 1];
        data.extend_from_slice(&[0xE2, 0x82]);

        assert_eq!(
            drain_persist_records(&mut buffer, &data),
            vec!["x".repeat(MAX_PARTIAL_PERSIST_BYTES - 1)],
        );
        assert_eq!(buffer, vec![0xE2, 0x82]);

        assert!(drain_persist_records(&mut buffer, &[0xAC]).is_empty());
        assert_eq!(String::from_utf8(buffer).unwrap(), "€");
    }

    #[test]
    fn persist_records_keep_a_split_utf8_character_after_invalid_bytes() {
        let mut buffer = Vec::new();
        let mut data = vec![0xFF];
        data.extend(vec![b'x'; MAX_PARTIAL_PERSIST_BYTES - 3]);
        data.extend_from_slice(&[0xE2, 0x82]);

        assert_eq!(
            drain_persist_records(&mut buffer, &data),
            Vec::<String>::new(),
        );
        let mut expected = vec![0xFF];
        expected.extend(vec![b'x'; MAX_PARTIAL_PERSIST_BYTES - 3]);
        expected.extend_from_slice(&[0xE2, 0x82]);
        assert_eq!(buffer, expected);

        assert_eq!(
            drain_persist_records(&mut buffer, &[0xAC]),
            vec![format!(
                "\u{fffd}{}",
                "x".repeat(MAX_PARTIAL_PERSIST_BYTES - 3)
            )],
        );
        assert_eq!(String::from_utf8(buffer).unwrap(), "€");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn cancel_synchronous_reader_interrupts_a_blocked_pipe_read() {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows_sys::Win32::{Foundation::HANDLE, System::Pipes::CreatePipe};

        let mut read_handle: HANDLE = std::ptr::null_mut();
        let mut write_handle: HANDLE = std::ptr::null_mut();
        assert_eq!(
            unsafe { CreatePipe(&mut read_handle, &mut write_handle, std::ptr::null(), 0,) },
            1,
            "test pipe should be created",
        );
        let mut reader = unsafe { std::fs::File::from_raw_handle(read_handle) };
        let _writer = unsafe { OwnedHandle::from_raw_handle(write_handle) };
        let reader_state = Arc::new(Mutex::new(WindowsReaderThreadState::default()));
        let reader_state_task = reader_state.clone();
        let reader_task = tokio::task::spawn_blocking(move || {
            reader_state_task.lock().unwrap().thread_id = unsafe { GetCurrentThreadId() };
            let mut byte = [0u8; 1];
            let result = reader.read(&mut byte);
            reader_state_task.lock().unwrap().finished = true;
            result
        });

        tokio::time::timeout(Duration::from_secs(2), async {
            while reader_state.lock().unwrap().thread_id == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("reader worker should publish its Windows thread id");
        tokio::time::timeout(Duration::from_secs(2), async {
            while !reader_state.lock().unwrap().finished {
                let _ = cancel_synchronous_reader(&reader_state);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("CancelSynchronousIo should interrupt the blocked pipe read");
        assert!(reader_task.await.unwrap().is_err());
    }
}

#[cfg(all(test, unix))]
#[path = "codex_native_diagnostic.rs"]
mod native_diagnostic;

#[cfg(test)]
mod sql_observer_driver_tests;

#[cfg(all(test, unix))]
mod evaluation_close_driver_tests {
    use super::*;
    use crate::taskmaster::publication_lifecycle::testing::Fixture;
    fn runtime_fixture() -> (
        tempfile::TempDir,
        Arc<AppState>,
        Fixture,
        mpsc::Receiver<RuntimeCommand>,
        broadcast::Sender<RuntimeEvent>,
        tokio::sync::watch::Receiver<bool>,
    ) {
        let (root, state, authority, _) =
            crate::session_application::evaluation_close_tests::fixture();
        let (mut runtime, control) = SessionRuntime::live(24, 80);
        runtime.evaluation_revocation = Some(authority.runtime.clone());
        let output = runtime.output_tx.clone();
        let kill = {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut("evaluation-close").unwrap();
            h.runtime = runtime;
            h.kill_tx.subscribe()
        };
        (root, state, authority, control, output, kill)
    }

    fn launch_for_script(
        root: &std::path::Path,
        script: &str,
        control_rx: mpsc::Receiver<RuntimeCommand>,
        output_tx: broadcast::Sender<RuntimeEvent>,
        kill_rx: tokio::sync::watch::Receiver<bool>,
    ) -> SessionRuntimeLaunch {
        SessionRuntimeLaunch {
            id: "evaluation-close".into(),
            command: harness::CommandSpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script.into()],
                cwd: root.display().to_string(),
            },
            initial_prompt: None,
            control_rx,
            output_tx,
            kill_rx,
            initial_size: PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn evaluation_close_natural_exit_cutoff_precedes_exit_notification_and_finalization() {
        let (root, state, authority, control, output, kill) = runtime_fixture();
        let mut events = output.subscribe();
        let entered = authority.observe_close();
        let held = authority.hold_latch();
        let (observed, mut observation) = mpsc::unbounded_channel();
        start_session_runtime_inner(
            state.clone(),
            launch_for_script(root.path(), "exit 0", control, output, kill),
            RuntimeStartExtras {
                exit_observed_tx: Some(observed),
                native_fixture: None,
            },
        )
        .await
        .unwrap();
        tokio::task::spawn_blocking(move || {
            entered.recv_timeout(std::time::Duration::from_secs(3))
        })
        .await
        .unwrap()
        .unwrap();
        let notification_waits = observation.try_recv().is_err();
        let ordinary_locks_free =
            state.sessions.try_lock().is_ok() && state.workspace.try_lock().is_ok();
        drop(held);
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if matches!(events.recv().await.unwrap(), RuntimeEvent::Ended { .. }) {
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert!(
            notification_waits,
            "exit notification must not precede the close cutoff"
        );
        assert!(ordinary_locks_free);
        assert!(!authority.can_respond());
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn evaluation_close_driver_task_abort_closes_retained_binding() {
        let (root, state, authority, control, output, kill) = runtime_fixture();
        let owner = {
            let mut sessions = state.sessions.lock().unwrap();
            let runtime = &mut sessions.get_mut("evaluation-close").unwrap().runtime;
            runtime.observe_waiter();
            runtime.report_revoker(&runtime.identity()).unwrap()
        };
        start_session_runtime(
            state.clone(),
            launch_for_script(root.path(), "read line", control, output, kill),
        )
        .await
        .unwrap();
        let pid = state.session_pids.lock().unwrap()["evaluation-close"];
        struct OwnedFixturePid(u32);
        impl Drop for OwnedFixturePid {
            fn drop(&mut self) {
                unsafe {
                    libc::kill(self.0 as i32, libc::SIGKILL);
                }
            }
        }
        let _cleanup = OwnedFixturePid(pid);
        assert!(
            authority.can_respond(),
            "successful startup transfers rather than drops its guard"
        );
        let abort = state.sessions.lock().unwrap()["evaluation-close"]
            .runtime
            .evaluation_driver_abort
            .clone()
            .unwrap();
        abort.abort();
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while !abort.is_finished() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(!authority.can_respond());
        assert!(owner.revoked());
    }
}

#[cfg(all(test, unix))]
mod evaluation_close_post_spawn_tests {
    use super::*;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn evaluation_close_post_spawn_abort_closes_before_killing_old_child() {
        let (root, state, old, _) = crate::session_application::evaluation_close_tests::fixture();
        let id = format!("evaluation-post-spawn-{}", uuid::Uuid::new_v4());
        let (mut runtime, control) = SessionRuntime::live(24, 80);
        runtime.evaluation_revocation = Some(old.runtime.clone());
        let output = runtime.output_tx.clone();
        let kill = {
            let mut sessions = state.sessions.lock().unwrap();
            let mut handle = sessions.remove("evaluation-close").unwrap();
            handle.info.id = id.clone();
            handle.runtime = runtime;
            let kill = handle.kill_tx.subscribe();
            sessions.insert(id.clone(), handle);
            kill
        };
        let (checked, resume) = pause_startup_after_ending_check(id.clone());
        let started = tokio::spawn(start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: id.clone(),
                command: harness::CommandSpec {
                    program: "/bin/sh".into(),
                    args: vec!["-c".into(), "read line".into()],
                    cwd: root.path().display().to_string(),
                },
                initial_prompt: None,
                control_rx: control,
                output_tx: output,
                kill_rx: kill,
                initial_size: PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        ));
        tokio::time::timeout(std::time::Duration::from_secs(3), checked)
            .await
            .unwrap()
            .unwrap();
        let pid = state.session_pids.lock().unwrap()[&id];
        struct OwnedPid(u32);
        impl Drop for OwnedPid {
            fn drop(&mut self) {
                unsafe {
                    libc::kill(self.0 as i32, libc::SIGKILL);
                }
            }
        }
        let _cleanup = OwnedPid(pid);
        let next = crate::taskmaster::publication_lifecycle::testing::Fixture::new();
        let entered = old.observe_close();
        let held = old.hold_latch();
        {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut(&id).unwrap();
            h.runtime = SessionRuntime::detached(24, 80);
            h.runtime.evaluation_revocation = Some(next.runtime.clone());
        }
        resume.send(()).unwrap();
        tokio::task::spawn_blocking(move || {
            entered.recv_timeout(std::time::Duration::from_secs(3))
        })
        .await
        .unwrap()
        .unwrap();
        let child_still_alive = unsafe { libc::kill(pid as i32, 0) } == 0;
        let sessions_free = state.sessions.try_lock().is_ok();
        drop(held);
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(5), started)
                .await
                .unwrap()
                .unwrap()
                .is_err()
        );
        assert!(
            child_still_alive && sessions_free,
            "cutoff must precede owned-child kill outside session locks"
        );
        assert!(!old.can_respond());
        assert!(next.can_respond());
    }
}

#[cfg(all(test, unix))]
mod evaluation_close_write_failure_tests {
    use super::*;
    async fn run_failure(editor: bool) {
        let (root, state, authority, _) =
            crate::session_application::evaluation_close_tests::fixture();
        let (mut runtime, control) = SessionRuntime::live(24, 80);
        runtime.evaluation_revocation = Some(authority.runtime.clone());
        let retained = Arc::new(Mutex::new(None));
        runtime.evaluation_writer_fault = Some(EvaluationWriterFaultConfig {
            kind: if editor {
                EvaluationWriterFault::Reject
            } else {
                EvaluationWriterFault::Panic
            },
            retained: retained.clone(),
        });
        let output = runtime.output_tx.clone();
        let mut events = output.subscribe();
        let kill = {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut("evaluation-close").unwrap();
            h.runtime = runtime;
            if editor {
                h.info.harness_id = Some("opencode".into());
            }
            h.kill_tx.subscribe()
        };
        let entered = authority.observe_close();
        let held = authority.hold_latch();
        start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: "evaluation-close".into(),
                command: harness::CommandSpec {
                    program: "/bin/sh".into(),
                    args: vec!["-c".into(), r"printf '\033[?2004h'; read line".into()],
                    cwd: root.path().display().to_string(),
                },
                initial_prompt: Some("synthetic prompt".into()),
                control_rx: control,
                output_tx: output,
                kill_rx: kill,
                initial_size: PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        )
        .await
        .unwrap();
        let pid = state.session_pids.lock().unwrap()["evaluation-close"];
        struct OwnedPid(u32);
        impl Drop for OwnedPid {
            fn drop(&mut self) {
                unsafe {
                    libc::kill(self.0 as i32, libc::SIGKILL);
                }
            }
        }
        let _cleanup = OwnedPid(pid);
        tokio::task::spawn_blocking(move || {
            entered.recv_timeout(std::time::Duration::from_secs(10))
        })
        .await
        .unwrap()
        .unwrap();
        let alive_before_cutoff = unsafe { libc::kill(pid as i32, 0) } == 0;
        let ordinary_locks_free =
            state.sessions.try_lock().is_ok() && state.workspace.try_lock().is_ok();
        drop(held);
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if matches!(
                    events.recv().await.unwrap(),
                    RuntimeEvent::Ended { .. } | RuntimeEvent::Error { .. }
                ) {
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert!(
            alive_before_cutoff && ordinary_locks_free,
            "editor={editor}, child_alive={alive_before_cutoff}, locks_free={ordinary_locks_free}"
        );
        assert!(!authority.can_respond());
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn evaluation_close_writer_failure_precedes_owned_child_kill() {
        run_failure(false).await;
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn evaluation_close_initial_editor_failure_precedes_owned_child_kill() {
        run_failure(true).await;
    }
}

#[cfg(all(test, unix))]
mod evaluation_close_native_failure_tests {
    use super::*;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn evaluation_close_native_observer_failure_precedes_owned_tui_kill() {
        let (root, state, authority, _) =
            crate::session_application::evaluation_close_tests::fixture();
        let id = format!("evaluation-native-failure-{}", uuid::Uuid::new_v4());
        let (mut runtime, control) = SessionRuntime::live(24, 80);
        runtime.observe_waiter();
        runtime.evaluation_revocation = Some(authority.runtime.clone());
        let output = runtime.output_tx.clone();
        let mut events = output.subscribe();
        let kill = {
            let mut sessions = state.sessions.lock().unwrap();
            let mut h = sessions.remove("evaluation-close").unwrap();
            h.info.id = id.clone();
            h.info.harness = Some("codex".into());
            h.runtime = runtime;
            let kill = h.kill_tx.subscribe();
            sessions.insert(id.clone(), h);
            kill
        };
        let (plan, environment) = super::super::codex_native::fixture_plan_and_env(
            root.path(),
            &state.integration_probe_cache,
            true,
        );
        start_session_runtime_inner(
            state.clone(),
            SessionRuntimeLaunch {
                id: id.clone(),
                command: harness::CommandSpec {
                    program: "/bin/echo".into(),
                    args: vec!["no-fallback".into()],
                    cwd: root.path().display().to_string(),
                },
                initial_prompt: None,
                control_rx: control,
                output_tx: output,
                kill_rx: kill,
                initial_size: PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
            RuntimeStartExtras {
                exit_observed_tx: None,
                native_fixture: Some((plan, environment)),
            },
        )
        .await
        .unwrap();
        let (server, tui): (i32, i32) =
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    if let (Ok(server), Ok(tui)) = (
                        std::fs::read_to_string(root.path().join("pid")),
                        std::fs::read_to_string(root.path().join("tui-pid")),
                    ) {
                        if let (Ok(server), Ok(tui)) = (server.trim().parse(), tui.trim().parse()) {
                            break (server, tui);
                        }
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
        struct OwnedPids(i32, i32);
        impl Drop for OwnedPids {
            fn drop(&mut self) {
                unsafe {
                    libc::kill(self.0, libc::SIGKILL);
                    libc::kill(self.1, libc::SIGKILL);
                }
            }
        }
        let _cleanup = OwnedPids(server, tui);
        let decision = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                {
                    let sessions = state.sessions.lock().unwrap();
                    let runtime = &sessions[&id].runtime;
                    if let Some(held) =
                        runtime.reserve_first_report(&runtime.identity(), Box::new([1]))
                    {
                        break held.decide(runtime, &[1]).unwrap();
                    }
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the active waiter must admit the candidate before observer failure");
        let entered = authority.observe_close();
        let held = authority.hold_latch();
        assert_eq!(unsafe { libc::kill(server, libc::SIGTERM) }, 0);
        tokio::task::spawn_blocking(move || {
            entered.recv_timeout(std::time::Duration::from_secs(5))
        })
        .await
        .unwrap()
        .unwrap();
        let tui_alive_at_cutoff = unsafe { libc::kill(tui, 0) } == 0;
        let sessions = state.sessions.try_lock();
        let sessions_free = sessions.is_ok();
        let report_closed_at_cutoff = sessions.is_ok_and(|sessions| {
            let runtime = &sessions[&id].runtime;
            decision.invalidated(runtime) && decision.delivery_closed(runtime)
        });
        let ordinary_locks_free = sessions_free && state.workspace.try_lock().is_ok();
        drop(held);
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if matches!(
                    events.recv().await.unwrap(),
                    RuntimeEvent::Error { .. } | RuntimeEvent::Ended { .. }
                ) {
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert!(tui_alive_at_cutoff && ordinary_locks_free);
        assert!(
            report_closed_at_cutoff,
            "observer failure must veto reports before waiting on evaluation"
        );
        assert!(!authority.can_respond());
    }
}

#[cfg(all(test, unix))]
mod worktree_instruction_startup_tests {
    use super::*;
    use std::time::Duration;
    async fn exercise(mode: &str) {
        let root = tempfile::tempdir().unwrap();
        let id = format!("instruction-startup-{mode}-{}", uuid::Uuid::new_v4());
        let state = super::tests::test_state_with_runtime_session(&id);
        let (fixture, command) =
            super::super::worktree_instructions::testing::RuntimeFixture::new(root.path());
        let (mut runtime, control) = SessionRuntime::live(24, 80);
        runtime.instruction_fixture = Some(fixture.clone());
        let output = runtime.output_tx.clone();
        let (kill_tx, kill_rx) = tokio::sync::watch::channel(false);
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&id).unwrap();
            handle.runtime = runtime;
            handle.kill_tx = kill_tx.clone();
        }
        let start = tokio::spawn(start_session_runtime(
            state.clone(),
            SessionRuntimeLaunch {
                id: id.clone(),
                command: command.clone(),
                initial_prompt: None,
                control_rx: control,
                output_tx: output,
                kill_rx,
                initial_size: PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            },
        ));
        tokio::time::timeout(Duration::from_secs(2), fixture.entered.notified())
            .await
            .expect("startup must await instruction preparation");
        match mode {
            "cancel" => {
                kill_tx.send(true).unwrap();
            }
            "replace" => {
                state.sessions.lock().unwrap().get_mut(&id).unwrap().runtime =
                    SessionRuntime::detached(24, 80);
            }
            "drift" => {
                std::fs::write(&fixture.reporter, "drift").unwrap();
            }
            _ => {}
        }
        fixture.release.notify_one();
        let result = tokio::time::timeout(Duration::from_secs(3), start)
            .await
            .unwrap()
            .unwrap();
        assert!(result.is_err()); // test fixture stops at the exact spawn boundary
        let snapshot = fixture.snapshot.lock().unwrap();
        if matches!(mode, "cancel" | "replace") {
            assert!(
                snapshot.is_none(),
                "cancelled/replaced startup must never reach spawn"
            );
        } else {
            let capture = snapshot
                .as_ref()
                .expect("startup must reach the pre-spawn boundary");
            if mode == "drift" {
                assert!(capture.selector.is_none());
                assert_eq!(
                    capture.argv,
                    std::iter::once(&command.program)
                        .chain(command.args.iter())
                        .map(std::ffi::OsString::from)
                        .collect::<Vec<_>>()
                );
            } else {
                assert_eq!(
                    capture.selector.as_deref(),
                    Some("ses_0123456789abcdef0123456789abcdef")
                );
                assert_eq!(
                    capture.argv.last().unwrap(),
                    "ses_0123456789abcdef0123456789abcdef"
                );
                assert_eq!(capture.argv[capture.argv.len() - 2], "--session");
            }
        }
        assert!(!state.session_pids.lock().unwrap().contains_key(&id));
    }
    #[tokio::test]
    async fn worktree_instruction_cancel_during_preparation_never_spawns() {
        exercise("cancel").await;
    }
    #[tokio::test]
    async fn worktree_instruction_replacement_during_preparation_never_spawns() {
        exercise("replace").await;
    }
    #[tokio::test]
    async fn worktree_instruction_success_reaches_spawn_with_coherent_scope() {
        exercise("success").await;
    }
    #[tokio::test]
    async fn worktree_instruction_drift_before_spawn_keeps_original_command() {
        exercise("drift").await;
    }
}

#[cfg(test)]
#[path = "session_runtime/agent_reporting_tests.rs"]
mod agent_reporting_tests;

#[cfg(test)]
#[path = "session_runtime/write_outcome_tests.rs"]
mod write_outcome_tests;
