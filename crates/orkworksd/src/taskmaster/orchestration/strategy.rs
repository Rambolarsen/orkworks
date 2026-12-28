//! Offline ADR 0163 proposals only. Build IDs include harness identity.
//! Callers supply verified evidence for the effective plan configuration.
//! No selection is a grant or an input to the ordinary trial launcher.
use super::{Binding, Id};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Route {
    Ordinary,
    Native(Id),
}

#[derive(Clone, Copy)]
pub(super) struct Qualification {
    pub evidence: Id,
    pub configuration: Id,
    pub build: Id,
    pub approval: bool,
    pub identity: bool,
    pub isolation: bool,
    pub limits: bool,
    pub cancellation: bool,
    pub delivery: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Research {
    pub parent_build: Id,
    pub requested_build: Id,
    pub tasks: u32,
    pub read_only: bool,
    pub independent_resume: bool,
    pub separate_worktree: bool,
    pub independent_review: bool,
    pub ordinary_trial: bool,
}

pub(super) struct Selection<'a> {
    binding: &'a Binding,
    research: Research,
    route: Route,
}

impl<'a> Selection<'a> {
    pub(super) fn route(&self) -> &Route {
        &self.route
    }

    pub(super) fn propose(
        binding: &'a Binding,
        research: Research,
        qualification: Option<Qualification>,
    ) -> Self {
        let route = match qualification {
            Some(q)
                if research.tasks == 1
                    && research.read_only
                    && !research.independent_resume
                    && !research.separate_worktree
                    && !research.independent_review
                    && !research.ordinary_trial
                    && research.parent_build == research.requested_build
                    && q.build == research.parent_build
                    && q.configuration == binding.plan.configuration
                    && q.approval
                    && q.identity
                    && q.isolation
                    && q.limits
                    && q.cancellation
                    && q.delivery =>
            {
                Route::Native(q.evidence)
            }
            _ => Route::Ordinary,
        };
        Self {
            binding,
            research,
            route,
        }
    }

    /// Compare with freshly supplied facts. Ordinary admission checks and
    /// approval are separate, even when the selection is still current.
    pub(super) fn is_current(
        &self,
        current: &Binding,
        research: Research,
        qualification: Option<Qualification>,
    ) -> bool {
        self.binding == current
            && self.research == research
            && (self.route == Route::Ordinary
                || self.route == Selection::propose(current, research, qualification).route)
    }
}
