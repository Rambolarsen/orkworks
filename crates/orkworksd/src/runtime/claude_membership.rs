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

// Hooks have no execution sequence. These categories describe delivery only.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum JobEvidence {
    Started,
    RepeatedStart,
    MatchedStop,
    UnmatchedStop,
    RepeatedStop,
    UntrackedStop,
    ParentStop,
}

#[derive(Default)]
pub(super) struct Membership {
    agents: HashSet<String>,
    finished: HashSet<String>,
    pub(super) tasks: Option<bool>,
    pub(super) ambiguous_start: bool,
    // Live stops have no upstream sequence. An empty snapshot might be a replay.
    pub(super) uncertain_at_input: Option<u64>,
}

impl Membership {
    pub(super) fn start(&mut self, id: String) -> Option<JobEvidence> {
        if self.agents.contains(&id) {
            return Some(JobEvidence::RepeatedStart);
        }
        if self.finished.contains(&id) || self.agents.len() + self.finished.len() >= MAX_JOBS {
            // A reused ID or an untracked child leaves a gap that a later
            // empty task snapshot cannot repair. Reset with the membership.
            self.ambiguous_start = true;
            return None;
        }
        self.agents.insert(id);
        Some(JobEvidence::Started)
    }

    pub(super) fn finished(&self, id: &str) -> bool {
        self.finished.contains(id)
    }

    pub(super) fn stop(&mut self, id: String, tasks: Option<bool>) -> JobEvidence {
        if self.agents.remove(&id) {
            self.finished.insert(id);
            self.tasks = tasks;
            JobEvidence::MatchedStop
        } else if self.finished(&id) {
            JobEvidence::RepeatedStop
        } else if self.agents.len() + self.finished.len() < MAX_JOBS {
            // Delivery can be reversed. Remember the completion without
            // trusting its snapshot to replace a newer parent observation.
            self.finished.insert(id);
            JobEvidence::UnmatchedStop
        } else {
            JobEvidence::UntrackedStop
        }
    }

    pub(super) fn parent_stop(&mut self, tasks: Option<bool>) -> JobEvidence {
        self.tasks = tasks;
        JobEvidence::ParentStop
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
        assert!(jobs.start("late".into()).is_none());
        jobs.tasks = Some(false);
        assert!(!jobs.active());
        for i in 0..MAX_JOBS {
            jobs.stop(i.to_string(), None);
        }
        assert_eq!(jobs.finished.len(), MAX_JOBS);
        assert!(jobs.start("overflow".into()).is_none());
        assert_eq!(jobs.stop("late".into(), None), JobEvidence::RepeatedStop);
        assert_eq!(
            jobs.stop("overflow".into(), Some(true)),
            JobEvidence::UntrackedStop
        );
        assert_eq!(jobs.finished.len(), MAX_JOBS);
        assert!(!jobs.active());
    }
}
