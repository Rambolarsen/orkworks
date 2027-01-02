//! Supplied observations for the one-file save. A member represents the
//! owner's verified original proof at a specific retained view. This model
//! cannot authenticate an owner, read either store or prove physical coverage.
use super::*;
use std::sync::Arc;

pub(super) mod proof;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Pair {
    pub hierarchy_epoch: Id,
    pub ordinary_epoch: uuid::Uuid,
    pub revision: u64,
    pub header: Id,
    pub generation: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Permit {
    pub sidecar: Id,
    pub sequence: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Capture {
    pub before: Pair,
    // Commitment to the complete read set, including required absences.
    pub reads: Id,
    pub permit: Permit,
}

#[derive(PartialEq, Eq)]
pub(super) struct Original {
    pub scope: ChallengeScope,
    pub review: Review,
    pub versions: Versions,
    pub assignment: Assignment,
    pub creation: Id,
}

// Independent expectation derived before the permit cutoff. The two effect
// commitments include all changes on their side, not just the selected rows.
pub(super) struct Expected {
    pub source: Original,
    pub capture: Capture,
    pub commit: Id,
    pub ordinary: Id,
    pub hierarchy: Id,
}

pub(super) struct Member<T> {
    pub at: Pair,
    pub retained_at: Pair,
    pub effect: Id,
    pub body: T,
}

pub(super) struct Lineage {
    pub child: Id,
    pub creation: Id,
    pub attachment: Id,
}

#[derive(PartialEq, Eq)]
pub(super) enum Profile {
    OneFile,
    Retained,
}

pub(super) struct Authorization {
    pub profile: Profile,
    pub permit: Permit,
    pub source: Original,
}

#[derive(Clone, Copy)]
pub(super) enum OwnerOutcome<'a> {
    Committed {
        capture: Capture,
        at: Pair,
    },
    RolledBack {
        source: &'a Original,
        capture: Capture,
        restored_reads: Id,
    },
    Unknown,
}

#[derive(Clone, Copy)]
pub(super) struct Observation<'a> {
    pub owner: OwnerOutcome<'a>,
    pub current: Pair,
    pub ordinary: &'a [Member<Lineage>],
    pub hierarchy: &'a [Member<Authorization>],
}

// Scope of one fresh authorized read supplied by the current owner. A
// reopened store may have a new sidecar and lease. Neither an old launch
// grant nor a disposition supplies this evidence.
pub(super) struct Lookup {
    pub workspace: Id,
    pub run: Id,
    pub assignment: Assignment,
    pub current: Pair,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Disposition {
    Prepared(Pair),
    RolledBack,
    Unavailable,
}

impl Pair {
    // The owner proves membership at the later view. Counter order alone
    // cannot establish that a member survived in both stores.
    fn can_follow(self, at: Self) -> bool {
        self.hierarchy_epoch == at.hierarchy_epoch
            && self.ordinary_epoch == at.ordinary_epoch
            && self.generation >= at.generation
            && self.revision >= at.revision
            && (self.revision == at.revision) == (self.header == at.header)
    }
}

impl<T> Member<T> {
    fn matches(&self, at: Pair, current: Pair, effect: Id) -> bool {
        self.at == at && self.retained_at == current && self.effect == effect
    }
}

impl Expected {
    fn successor(&self) -> Result<Pair, Refusal> {
        let before = self.capture.before;
        let permit = self.capture.permit;
        let scope = &self.source.scope;
        let attempt = self.source.assignment.attempt;
        if permit.sidecar != scope.binding.sidecar
            || permit.sequence == 0
            || before.generation < 0
            || before.header == self.commit
            || !matches!(self.source.review.target, Target::Approve(_))
            || self.source.review.input != scope.binding.plan.input
            || scope.report.reservation != attempt.reservation
            || attempt.child_session == scope.binding.parent.session
        {
            return Err(Refusal::Stale);
        }
        Ok(Pair {
            revision: before.revision.checked_add(1).ok_or(Refusal::Exhausted)?,
            header: self.commit,
            generation: before.generation.checked_add(1).ok_or(Refusal::Exhausted)?,
            ..before
        })
    }

    // Pure comparison on a freshly authorized owner's supplied view. The
    // original C is a historical result, never a startup handoff.
    pub(super) fn resolve(
        &self,
        read: Lookup,
        observed: Observation<'_>,
        proof: Option<proof::Proof<'_>>,
    ) -> Disposition {
        let binding = &self.source.scope.binding;
        if read.workspace != binding.workspace
            || read.run != binding.run
            || read.assignment != self.source.assignment
            || read.current != observed.current
        {
            return Disposition::Unavailable;
        }
        match (self.compare(observed), proof) {
            (Disposition::Prepared(at), Some(bytes))
                if bytes.retained_at == read.current && bytes.verify(self, at).is_ok() =>
            {
                Disposition::Prepared(at)
            }
            (Disposition::RolledBack, None) => Disposition::RolledBack,
            _ => Disposition::Unavailable,
        }
    }

