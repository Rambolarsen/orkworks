//! Join the bridge's current, borrowed observation to the independently
//! supplied run and approval. No lookup, launch, or grant is made here.
use super::*;
pub(super) use crate::runtime::session_runtime::ReportRevoker;
pub(super) use crate::session_application::research_bridge::start::ReportObservation;
use crate::session_application::research_bridge::start::{Observation, Stage};
use crate::taskmaster::hierarchy_storage::connection::research::VerifiedAssignment;

#[derive(Clone, Copy)]
pub(super) enum Startup<'a> {
    Bridge(&'a Observation<'a>),
    // Pure decision tests have no retained-input session.
    #[cfg(test)]
    Simulated(Step),
    #[cfg(test)]
    SimulatedReport,
}

impl<'a> Event<'a> {
    pub(super) fn with_observation(mut self, observation: &'a Observation<'a>) -> Self {
        self.startup = Some(Startup::Bridge(observation));
        self
    }
}

impl ResearchRun {
    // Only a checked, successful start can attach the close-only handle.
    // A stale UI request must leave the original child untouched.
    pub(super) fn update_report_owner(&mut self, event: Event<'_>, next: &RunState) {
        if let (Action::Launch(_, Step::Running(_)), Some(Startup::Bridge(start))) =
            (event.action, event.startup)
        {
            self.report_revoker = start.report_revoker();
        }
        if next.closed() || next.workspace_lost || matches!(next.launch, Launch::Ended(_)) {
            if let Some(owner) = self.report_revoker.take() {
                owner.close();
            }
        }
    }

    pub(super) fn check_observation(
        &self,
        event: Event<'_>,
        report: Option<&mut ReportObservation<'_>>,
    ) -> Result<(), Refusal> {
        if let Some(observed) = report {
            let (Evidence::Child(child, _), Action::Publish(_), None) =
                (event.evidence, event.action, event.startup)
            else {
                return Err(Refusal::Unauthorized);
            };
            let owner = self.report_revoker.as_ref().ok_or(Refusal::Unauthorized)?;
            let source = observed.source(owner).ok_or(Refusal::Unauthorized)?;
            let (assignment, generation, _) = source.into_parts();
            return (self.state.original_child(assignment, generation) == Some(child))
                .then_some(())
                .ok_or(Refusal::Unauthorized);
        }
        match (event.action, event.startup) {
            #[cfg(test)]
            (Action::Publish(_), Some(Startup::SimulatedReport)) => {}
            (Action::Publish(_), _) => return Err(Refusal::Unauthorized),
            (Action::Launch(_, step @ (Step::Spawn(_) | Step::Running(_))), Some(startup)) => {
                let expected = match startup {
                    Startup::Bridge(observed) => {
                        let (stage, assignment, generation) = observed.parts();
                        let child = self
                            .state
                            .original_child(assignment, generation)
                            .ok_or(Refusal::Unauthorized)?;
                        match stage {
                            Stage::Delivered => Step::Spawn(child),
                            Stage::Started => Step::Running(child),
                        }
                    }
                    #[cfg(test)]
                    Startup::Simulated(observed) => observed,
                    #[cfg(test)]
                    Startup::SimulatedReport => return Err(Refusal::Unauthorized),
                };
                if step != expected {
                    return Err(Refusal::Unauthorized);
                }
            }
            (Action::Launch(_, Step::Spawn(_) | Step::Running(_)), None) | (_, Some(_)) => {
                return Err(Refusal::Unauthorized)
            }
            (_, None) => {}
        }
        Ok(())
    }
}

impl RunState {
    fn original_child(&self, verified: &VerifiedAssignment, generation: &str) -> Option<Child> {
        let key = &verified.startup;
        let binding = self.binding;
        let approval = self.approval?.request;
        if binding.run != Id(key.run)
            || binding.workspace != Id(key.workspace)
            || binding.sidecar != Id(key.sidecar)
            || binding.repository != Id(key.repository)
            || binding.source_tree != Id(key.source_tree)
            || binding.parent
                != (Runtime {
                    session: Id(key.parent),
                    generation: Id(key.parent_generation),
                })
            || binding.plan
                != (Plan {
                    definition: Id(key.definition),
                    revision: key.revision,
                    input: Id(key.input),
                    configuration: Id(key.configuration),
                    task: Id(key.task),
                    destination: Id(key.destination),
                })
            || approval.context != Id(key.context)
            || approval.target != Target::Approve(Id(key.approval))
        {
            return None;
        }
        let mut bytes = [0; 32];
        hex::decode_to_slice(generation, &mut bytes).ok()?;
        Some(Child {
            assignment: Assignment {
                attempt: Attempt {
                    reservation: Id(key.reservation),
                    child_session: Id(key.child),
                    frozen_task: key.frozen_task,
                },
                allocation: Id(key.allocation),
                attachment: Id(key.attachment),
            },
            generation: Id(bytes),
        })
    }
}
