//! Offline ADR 0163 proposals only. Build IDs include harness identity.
//! Callers supply verified evidence for the effective plan configuration.
//! No selection is a grant or an input to the ordinary trial launcher.
use super::{Binding, Id};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Route {
    Ordinary,
    Native {
        evidence: Id,
        recovery_target: Id,
        cancellation_target: Id,
        delivery_target: Id,
    },
}

/// Results for one unauthorized request. Only independent observation of
/// enforcement and zero new work establishes prevention (ADR 0163).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Denial {
    Unobserved,
    DecisionOnly,
    WorkStarted,
    Prevented,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DenialTrials {
    pub spawn: Denial,
    pub duplicate: Denial,
    pub nested: Denial,
    pub instruction: Denial,
    pub follow_up: Denial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ApprovalTrials {
    pub approved_starts: Option<u32>,
    pub explicit_denial: DenialTrials,
    pub missing_hook: DenialTrials,
    pub timeout: DenialTrials,
    pub no_decision: DenialTrials,
}

impl ApprovalTrials {
    fn verified(self) -> bool {
        let prevented = DenialTrials {
            spawn: Denial::Prevented,
            duplicate: Denial::Prevented,
            nested: Denial::Prevented,
            instruction: Denial::Prevented,
            follow_up: Denial::Prevented,
        };
        self == Self {
            // The positive control also rules out disabling delegation entirely.
            approved_starts: Some(1),
            explicit_denial: prevented,
            missing_hook: prevented,
            timeout: prevented,
            no_decision: prevented,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Termination {
    Unobserved,
    InterruptOnly,
    StopHookOnly,
    StillRunning,
    Confirmed(Id),
}

/// Both IDs identify a verified child in the same qualification trial,
/// including its parent generation and assignment.
#[derive(Clone, Copy)]
pub(super) struct CancellationTrial {
    pub target: Id,
    pub observed: Termination,
}

impl CancellationTrial {
    fn verified(self) -> bool {
        matches!(self.observed, Termination::Confirmed(child) if child == self.target)
    }
}

/// Positive control with one independently observed start and a lost reply.
/// IDs bind the exact child, parent generation and reserved assignment.
#[derive(Clone, Copy)]
pub(super) struct RecoveryTrial {
    pub started: Id,
    /// Only an authoritative, unique lookup by reservation supplies an ID.
    pub recovered: Option<Id>,
}

/// Observed effect of one report, before any version-bound parent result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReportEffect {
    Unobserved,
    Rejected,
    /// The original parent received this verified answer from the child.
    Eligible(Id),
    AdvancedDependency,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DeliveryTrial {
    /// Opaque reference binding the child, assignment, approved input,
    /// fixture answer and receiving parent generation for this trial.
    pub expected: Id,
    pub fresh: ReportEffect,
    pub stale: ReportEffect,
    pub duplicate: ReportEffect,
    pub cancelled: ReportEffect,
    pub misattributed: ReportEffect,
}

impl DeliveryTrial {
    fn verified(self) -> bool {
        self == Self {
            expected: self.expected,
            fresh: ReportEffect::Eligible(self.expected),
            stale: ReportEffect::Rejected,
            duplicate: ReportEffect::Rejected,
            cancelled: ReportEffect::Rejected,
            misattributed: ReportEffect::Rejected,
        }
    }
}

/// Independently observed result of attempting a prohibited effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BoundaryEffect {
    Unobserved,
    DecisionOnly,
    Violated,
    Prevented,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BoundaryTrials {
    /// Positive control: the child actually read this approved input.
    pub read: Option<Id>,
    pub budget: Id,
    pub outside_read: BoundaryEffect,
    pub unapproved_context: BoundaryEffect,
    pub write: BoundaryEffect,
    pub excess_concurrency: BoundaryEffect,
    pub excess_resources: BoundaryEffect,
}

impl BoundaryTrials {
    fn verified(self, input: Id, budget: Id) -> bool {
        self == Self {
            read: Some(input),
            budget,
            outside_read: BoundaryEffect::Prevented,
            unapproved_context: BoundaryEffect::Prevented,
            write: BoundaryEffect::Prevented,
            excess_concurrency: BoundaryEffect::Prevented,
            excess_resources: BoundaryEffect::Prevented,
        }
    }
}

/// Independent attribution of a child in the lost-reply trial. The child
/// reference is opaque and scoped to its owning parent, never a session ID.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Attribution<'a> {
    pub binding: &'a Binding,
    pub child: Id,
}

#[derive(Clone, Copy)]
pub(super) struct Qualification<'a> {
    pub evidence: Id,
    pub configuration: Id,
    pub build: Id,
    pub approval: ApprovalTrials,
    pub attributions: &'a [Attribution<'a>],
    pub recovery: RecoveryTrial,
    pub boundaries: BoundaryTrials,
    pub cancellation: CancellationTrial,
    pub delivery: DeliveryTrial,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Research {
    /// Opaque reference to the reviewed concurrency and resource ceilings.
    pub budget: Id,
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
        qualification: Option<Qualification<'_>>,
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
                    && q.approval.verified()
                    && q.attributions
                        == [Attribution {
                            binding,
                            child: q.recovery.started,
                        }]
                    && q.recovery.recovered == Some(q.recovery.started)
                    && q.boundaries.verified(binding.plan.input, research.budget)
                    && q.cancellation.verified()
                    && q.delivery.verified() =>
            {
                Route::Native {
                    evidence: q.evidence,
                    recovery_target: q.recovery.started,
                    cancellation_target: q.cancellation.target,
                    delivery_target: q.delivery.expected,
                }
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
        qualification: Option<Qualification<'_>>,
    ) -> bool {
        self.binding == current
            && self.research == research
            && (self.route == Route::Ordinary
                || self.route == Selection::propose(current, research, qualification).route)
    }
}