    fn compare(&self, observed: Observation<'_>) -> Disposition {
        let Ok(commit) = self.successor() else {
            return Disposition::Unavailable;
        };
        match (observed.owner, observed.ordinary, observed.hierarchy) {
            (
                OwnerOutcome::RolledBack {
                    source,
                    capture,
                    restored_reads,
                },
                [],
                [],
            ) if source == &self.source
                && capture == self.capture
                && observed.current == capture.before
                && restored_reads == capture.reads =>
            {
                Disposition::RolledBack
            }
            (OwnerOutcome::Committed { capture, at }, [lineage], [authorization])
                if capture == self.capture
                    && at == commit
                    && observed.current.can_follow(at)
                    && observed.current.header != capture.before.header
                    && lineage.matches(at, observed.current, self.ordinary)
                    && authorization.matches(at, observed.current, self.hierarchy)
                    && lineage.body.child == self.source.assignment.attempt.child_session
                    && lineage.body.attachment == self.source.assignment.attachment
                    && lineage.body.creation == self.source.creation
                    && authorization.body.profile == Profile::OneFile
                    && authorization.body.permit == capture.permit
                    && authorization.body.source == self.source =>
            {
                Disposition::Prepared(at)
            }
            _ => Disposition::Unavailable,
        }
    }
}

// Two owner projections published for the original commit. These are
// supplied by the live worker separately from the durable proof.
pub(super) struct Publication {
    pub at: Pair,
    pub ordinary: Id,
    pub hierarchy: Id,
}

// These capabilities are deliberately not Clone. A dropped worker or
// reply leaves the slot fenced. Only a live worker has the other reference
// to the allocation held by this particular trial.
pub(super) struct Worker(Arc<Expected>);
pub(super) struct Handoff(Arc<Expected>);

pub(super) struct Pending {
    request: Arc<Expected>,
    next: RunState,
    decision: Decision,
}

impl Worker {
    pub(super) fn publish(
        self,
        observed: Observation<'_>,
        published: Publication,
    ) -> Result<Handoff, Refusal> {
        if published.at != observed.current
            || self.0.ordinary != published.ordinary
            || self.0.hierarchy != published.hierarchy
            || self.0.compare(observed) != Disposition::Prepared(published.at)
        {
            return Err(Refusal::Stale);
        }
        Ok(Handoff(self.0))
    }
}

impl Trial {
    // Stage exactly once before consuming the supplied permit. Neither the
    // task version nor its event becomes visible while the worker settles.
    pub(super) fn begin_preparation(
        &mut self,
        current: &Binding,
        grant: Evidence<'_>,
        expected: Expected,
    ) -> Result<Worker, Refusal> {
        if !self.observe_binding(current) {
            return Err(Refusal::Stale);
        }
        let Source::Unprepared {
            digest,
            startup,
            group,
        } = &self.source
        else {
            return Err(Refusal::OutOfOrder);
        };
        let state = &self.run.state;
        let source = &expected.source;
        let scope = &source.scope;
        if scope.binding != *current
            || scope.parent_attachment != self.parent_attachment
            || scope.report != self.report_scope
            || scope.digest != *digest
            || scope.startup != *startup
            || scope.group != *group
            || state.approval.map(|a| a.request) != Some(source.review)
            || state.versions != source.versions
        {
            return Err(Refusal::Stale);
        }
        expected.successor()?;
        let assignment = source.assignment;
        let action = Action::Launch(assignment.attempt, Step::Prepare(assignment));
        let (next, decision) = self.run.staged(grant, action)?;
        let request = Arc::new(expected);
        self.source = Source::Preparing(Box::new(Pending {
            request: request.clone(),
            next,
            decision,
        }));
        Ok(Worker(request))
    }

    pub(super) fn prepare(
        &mut self,
        current: &Binding,
        grant: Evidence<'_>,
        reply: Handoff,
    ) -> Result<Decision, Refusal> {
        if !self.observe_binding(current) {
            return Err(Refusal::Stale);
        }
        // A foreign caller cannot consume the original's pending handoff.
        if !matches!(&self.source, Source::Preparing(p) if Arc::ptr_eq(&p.request, &reply.0)) {
            return Err(Refusal::Unauthorized);
        }
        let Source::Preparing(pending) = std::mem::replace(&mut self.source, Source::Closed) else {
            return Err(Refusal::OutOfOrder);
        };
        let state = &self.run.state;
        let Evidence::Grant { approved, approval } = grant else {
            return Err(Refusal::Unauthorized);
        };
        if approved != current
            || !state.has_grant(approval)
            || state.versions != reply.0.source.versions
        {
            return Err(Refusal::Unauthorized);
        }
        self.source = Source::Waiting(reply.0.source.scope.digest);
        self.install(pending.next);
        Ok(pending.decision)
    }
}
