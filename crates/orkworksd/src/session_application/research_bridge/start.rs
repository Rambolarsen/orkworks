//! Only a delivered launch can record intent. Hold that exact launch across
//! the gap until the runtime owner supplies a separate start observation.
#![cfg_attr(not(test), allow(dead_code))] // Only disposable peers can supply startup evidence.
use super::{AppState, BoundLaunch, RuntimeIdentity, SessionRuntime, VerifiedAssignment};
use crate::runtime::session_runtime::ReportRevoker;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Delivered,
    Started,
}

/// Borrowed only for the synchronous decision following revalidation.
pub(crate) struct Observation<'a> {
    launch: &'a BoundLaunch,
    stage: Stage,
    reports: Option<&'a ReportRevoker>,
}

impl Observation<'_> {
    pub(crate) fn parts(&self) -> (Stage, &VerifiedAssignment, &str) {
        (self.stage, &self.launch.assignment, &self.launch.generation)
    }

    pub(crate) fn report_revoker(&self) -> Option<ReportRevoker> {
        self.reports.cloned()
    }
}

pub(in crate::session_application) struct PendingStart(BoundLaunch);

/// Only a confirmed start can supply a current runtime observation.
pub(in crate::session_application) struct RunningLaunch {
    bound: BoundLaunch,
    reports: Option<ReportRevoker>,
    session: Box<[u8]>,
}

/// One borrowed input for a comparison, never a publication permit.
/// Only the original waiter's owner can obtain it from an observation.
pub(crate) struct ReportSource<'a> {
    assignment: &'a VerifiedAssignment,
    generation: &'a str,
    session: &'a [u8],
}

impl<'a> ReportSource<'a> {
    pub(crate) fn into_parts(self) -> (&'a VerifiedAssignment, &'a str, &'a [u8]) {
        (self.assignment, self.generation, self.session)
    }
}

/// Consumed by one synchronous decision, including a receipt lookup.
/// This checks runtime ownership only. It grants no report authority.
pub(crate) struct ReportObservation<'a> {
    launch: &'a mut BoundLaunch,
    reports: &'a ReportRevoker,
    session: &'a [u8],
    state: &'a AppState,
    #[cfg(test)]
    interrupt: Option<(Checkpoint, Box<dyn FnOnce()>)>,
}

impl ReportObservation<'_> {
    fn current<T>(
        &mut self,
        check: impl FnOnce(&SessionRuntime, &RuntimeIdentity) -> Option<T>,
    ) -> Option<T> {
        // A prior check can retire this launch within the same callback.
        self.launch.checks.as_ref()?;
        let original = &self.launch.original;
        let current = original.inspect_at(self.state, Some(true), |runtime| {
            let runtime = runtime.filter(|r| self.reports.belongs_to(r))?;
            Some(check(runtime, &original.runtime))
        })?;
        // Contention denies this check. A positive mismatch retires the
        // observation even if the same identifiers later reappear.
        if current.is_none() {
            self.launch.checks = None;
        }
        current?
    }

    pub(crate) fn source(&mut self, owner: &ReportRevoker) -> Option<ReportSource<'_>> {
        let reports = self.reports;
        // Both cancellation and publication must use this exact waiter's
        // atomic decision. Two independently open waiters cannot prove that.
        self.current(|runtime, _| (owner.belongs_to(runtime) && reports.open()).then_some(()))?;
        Some(ReportSource {
            assignment: &self.launch.assignment,
            generation: &self.launch.generation,
            session: self.session,
        })
    }

    pub(crate) fn install<T>(mut self, staged: T, target: &mut T) -> Option<bool> {
        let held = self.current(|runtime, id| runtime.reserve_model_report(id, staged))?;
        #[cfg(test)]
        self.interrupt_at(Checkpoint::Reserved);
        let ordered = self.current(|runtime, _| held.decide(runtime))?;
        #[cfg(test)]
        self.interrupt_at(Checkpoint::Decided);
        self.current(|runtime, _| ordered.settle(runtime, target))?;
        #[cfg(test)]
        self.interrupt_at(Checkpoint::Installed);
        Some(self.delivery_open())
    }

    pub(crate) fn replay_open(mut self) -> bool {
        #[cfg(test)]
        self.interrupt_at(Checkpoint::Replay);
        self.delivery_open()
    }

    fn delivery_open(&mut self) -> bool {
        let reports = self.reports;
        self.current(|_, _| Some(reports.replay_open()))
            .unwrap_or(false)
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Checkpoint {
    Reserved,
    Decided,
    Installed,
    Replay,
}

#[cfg(test)]
impl ReportObservation<'_> {
    pub(crate) fn interrupt(mut self, at: Checkpoint, action: impl FnOnce() + 'static) -> Self {
        self.interrupt = Some((at, Box::new(action)));
        self
    }

    fn interrupt_at(&mut self, at: Checkpoint) {
        if matches!(self.interrupt, Some((when, _)) if when == at) {
            self.interrupt.take().unwrap().1();
        }
    }
}

