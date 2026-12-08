//! Lock-free instrumentation for `AppState::projection_lock` wait and hold timings.
//!
//! Tracks strictly process-wide integer counters, microsecond latency buckets,
//! and static holder labels so live residual input-fence waits and holds can be
//! measured directly without recording session IDs, paths, prompts, or terminal
//! input bytes.

use serde::Serialize;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

/// Threshold at or above which a wait or hold is counted as slow and retained
/// in the last-slow diagnostic slot (50 ms).
pub(crate) const SLOW_THRESHOLD_US: u64 = 50_000;

const BUCKET_COUNT: usize = 6;
const NO_HOLDER: usize = usize::MAX;

/// Fixed, static classification of every production `projection_lock` caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum FenceHolder {
    TerminalInputPrepare = 0,
    TerminalInputBookkeeping = 1,
    ProjectionCaptureCapacity = 2,
    ProjectionSnapshot = 3,
    ProjectionFinalVerify = 4,
    ProjectionBranchPublish = 5,
    WorkspaceUpdates = 6,
    SessionAction = 7,
    SessionApplication = 8,
    BackgroundRuntime = 9,
    Other = 10,
}

impl FenceHolder {
    pub(crate) const COUNT: usize = 11;

    pub(crate) const ALL: [FenceHolder; Self::COUNT] = [
        Self::TerminalInputPrepare,
        Self::TerminalInputBookkeeping,
        Self::ProjectionCaptureCapacity,
        Self::ProjectionSnapshot,
        Self::ProjectionFinalVerify,
        Self::ProjectionBranchPublish,
        Self::WorkspaceUpdates,
        Self::SessionAction,
        Self::SessionApplication,
        Self::BackgroundRuntime,
        Self::Other,
    ];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::TerminalInputPrepare => "terminal_input_prepare",
            Self::TerminalInputBookkeeping => "terminal_input_bookkeeping",
            Self::ProjectionCaptureCapacity => "projection_capture_capacity",
            Self::ProjectionSnapshot => "projection_snapshot",
            Self::ProjectionFinalVerify => "projection_final_verify",
            Self::ProjectionBranchPublish => "projection_branch_publish",
            Self::WorkspaceUpdates => "workspace_updates",
            Self::SessionAction => "session_action",
            Self::SessionApplication => "session_application",
            Self::BackgroundRuntime => "background_runtime",
            Self::Other => "other",
        }
    }

    pub(crate) const fn is_terminal_input(self) -> bool {
        matches!(
            self,
            Self::TerminalInputPrepare | Self::TerminalInputBookkeeping
        )
    }

    fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

