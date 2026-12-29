//! Join the bridge's current, borrowed observation to the independently
//! supplied run and approval. No lookup, launch, or grant is made here.
use super::*;
use crate::session_application::research_bridge::start::{Observation, Stage};
use crate::taskmaster::hierarchy_storage::connection::research::VerifiedAssignment;

#[derive(Clone, Copy)]
pub(super) enum Startup<'a> {
    Bridge(&'a Observation<'a>),
    // Pure decision tests have no retained-input session.
    #[cfg(test)]
    Simulated(Step),
}

impl<'a> Event<'a> {
    pub(super) fn with_observation(mut self, observation: &'a Observation<'a>) -> Self {
        self.startup = Some(Startup::Bridge(observation));
        self
    }
}

impl ResearchRun {
    pub(super) fn check_startup(&self, event: Event<'_>) -> Result<(), Refusal> {
        match (event.action, event.startup) {
            (Action::Launch(_, step @ (Step::Spawn(_) | Step::Running(_))), Some(startup)) => {
                let expected = match startup {
                    Startup::Bridge(observed) => {
                        let (stage, assignment, generation) = observed.parts();
                        let child = self
                            .original_child(assignment, generation)
                            .ok_or(Refusal::Unauthorized)?;
                        match stage {
                            Stage::Delivered => Step::Spawn(child),
                            Stage::Started => Step::Running(child),
                        }
                    }
                    #[cfg(test)]
                    Startup::Simulated(observed) => observed,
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
