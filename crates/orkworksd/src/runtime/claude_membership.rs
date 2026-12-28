//! Shared by the ordered fixture and the live comparison. Task IDs and
//! agent IDs are different namespaces. A task snapshot replaces, never adds.
use std::collections::HashSet;

#[cfg_attr(
    not(any(test, all(target_os = "macos", target_arch = "aarch64"))),
    allow(dead_code)
)]
#[derive(Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Candidate {
    Working,
    Idle,
    NeedsYou,
}

pub(super) const MAX_JOBS: usize = 256;

#[derive(Default)]
pub(super) struct Membership {
    agents: HashSet<String>,
    finished: HashSet<String>,
    pub(super) tasks: Option<bool>,
}

impl Membership {
    pub(super) fn start(&mut self, id: String) -> bool {
        if self.finished.contains(&id)
            || (self.agents.len() + self.finished.len() >= MAX_JOBS && !self.agents.contains(&id))
        {
            return false;
        }
        self.agents.insert(id);
        true
    }

    pub(super) fn finished(&self, id: &str) -> bool {
        self.finished.contains(id)
    }

    pub(super) fn stop(&mut self, id: String, tasks: Option<bool>) {
        if self.agents.remove(&id) {
            self.finished.insert(id);
            self.tasks = tasks;
        } else if self.agents.len() + self.finished.len() < MAX_JOBS {
            // Delivery can be reversed. Remember the completion without
            // trusting its snapshot to replace a newer parent observation.
            self.finished.insert(id);
        }
    }

    pub(super) fn active(&self) -> bool {
        !self.agents.is_empty() || self.tasks == Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_early_completion_fences_a_late_start_without_replacing_parent_evidence() {
        let mut jobs = Membership::default();
        jobs.tasks = Some(true);
        jobs.stop("late".into(), Some(false));
        assert!(jobs.active());
        assert!(!jobs.start("late".into()));
        jobs.tasks = Some(false);
        assert!(!jobs.active());
        for i in 0..MAX_JOBS {
            jobs.stop(i.to_string(), None);
        }
        assert_eq!(jobs.finished.len(), MAX_JOBS);
        assert!(!jobs.start("overflow".into()));
    }
}