fn duration_to_u64_us(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

fn duration_to_u64_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn bucket_index(duration_us: u64) -> usize {
    match duration_us {
        0..1_000 => 0,
        1_000..5_000 => 1,
        5_000..20_000 => 2,
        20_000..50_000 => 3,
        50_000..200_000 => 4,
        _ => 5,
    }
}

#[derive(Default)]
struct HolderCounters {
    acquisitions: AtomicU64,
    total_wait_us: AtomicU64,
    max_wait_us: AtomicU64,
    slow_wait_events: AtomicU64,
    wait_buckets: [AtomicU64; BUCKET_COUNT],
    total_hold_us: AtomicU64,
    max_hold_us: AtomicU64,
    slow_hold_events: AtomicU64,
    hold_buckets: [AtomicU64; BUCKET_COUNT],
}

impl HolderCounters {
    fn record_wait(&self, wait_us: u64) {
        self.acquisitions.fetch_add(1, Ordering::Relaxed);
        self.total_wait_us.fetch_add(wait_us, Ordering::Relaxed);
        self.max_wait_us.fetch_max(wait_us, Ordering::Relaxed);
        if wait_us >= SLOW_THRESHOLD_US {
            self.slow_wait_events.fetch_add(1, Ordering::Relaxed);
        }
        self.wait_buckets[bucket_index(wait_us)].fetch_add(1, Ordering::Relaxed);
    }

    fn record_hold(&self, hold_us: u64) {
        self.total_hold_us.fetch_add(hold_us, Ordering::Relaxed);
        self.max_hold_us.fetch_max(hold_us, Ordering::Relaxed);
        if hold_us >= SLOW_THRESHOLD_US {
            self.slow_hold_events.fetch_add(1, Ordering::Relaxed);
        }
        self.hold_buckets[bucket_index(hold_us)].fetch_add(1, Ordering::Relaxed);
    }

    fn snapshot(&self) -> TimingSummary {
        TimingSummary {
            acquisitions: self.acquisitions.load(Ordering::Relaxed),
            total_wait_us: self.total_wait_us.load(Ordering::Relaxed),
            max_wait_us: self.max_wait_us.load(Ordering::Relaxed),
            slow_wait_events: self.slow_wait_events.load(Ordering::Relaxed),
            wait_buckets: LatencyBuckets::from_atomics(&self.wait_buckets),
            total_hold_us: self.total_hold_us.load(Ordering::Relaxed),
            max_hold_us: self.max_hold_us.load(Ordering::Relaxed),
            slow_hold_events: self.slow_hold_events.load(Ordering::Relaxed),
            hold_buckets: LatencyBuckets::from_atomics(&self.hold_buckets),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LatencyBuckets {
    pub(crate) lt1ms: u64,
    pub(crate) ms1_to_5: u64,
    pub(crate) ms5_to_20: u64,
    pub(crate) ms20_to_50: u64,
    pub(crate) ms50_to_200: u64,
    pub(crate) ge200ms: u64,
}

impl LatencyBuckets {
    fn from_atomics(raw: &[AtomicU64; BUCKET_COUNT]) -> Self {
        Self {
            lt1ms: raw[0].load(Ordering::Relaxed),
            ms1_to_5: raw[1].load(Ordering::Relaxed),
            ms5_to_20: raw[2].load(Ordering::Relaxed),
            ms20_to_50: raw[3].load(Ordering::Relaxed),
            ms50_to_200: raw[4].load(Ordering::Relaxed),
            ge200ms: raw[5].load(Ordering::Relaxed),
        }
    }

    fn saturating_add(self, other: Self) -> Self {
        Self {
            lt1ms: self.lt1ms.saturating_add(other.lt1ms),
            ms1_to_5: self.ms1_to_5.saturating_add(other.ms1_to_5),
            ms5_to_20: self.ms5_to_20.saturating_add(other.ms5_to_20),
            ms20_to_50: self.ms20_to_50.saturating_add(other.ms20_to_50),
            ms50_to_200: self.ms50_to_200.saturating_add(other.ms50_to_200),
            ge200ms: self.ge200ms.saturating_add(other.ge200ms),
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TimingSummary {
    pub(crate) acquisitions: u64,
    pub(crate) total_wait_us: u64,
    pub(crate) max_wait_us: u64,
    pub(crate) slow_wait_events: u64,
    pub(crate) wait_buckets: LatencyBuckets,
    pub(crate) total_hold_us: u64,
    pub(crate) max_hold_us: u64,
    pub(crate) slow_hold_events: u64,
    pub(crate) hold_buckets: LatencyBuckets,
}

impl TimingSummary {
    fn merge(&mut self, other: &Self) {
        self.acquisitions = self.acquisitions.saturating_add(other.acquisitions);
        self.total_wait_us = self.total_wait_us.saturating_add(other.total_wait_us);
        self.max_wait_us = self.max_wait_us.max(other.max_wait_us);
        self.slow_wait_events = self.slow_wait_events.saturating_add(other.slow_wait_events);
        self.wait_buckets = self.wait_buckets.saturating_add(other.wait_buckets);
        self.total_hold_us = self.total_hold_us.saturating_add(other.total_hold_us);
        self.max_hold_us = self.max_hold_us.max(other.max_hold_us);
        self.slow_hold_events = self.slow_hold_events.saturating_add(other.slow_hold_events);
        self.hold_buckets = self.hold_buckets.saturating_add(other.hold_buckets);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HolderTimingSnapshot {
    pub(crate) holder: &'static str,
    #[serde(flatten)]
    pub(crate) summary: TimingSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SlowWaitEvent {
    pub(crate) holder: &'static str,
    pub(crate) wait_us: u64,
    pub(crate) uptime_ms: u64,
    pub(crate) prior_holder: Option<&'static str>,
    pub(crate) prior_hold_us: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SlowHoldEvent {
    pub(crate) holder: &'static str,
    pub(crate) hold_us: u64,
    pub(crate) uptime_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InputFenceDiagnosticsSnapshot {
    pub(crate) uptime_ms: u64,
    pub(crate) slow_threshold_us: u64,
    pub(crate) terminal_input: TimingSummary,
    pub(crate) holders: Vec<HolderTimingSnapshot>,
    pub(crate) last_slow_wait: Option<SlowWaitEvent>,
    pub(crate) last_slow_hold: Option<SlowHoldEvent>,
}

#[derive(Default)]
struct SlowEventsState {
    last_slow_wait: Option<SlowWaitEvent>,
    last_slow_hold: Option<SlowHoldEvent>,
}

/// Process-wide lock-free accumulator for `AppState::projection_lock` timings.
pub(crate) struct InputFenceMetrics {
    started_at: Instant,
    holders: [HolderCounters; FenceHolder::COUNT],
    // Written only while holding `projection_lock` right before release, and read
    // immediately after acquiring `projection_lock`, so mutex synchronization
    // gives exact causal attribution of the preceding holder without extra locks.
    last_holder_id: AtomicUsize,
    last_holder_hold_us: AtomicU64,
    // Touched only on cold slow events (>= SLOW_THRESHOLD_US) and never while
    // holding `projection_lock` (preventing any lock-order inversion).
    slow_events: Mutex<SlowEventsState>,
}

impl Default for InputFenceMetrics {
    fn default() -> Self {
        Self::new()
    }
}

impl InputFenceMetrics {
    pub(crate) fn new() -> Self {
        Self {
            started_at: Instant::now(),
            holders: std::array::from_fn(|_| HolderCounters::default()),
            last_holder_id: AtomicUsize::new(NO_HOLDER),
            last_holder_hold_us: AtomicU64::new(0),
            slow_events: Mutex::new(SlowEventsState::default()),
        }
    }

    pub(crate) fn lock<'a>(
        &'a self,
        mutex: &'a Mutex<()>,
        holder: FenceHolder,
    ) -> Result<ProjectionFenceGuard<'a>, PoisonError<MutexGuard<'a, ()>>> {
        let wait_start = Instant::now();
        let guard = mutex.lock()?;
        let acquired_at = Instant::now();
        let wait_us = duration_to_u64_us(acquired_at.saturating_duration_since(wait_start));
        Ok(self.enter_guard(guard, holder, acquired_at, wait_us))
    }

    pub(crate) fn try_lock<'a>(
        &'a self,
        mutex: &'a Mutex<()>,
        holder: FenceHolder,
    ) -> Result<ProjectionFenceGuard<'a>, TryLockError<MutexGuard<'a, ()>>> {
        let guard = mutex.try_lock()?;
        let acquired_at = Instant::now();
        Ok(self.enter_guard(guard, holder, acquired_at, 0))
    }

    fn enter_guard<'a>(
        &'a self,
        guard: MutexGuard<'a, ()>,
        holder: FenceHolder,
        acquired_at: Instant,
        wait_us: u64,
    ) -> ProjectionFenceGuard<'a> {
        self.holders[holder as usize].record_wait(wait_us);
        // Capture the immediately preceding holder under `projection_lock` so
        // slow-wait recording after unlock knows who just released the fence.
        let pending_slow_wait = (wait_us >= SLOW_THRESHOLD_US).then(|| {
            let prior_id = self.last_holder_id.load(Ordering::Relaxed);
            let prior_holder = FenceHolder::from_index(prior_id).map(FenceHolder::label);
            let prior_hold_us =
                prior_holder.map(|_| self.last_holder_hold_us.load(Ordering::Relaxed));
            SlowWaitEvent {
                holder: holder.label(),
                wait_us,
                uptime_ms: duration_to_u64_ms(
                    acquired_at.saturating_duration_since(self.started_at),
                ),
                prior_holder,
                prior_hold_us,
            }
        });
        ProjectionFenceGuard {
            guard: Some(guard),
            metrics: self,
            holder,
            acquired_at,
            pending_slow_wait,
        }
    }

    fn record_slow_events(
        &self,
        holder: FenceHolder,
        slow_wait: Option<SlowWaitEvent>,
        slow_hold: Option<SlowHoldEvent>,
    ) {
        if let Some(ref event) = slow_wait {
            if holder.is_terminal_input() {
                tracing::warn!(
                    holder = event.holder,
                    wait_us = event.wait_us,
                    prior_holder = event.prior_holder.unwrap_or("unknown"),
                    prior_hold_us = event.prior_hold_us.unwrap_or(0),
                    "slow terminal input wait on projection_lock"
                );
            }
        }
        if let Some(ref event) = slow_hold {
            tracing::warn!(
                holder = event.holder,
                hold_us = event.hold_us,
                "slow projection_lock hold"
            );
        }
        if let Ok(mut state) = self.slow_events.lock() {
            if let Some(event) = slow_wait {
                state.last_slow_wait = Some(event);
            }
            if let Some(event) = slow_hold {
                state.last_slow_hold = Some(event);
            }
        }
    }

    pub(crate) fn snapshot(&self) -> InputFenceDiagnosticsSnapshot {
        let mut terminal_input = TimingSummary::default();
        let mut holders = Vec::with_capacity(FenceHolder::COUNT);
        for holder in FenceHolder::ALL {
            let summary = self.holders[holder as usize].snapshot();
            if holder.is_terminal_input() {
                terminal_input.merge(&summary);
            }
            holders.push(HolderTimingSnapshot {
                holder: holder.label(),
                summary,
            });
        }
        let (last_slow_wait, last_slow_hold) = self
            .slow_events
            .lock()
            .map(|s| (s.last_slow_wait.clone(), s.last_slow_hold.clone()))
            .unwrap_or((None, None));
        InputFenceDiagnosticsSnapshot {
            uptime_ms: duration_to_u64_ms(self.started_at.elapsed()),
            slow_threshold_us: SLOW_THRESHOLD_US,
            terminal_input,
            holders,
            last_slow_wait,
            last_slow_hold,
        }
    }
}

/// RAII guard for `AppState::projection_lock` that records lock wait and hold
/// timings without altering lock ordering or nesting additional locks.
#[must_use = "dropping the projection fence guard releases projection_lock immediately"]
pub(crate) struct ProjectionFenceGuard<'a> {
    guard: Option<MutexGuard<'a, ()>>,
    metrics: &'a InputFenceMetrics,
    holder: FenceHolder,
    acquired_at: Instant,
    pending_slow_wait: Option<SlowWaitEvent>,
}

impl Drop for ProjectionFenceGuard<'_> {
    fn drop(&mut self) {
        let hold_us = duration_to_u64_us(self.acquired_at.elapsed());
        self.metrics.holders[self.holder as usize].record_hold(hold_us);
        // Publish ourselves as the last holder while `projection_lock` is still
        // held so the next waiter observes exact causal attribution on acquire.
        self.metrics
            .last_holder_id
            .store(self.holder as usize, Ordering::Relaxed);
        self.metrics
            .last_holder_hold_us
            .store(hold_us, Ordering::Relaxed);
        // Release `projection_lock` before taking the cold `slow_events` mutex
        // or emitting tracing logs so no extra lock nests under the fence.
        drop(self.guard.take());

        let slow_hold = (hold_us >= SLOW_THRESHOLD_US).then(|| SlowHoldEvent {
            holder: self.holder.label(),
            hold_us,
            uptime_ms: duration_to_u64_ms(self.metrics.started_at.elapsed()),
        });
        let slow_wait = self.pending_slow_wait.take();
        if slow_wait.is_some() || slow_hold.is_some() {
            self.metrics
                .record_slow_events(self.holder, slow_wait, slow_hold);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    #[test]
    fn bucket_boundaries_classify_microseconds_accurately() {
        assert_eq!(bucket_index(0), 0);
        assert_eq!(bucket_index(999), 0);
        assert_eq!(bucket_index(1_000), 1);
        assert_eq!(bucket_index(4_999), 1);
        assert_eq!(bucket_index(5_000), 2);
        assert_eq!(bucket_index(19_999), 2);
        assert_eq!(bucket_index(20_000), 3);
        assert_eq!(bucket_index(49_999), 3);
        assert_eq!(bucket_index(50_000), 4);
        assert_eq!(bucket_index(199_999), 4);
        assert_eq!(bucket_index(200_000), 5);
        assert_eq!(bucket_index(u64::MAX), 5);
    }

    #[test]
    fn terminal_input_summary_aggregates_prepare_and_bookkeeping_only() {
        let metrics = InputFenceMetrics::new();
        let mutex = Mutex::new(());

        drop(
            metrics
                .lock(&mutex, FenceHolder::TerminalInputPrepare)
                .unwrap(),
        );
        drop(
            metrics
                .lock(&mutex, FenceHolder::TerminalInputBookkeeping)
                .unwrap(),
        );
        drop(
            metrics
                .lock(&mutex, FenceHolder::ProjectionSnapshot)
                .unwrap(),
        );
        drop(
            metrics
                .try_lock(&mutex, FenceHolder::ProjectionBranchPublish)
                .unwrap(),
        );

        let snap = metrics.snapshot();
        assert_eq!(snap.terminal_input.acquisitions, 2);
        assert_eq!(snap.holders.len(), FenceHolder::COUNT);

        let prep = snap
            .holders
            .iter()
            .find(|h| h.holder == "terminal_input_prepare")
            .unwrap();
        let book = snap
            .holders
            .iter()
            .find(|h| h.holder == "terminal_input_bookkeeping")
            .unwrap();
        let proj = snap
            .holders
            .iter()
            .find(|h| h.holder == "projection_snapshot")
            .unwrap();
        let branch = snap
            .holders
            .iter()
            .find(|h| h.holder == "projection_branch_publish")
            .unwrap();
        assert_eq!(prep.summary.acquisitions, 1);
        assert_eq!(book.summary.acquisitions, 1);
        assert_eq!(proj.summary.acquisitions, 1);
        assert_eq!(branch.summary.acquisitions, 1);
        assert_eq!(
            snap.terminal_input.max_hold_us,
            prep.summary.max_hold_us.max(book.summary.max_hold_us)
        );
    }

    #[test]
    fn slow_hold_attributes_terminal_input_wait_to_exact_prior_holder() {
        let metrics = Arc::new(InputFenceMetrics::new());
        let mutex = Arc::new(Mutex::new(()));
        let entered = Arc::new(Barrier::new(2));

        let m_hold = metrics.clone();
        let lock_hold = mutex.clone();
        let b_hold = entered.clone();
        let holder_thread = std::thread::spawn(move || {
            let _guard = m_hold
                .lock(&lock_hold, FenceHolder::ProjectionSnapshot)
                .unwrap();
            b_hold.wait();
            std::thread::sleep(Duration::from_millis(90));
        });

        entered.wait();
        let _input_guard = metrics
            .lock(&mutex, FenceHolder::TerminalInputPrepare)
            .unwrap();
        drop(_input_guard);
        holder_thread.join().unwrap();

        let snap = metrics.snapshot();
        assert!(
            snap.terminal_input.max_wait_us >= SLOW_THRESHOLD_US,
            "expected slow wait >= {SLOW_THRESHOLD_US} us, got {}",
            snap.terminal_input.max_wait_us
        );
        assert_eq!(snap.terminal_input.slow_wait_events, 1);

        let last_wait = snap
            .last_slow_wait
            .expect("slow wait event must be recorded");
        assert_eq!(last_wait.holder, "terminal_input_prepare");
        assert!(last_wait.wait_us >= SLOW_THRESHOLD_US);
        assert_eq!(last_wait.prior_holder, Some("projection_snapshot"));
        assert!(
            last_wait.prior_hold_us.unwrap_or(0) >= SLOW_THRESHOLD_US,
            "prior hold must record the slow holder duration"
        );

        let last_hold = snap
            .last_slow_hold
            .expect("slow hold event must be recorded");
        assert_eq!(last_hold.holder, "projection_snapshot");
        assert!(last_hold.hold_us >= SLOW_THRESHOLD_US);
    }

    #[test]
    fn serialized_snapshot_uses_allowlisted_numeric_and_static_label_fields_only() {
        let metrics = Arc::new(InputFenceMetrics::new());
        let mutex = Arc::new(Mutex::new(()));
        let entered = Arc::new(Barrier::new(2));

        let m_hold = metrics.clone();
        let lock_hold = mutex.clone();
        let b_hold = entered.clone();
        let holder_thread = std::thread::spawn(move || {
            let _guard = m_hold
                .lock(&lock_hold, FenceHolder::ProjectionSnapshot)
                .unwrap();
            b_hold.wait();
            std::thread::sleep(Duration::from_millis(90));
        });
        entered.wait();
        drop(
            metrics
                .lock(&mutex, FenceHolder::TerminalInputPrepare)
                .unwrap(),
        );
        holder_thread.join().unwrap();

        let value = serde_json::to_value(metrics.snapshot()).unwrap();
        let obj = value.as_object().unwrap();
        let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "holders",
                "lastSlowHold",
                "lastSlowWait",
                "slowThresholdUs",
                "terminalInput",
                "uptimeMs",
            ]
        );
        assert!(obj["lastSlowWait"].is_object());
        assert!(obj["lastSlowHold"].is_object());

        let allowed_labels: Vec<&'static str> =
            FenceHolder::ALL.iter().map(|h| h.label()).collect();
        fn assert_allowlisted_values(val: &serde_json::Value, allowed_labels: &[&str]) {
            match val {
                serde_json::Value::Null | serde_json::Value::Number(_) => {}
                serde_json::Value::String(s) => assert!(
                    allowed_labels.contains(&s.as_str()),
                    "unexpected non-allowlisted string in input-fence snapshot: {s:?}"
                ),
                serde_json::Value::Array(items) => {
                    for item in items {
                        assert_allowlisted_values(item, allowed_labels);
                    }
                }
                serde_json::Value::Object(map) => {
                    for v in map.values() {
                        assert_allowlisted_values(v, allowed_labels);
                    }
                }
                serde_json::Value::Bool(b) => {
                    panic!("unexpected boolean in input-fence snapshot: {b}");
                }
            }
        }
        assert_allowlisted_values(&value, &allowed_labels);
    }
}