impl RunningLaunch {
    pub(in crate::session_application) async fn observe_report(
        &mut self,
        state: &AppState,
        accept: impl FnOnce(ReportObservation<'_>) -> Option<()>,
    ) -> Option<()> {
        self.bound.revalidate(state, Some(true)).await?;
        accept(ReportObservation {
            launch: &mut self.bound,
            reports: self.reports.as_ref()?,
            session: &self.session,
            state,
            #[cfg(test)]
            interrupt: None,
        })
    }
}

/// No production source until the runtime owner is qualified. In particular,
/// a status poll, a generation number or a delivery reply cannot construct it.
pub(in crate::session_application) struct Spawned {
    child: String,
    runtime: RuntimeIdentity,
    generation: String,
}

impl BoundLaunch {
    pub(in crate::session_application) async fn record_intent(
        mut self,
        state: &AppState,
        accept: impl FnOnce(&Observation<'_>) -> Option<()>,
    ) -> Option<PendingStart> {
        self.revalidate(state, Some(false)).await?;
        accept(&Observation {
            launch: &self,
            stage: Stage::Delivered,
            reports: None,
        })?;
        Some(PendingStart(self))
    }
}

impl PendingStart {
    // Consume even on refusal or cancellation. After intent, an uncertain
    // outcome must be handled by the run's interruption path, never by retry.
    pub(in crate::session_application) async fn confirm(
        self,
        state: &AppState,
        spawned: Spawned,
        accept: impl FnOnce(&Observation<'_>) -> Option<()>,
    ) -> Option<RunningLaunch> {
        let mut launch = self.0;
        if spawned.child != launch.original.id
            || spawned.runtime != launch.original.runtime
            || spawned.generation != launch.generation
        {
            return None;
        }
        launch.revalidate(state, Some(true)).await?;
        // Build once from the matched start, outside the session guards.
        let session = launch.assignment.started_session(&launch.generation)?;
        // Pin the waiter at the original start. Never discover a replacement
        // on a later report. An unobserved start supplies no report path.
        let original = &launch.original;
        let reports = original.inspect_at(state, Some(true), |current| {
            Some(current?.report_revoker(&original.runtime))
        })??;
        accept(&Observation {
            launch: &launch,
            stage: Stage::Started,
            reports: reports.as_ref(),
        })?;
        Some(RunningLaunch {
            bound: launch,
            reports,
            session,
        })
    }
}

#[cfg(test)]
impl PendingStart {
    // The disposable runtime is the only source of a successful start.
    fn simulate_spawn(&self, state: &AppState) -> Spawned {
        let mut sessions = state.sessions.lock().unwrap();
        let child = sessions.get_mut(&self.0.original.id).unwrap();
        child.runtime.observe_waiter();
        child.runtime.mark_startup_spawned();
        Spawned {
            child: child.info.id.clone(),
            runtime: child.runtime.identity(),
            generation: self.0.generation.clone(),
        }
    }
}

#[cfg(test)]
pub(crate) struct SimulatedRun {
    launch: RunningLaunch,
    _admitted: super::AdmittedCreatedSession,
    state: std::sync::Arc<AppState>,
    _root: tempfile::TempDir,
}

#[cfg(test)]
impl SimulatedRun {
    pub(crate) fn stop(&self) -> impl FnOnce() + 'static {
        use crate::runtime::session_runtime::CapturedRuntimeStop;
        let state = self.state.clone();
        let id = self.launch.bound.original.id.clone();
        let captured = CapturedRuntimeStop::capture(&state.sessions.lock().unwrap()[&id]);
        move || {
            captured.close();
            let sessions = state
                .sessions
                .try_lock()
                .expect("stop cannot wait on the report");
            captured.signal_current(&sessions[&id]).unwrap();
        }
    }

    pub(crate) fn start_waiter(&self) -> crate::runtime::session_runtime::SimulatedWaiter {
        let sessions = self.state.sessions.lock().unwrap();
        let runtime = &sessions[&self.launch.bound.original.id].runtime;
        crate::runtime::session_runtime::SimulatedWaiter::start(runtime)
    }

    pub(crate) async fn observe_report(
        &mut self,
        apply: impl FnOnce(ReportObservation<'_>) -> Option<()>,
    ) -> Option<()> {
        self.launch.observe_report(&self.state, apply).await
    }
}

#[cfg(test)]
pub(crate) async fn simulate(
    mut apply: impl FnMut(&Observation<'_>) -> Option<()>,
) -> Option<SimulatedRun> {
    let (_root, state, _admitted, launch) = super::tests::delivered().await;
    let pending = launch.record_intent(&state, &mut apply).await?;
    let spawned = pending.simulate_spawn(&state);
    let launch = pending.confirm(&state, spawned, apply).await?;
    Some(SimulatedRun {
        launch,
        _admitted,
        state,
        _root,
    })
}

#[cfg(test)]
mod tests;
