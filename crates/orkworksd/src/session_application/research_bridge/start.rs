//! Only a delivered launch can record intent. Hold that exact launch across
//! the gap until the runtime owner supplies a separate start observation.
#![cfg_attr(not(test), allow(dead_code))] // Only disposable peers can supply startup evidence.
use super::{AppState, BoundLaunch, RuntimeIdentity, VerifiedAssignment};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Delivered,
    Started,
}

/// Borrowed only for the synchronous decision following revalidation.
pub(crate) struct Observation<'a> {
    launch: &'a BoundLaunch,
    stage: Stage,
}

impl Observation<'_> {
    pub(crate) fn parts(&self) -> (Stage, &VerifiedAssignment, &str) {
        (self.stage, &self.launch.assignment, &self.launch.generation)
    }
}

pub(in crate::session_application) struct PendingStart(BoundLaunch);

/// Only a confirmed start can supply a current runtime observation.
pub(in crate::session_application) struct RunningLaunch(BoundLaunch);

/// Consumed by one synchronous decision, including a receipt lookup.
/// This checks runtime ownership only. It grants no report authority.
pub(crate) struct ReportObservation<'a>(&'a BoundLaunch);

impl<'a> ReportObservation<'a> {
    pub(crate) fn parts(self) -> (&'a VerifiedAssignment, &'a str) {
        (&self.0.assignment, &self.0.generation)
    }
}

impl RunningLaunch {
    pub(in crate::session_application) async fn observe_report(
        &mut self,
        state: &AppState,
        accept: impl FnOnce(ReportObservation<'_>) -> Option<()>,
    ) -> Option<()> {
        self.0.revalidate(state, Some(true)).await?;
        accept(ReportObservation(&self.0))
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
        accept(&Observation {
            launch: &launch,
            stage: Stage::Started,
        })?;
        Some(RunningLaunch(launch))
    }
}

#[cfg(test)]
impl PendingStart {
    // The disposable runtime is the only source of a successful start.
    fn simulate_spawn(&self, state: &AppState) -> Spawned {
        let mut sessions = state.sessions.lock().unwrap();
        let child = sessions.get_mut(&self.0.original.id).unwrap();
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
