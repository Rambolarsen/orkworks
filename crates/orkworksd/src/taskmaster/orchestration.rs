//! Decisions for the first, single-task research attempt. All identities and
//! verified observations are supplied by their owners. The decision model
//! performs no I/O. Only the private qualification trial reads a fixture.
//! Neither component grants authority, persists intent or launches a child.
#![allow(dead_code)] // Deliberately private until the runtime gates are met.

use std::{collections::VecDeque, time::Duration};

mod challenge;
mod events;
mod ordinary;
mod strategy;

#[cfg(test)]
mod tests;

/// Opaque reference to a validated identity or bounded canonical source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Id([u8; 32]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Runtime {
    session: Id,
    generation: Id,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Binding {
    run: Id,
    workspace: Id,
    lease: Id,
    sidecar: Id,
    repository: Id,
    source_tree: Id,
    parent: Runtime,
    initial_input: Id,
    plan: Plan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Plan {
    definition: Id,
    revision: u8,
    input: Id,
    configuration: Id,
    task: Id,
    destination: Id,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Attempt {
    reservation: Id,
    child_session: Id,
    frozen_task: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Assignment {
    attempt: Attempt,
    allocation: Id,
    attachment: Id,
}

/// Proposed at spawn intent. Only a matching running observation confirms it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Child {
    assignment: Assignment,
    generation: Id,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Review {
    context: Id,
    expected_run: u32,
    input: Id,
    target: Target,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Approve(Id),
    Ready { child: Child, expected_task: u32 },
    FinishResearch(Id),
    Cancel(Id),
}

/// Supplied afresh for one decision. Grant carries the original approval
/// reference, never a bearer. A child report cannot attest to a native Stop.
#[derive(Clone, Copy, Debug)]
enum Evidence<'a> {
    Owner,
    // Each mutation carries a fresh monotonic time supplied by the owner.
    Parent(Runtime, Duration),
    Collected(Runtime, Duration, &'a events::Snapshot),
    Main(&'a Binding, Review),
    Grant { approved: &'a Binding, approval: Id },
    // The owner supplies elapsed monotonic time, never a report field.
    Child(Child, Duration),
    CodexStop(Child),
}

#[derive(Clone, Copy)]
struct Event<'a> {
    // Rediscovered at this boundary, independently of the shown or granted binding.
    current: &'a Binding,
    evidence: Evidence<'a>,
    action: Action,
    startup: Option<ordinary::Startup<'a>>,
}

#[derive(Clone, Copy, Debug)]
enum Action {
    AttachParent(Runtime),
    Propose {
        expected_run: u32,
    },
    Ui(Review),
    Reserve {
        expected_run: u32,
        reservation: Id,
        child_session: Id,
        occupied: u32,
    },
    Launch(Attempt, Step),
    Interrupted(Attempt),
    Publish(Report),
    Ready,
    Ended(Child),
    Coordinate(Coordination),
    Synthesize {
        expected_run: u32,
        input: Id,
        head: Id,
        summary: Id,
    },
    ParentLost(Runtime),
    WorkspaceLost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Allocate,
    Allocated(Id),
    Prepare(Assignment),
    Spawn(Child),
    Running(Child),
}

/// The first report only. Request references bind the complete request bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Report {
    child: Child,
    expected_task: u32,
    request: Id,
    head: Id,
    value: Id,
    input: Id,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Coordination {
    child: Child,
    expected_task: u32,
    request: Id,
    outcome: Outcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Completed { head: Id, value: Id },
    Blocked,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Readiness {
    CodexStop(Child),
    Ui(Review),
    Terminal(Child),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Unattached,
    Assessing,
    AwaitingApproval,
    Researching,
    Blocked,
    Paused,
    Synthesizing,
    Complete,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Launch {
    None,
    Reserved,
    Allocating,
    Allocated(Id),
    Prepared(Assignment),
    Spawning(Child),
    AllocationUnknown,
    SpawnUnknown(Child),
    Running(Child),
    Ended(Child),
}

impl Launch {
    fn occupied(self) -> bool {
        !matches!(self, Self::None | Self::Ended(_))
    }

    fn attached_child(self) -> Option<Child> {
        match self {
            Self::Running(child) | Self::Ended(child) => Some(child),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Versions {
    run: u32,
    plan: Option<u32>,
    task: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Decision {
    versions: Versions,
    phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Recorded<T> {
    request: T,
    decision: Decision,
}

impl<T: PartialEq> Recorded<T> {
    fn replay(&self, request: T) -> Result<Decision, Refusal> {
        if self.request != request {
            return Err(Refusal::Conflict);
        }
        Ok(self.decision)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    Stale,
    Unauthorized,
    OutOfOrder,
    Capacity,
    RateLimited,
    Conflict,
    Exhausted,
}

// The original attempt is the only child this owner can admit. The live
// request windows and revocation stay outside staged changes to the run.
struct ResearchRun {
    state: RunState,
    parent_waits: events::Waits,
    parent_mutations: RequestWindow<10>,
    report_requests: ReportRequests,
    report_revoker: Option<ordinary::ReportRevoker>,
}

type ReportRequests = RequestWindow<10>;

#[derive(Default)]
struct RequestWindow<const LIMIT: usize> {
    admitted: VecDeque<Duration>,
}

impl<const LIMIT: usize> RequestWindow<LIMIT> {
    fn admit(&mut self, now: Duration) -> Result<(), Refusal> {
        if self.admitted.back().is_some_and(|&last| now < last) {
            return Err(Refusal::Stale);
        }
        while self
            .admitted
            .front()
            .is_some_and(|&first| now - first >= Duration::from_secs(60))
        {
            self.admitted.pop_front();
        }
        if self.admitted.len() >= LIMIT {
            return Err(Refusal::RateLimited);
        }
        self.admitted.push_back(now);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RunState {
    binding: Binding,
    events: events::History,
    // A later cancellation changes the phase, but cannot restore a lost parent.
    parent_present: bool,
    workspace_lost: bool,
    versions: Versions,
    phase: Phase,
    input: Id,
    approval: Option<Recorded<Review>>,
    attempt: Option<Attempt>,
    launch: Launch,
    report: Option<Recorded<Report>>,
    readiness: Option<Recorded<Readiness>>,
    result: Option<Recorded<Coordination>>,
    summary: Option<Recorded<Id>>,
    closure: Option<Recorded<Review>>,
}

impl RunState {
    fn new(binding: Binding) -> Result<Self, Refusal> {
        if !(1..=64).contains(&binding.plan.revision) || binding.initial_input == binding.plan.input
        {
            return Err(Refusal::Stale);
        }
        Ok(Self {
            binding,
            events: events::History::default(),
            parent_present: false,
            workspace_lost: false,
            versions: Versions {
                run: 1,
                plan: None,
                task: None,
            },
            phase: Phase::Unattached,
            input: binding.initial_input,
            approval: None,
            attempt: None,
            launch: Launch::None,
            report: None,
            readiness: None,
            result: None,
            summary: None,
            closure: None,
        })
    }

    fn occupied(&self) -> bool {
        self.launch.occupied()
    }

    fn grant_eligible(&self) -> bool {
        self.phase == Phase::Researching
    }

    fn has_grant(&self, approval: Id) -> bool {
        self.grant_eligible()
            && self.approval.map(|a| a.request.target) == Some(Target::Approve(approval))
    }
}

impl ResearchRun {
    fn new(binding: Binding) -> Result<Self, Refusal> {
        Ok(Self {
            state: RunState::new(binding)?,
            parent_waits: events::Waits::default(),
            parent_mutations: RequestWindow::default(),
            report_requests: ReportRequests::default(),
            report_revoker: None,
        })
    }

    // Refusals never advance the run, plan, task or receipt.
    fn apply(&mut self, event: Event<'_>) -> Result<Decision, Refusal> {
        let (next, decision) = self.prepare(event, None)?;
        self.update_report_owner(event, &next);
        self.state = next;
        Ok(decision)
    }

    // A winning first decision may settle after a natural exit or stop.
    // In that case the receipt stays with the run and no reply may escape.
    fn apply_report(
        &mut self,
        event: Event<'_>,
        mut observed: ordinary::ReportObservation<'_>,
    ) -> Result<Option<Decision>, Refusal> {
        let (next, decision) = self.prepare(event, Some(&mut observed))?;
        if self.state.report.is_some() {
            // The exact replay already paid for a request. Never reserve twice.
            return Ok(observed.replay_open().then_some(decision));
        }
        let deliver = observed
            .install(next, &mut self.state)
            .ok_or(Refusal::Unauthorized)?;
        Ok(deliver.then_some(decision))
    }

    fn prepare(
        &mut self,
        event: Event<'_>,
        report: Option<&mut ordinary::ReportObservation<'_>>,
    ) -> Result<(RunState, Decision), Refusal> {
        if *event.current != self.state.binding {
            return Err(Refusal::Stale);
        }
        self.state.check_observation(event, report)?;
        self.staged(event.evidence, event.action)
    }

    // Both entry points check their own current binding and startup evidence.
    // The one-file trial must also pin its file before installing this decision.
    fn staged(
        &mut self,
        evidence: Evidence<'_>,
        action: Action,
    ) -> Result<(RunState, Decision), Refusal> {
        match (evidence, action) {
            (Evidence::Child(child, now), Action::Publish(report)) => {
                self.stage_report(child, now, |_| Ok(report))
            }
            (Evidence::Collected(parent, now, read), Action::Coordinate(result)) => {
                self.stage_result(parent, now, Some(read), |_| Ok(result))
            }
            (Evidence::Parent(parent, now), Action::Coordinate(result)) => {
                self.stage_result(parent, now, None, |_| Ok(result))
            }
            (Evidence::Parent(parent, now), Action::Propose { .. } | Action::Synthesize { .. }) => {
                self.admit_parent(parent, now)?;
                self.stage(action, |next| next.parent(action))
            }
            _ => self.stage(action, |next| next.transition(evidence, action)),
        }
    }

    fn admit_parent(&mut self, parent: Runtime, now: Duration) -> Result<(), Refusal> {
        if self.state.workspace_lost || self.state.closed() || !self.state.has_parent(parent) {
            return Err(Refusal::Unauthorized);
        }
        self.parent_mutations.admit(now)
    }

    fn stage_result(
        &mut self,
        parent: Runtime,
        now: Duration,
        read: Option<&events::Snapshot>,
        project: impl FnOnce(&RunState) -> Result<Coordination, Refusal>,
    ) -> Result<(RunState, Decision), Refusal> {
        self.admit_parent(parent, now)?;
        // Never consult the receipt with a read issued by another owner.
        if read.is_some_and(|snapshot| !snapshot.issued_by(&self.state)) {
            return Err(Refusal::Unauthorized);
        }
        let request = project(&self.state)?;
        self.stage(Action::Coordinate(request), |next| {
            next.coordinate(request, read)
        })
    }

    // Both profiles charge the original child before decoding a submission,
    // inspecting the claimed identity, reading a file or looking up a receipt.
    fn stage_report(
        &mut self,
        child: Child,
        now: Duration,
        project: impl FnOnce(&RunState) -> Result<Report, Refusal>,
    ) -> Result<(RunState, Decision), Refusal> {
        if self.state.workspace_lost
            || self.state.closed()
            || self.state.launch != Launch::Running(child)
        {
            return Err(Refusal::Unauthorized);
        }
        self.report_requests.admit(now)?;
        let report = project(&self.state)?;
        if report.child != child {
            return Err(Refusal::Unauthorized);
        }
        self.stage(Action::Publish(report), |next| next.publish(report))
    }

    fn stage(
        &self,
        action: Action,
        transition: impl FnOnce(&mut RunState) -> Result<Decision, Refusal>,
    ) -> Result<(RunState, Decision), Refusal> {
        let mut next = self.state.clone();
        let decision = transition(&mut next)?;
        // Stage the hint with the decision. A refused file check or a lost
        // installation drops both. Exact retries leave the cursor untouched.
        if next.versions.run != self.state.versions.run {
            next.events
                .record(next.versions.run, action, &next.binding.plan)?;
        }
        Ok((next, decision))
    }
}

impl RunState {
    fn transition(&mut self, evidence: Evidence<'_>, action: Action) -> Result<Decision, Refusal> {
        if self.workspace_lost {
            return Err(Refusal::Unauthorized);
        }
        match (evidence, action) {
            // Main can look up its own exact receipt after closure.
            (Evidence::Main(binding, shown), Action::Ui(request))
                if *binding == self.binding && shown == request =>
            {
                self.ui(request)
            }
            (Evidence::Owner, action) => self.observe(action),
            _ if self.closed() => Err(Refusal::Unauthorized),
            (Evidence::Grant { approved, approval }, action)
                if *approved == self.binding && self.has_grant(approval) =>
            {
                self.admit(action)
            }
            (Evidence::CodexStop(child), Action::Ready)
                if self.launch == Launch::Running(child) =>
            {
                self.ready(Readiness::CodexStop(child))
            }
            _ => Err(Refusal::Unauthorized),
        }
    }

    fn closed(&self) -> bool {
        self.closure.is_some()
    }

    fn has_parent(&self, parent: Runtime) -> bool {
        self.parent_present && parent == self.binding.parent
    }

    fn observe(&mut self, action: Action) -> Result<Decision, Refusal> {
        match action {
            // Loss fences lookups too. Neither loss nor ordinary end reopens a closed run.
            Action::WorkspaceLost => {
                self.parent_present = false;
                self.workspace_lost = true;
                if !self.closed() {
                    self.phase = Phase::Paused;
                }
                self.advance(Change::Run)
            }
            Action::Ended(child) if self.launch == Launch::Running(child) => {
                self.launch = Launch::Ended(child);
                if !self.closed() && self.readiness.is_none() {
                    return self.ready(Readiness::Terminal(child));
                }
                self.advance(Change::Task)
            }
            _ if self.closed() => Err(Refusal::Unauthorized),
            Action::AttachParent(parent)
                if self.phase == Phase::Unattached && parent == self.binding.parent =>
            {
                self.parent_present = true;
                self.phase = Phase::Assessing;
                self.advance(Change::Run)
            }
            Action::ParentLost(parent) if self.has_parent(parent) => {
                self.parent_present = false;
                self.phase = Phase::Paused;
                self.advance(Change::Run)
            }
            Action::Interrupted(attempt) if self.attempt == Some(attempt) => {
                self.launch = match self.launch {
                    Launch::Allocating => Launch::AllocationUnknown,
                    Launch::Spawning(proposed) => Launch::SpawnUnknown(proposed),
                    _ => return Err(Refusal::OutOfOrder),
                };
                if self.phase != Phase::Paused {
                    self.phase = Phase::Blocked;
                }
                self.advance(Change::Task)
            }
            _ => Err(Refusal::OutOfOrder),
        }
    }

    fn parent(&mut self, action: Action) -> Result<Decision, Refusal> {
        match action {
            Action::Propose { expected_run }
                if self.phase == Phase::Assessing && expected_run == self.versions.run =>
            {
                self.phase = Phase::AwaitingApproval;
                self.input = self.binding.plan.input;
                self.advance(Change::PlanAndTask)
            }
            Action::Synthesize {
                expected_run,
                input,
                head,
                summary,
            } if self.phase == Phase::Synthesizing
                && input == self.input
                && self.report.map(|r| r.request.head) == Some(head) =>
            {
                // Only the first summary is supported. Its reference binds
                // the complete content; expected_run is a write precondition.
                if let Some(original) = self.summary {
                    return original.replay(summary);
                }
                if expected_run != self.versions.run {
                    return Err(Refusal::Stale);
                }
                let decision = self.advance(Change::Run)?;
                self.summary = Some(Recorded {
                    request: summary,
                    decision,
                });
                Ok(decision)
            }
            _ => Err(Refusal::OutOfOrder),
        }
    }

    fn ui(&mut self, review: Review) -> Result<Decision, Refusal> {
        if let (Target::Approve(_), Some(approved)) = (review.target, self.approval) {
            return approved.replay(review);
        }
        if let Some(closure) = self.closure {
            return closure.replay(review);
        }
        if let Target::Ready { child, .. } = review.target {
            if self.launch != Launch::Running(child) {
                return Err(Refusal::Stale);
            }
            if let Some(ready) = self.readiness {
                return ready.replay(Readiness::Ui(review));
            }
        }
        if review.expected_run != self.versions.run || review.input != self.input {
            return Err(Refusal::Stale);
        }
        match review.target {
            Target::Approve(_) if self.phase == Phase::AwaitingApproval => {
                self.phase = Phase::Researching;
                let decision = self.advance(Change::Plan)?;
                self.approval = Some(Recorded {
                    request: review,
                    decision,
                });
                Ok(decision)
            }
            Target::Ready { expected_task, .. } if self.versions.task == Some(expected_task) => {
                self.ready(Readiness::Ui(review))
            }
            Target::FinishResearch(summary)
                if self.phase == Phase::Synthesizing
                    && self.launch.attached_child().is_some()
                    && self.summary.map(|s| s.request) == Some(summary) =>
            {
                self.close(Phase::Complete, review)
            }
            Target::Cancel(_) => self.close(Phase::Cancelled, review),
            _ => Err(Refusal::OutOfOrder),
        }
    }

    fn close(&mut self, phase: Phase, request: Review) -> Result<Decision, Refusal> {
        self.phase = phase;
        let decision = self.advance(Change::Run)?;
        self.closure = Some(Recorded { request, decision });
        Ok(decision)
    }

    fn admit(&mut self, action: Action) -> Result<Decision, Refusal> {
        match action {
            Action::Reserve {
                expected_run,
                reservation,
                child_session,
                occupied,
            } if self.attempt.is_none() => {
                if expected_run != self.versions.run {
                    return Err(Refusal::Stale);
                }
                if child_session == self.binding.parent.session {
                    return Err(Refusal::Conflict);
                }
                if occupied != 0 {
                    return Err(Refusal::Capacity);
                }
                let decision = self.advance(Change::Task)?;
                self.attempt = Some(Attempt {
                    reservation,
                    child_session,
                    frozen_task: decision.versions.task.ok_or(Refusal::OutOfOrder)?,
                });
                self.launch = Launch::Reserved;
                Ok(decision)
            }
            Action::Launch(attempt, step) if self.attempt == Some(attempt) => {
                self.launch = match (self.launch, step) {
                    (Launch::Reserved, Step::Allocate) => Launch::Allocating,
                    (Launch::Allocating, Step::Allocated(allocation)) => {
                        Launch::Allocated(allocation)
                    }
                    (Launch::Allocated(allocation), Step::Prepare(assignment))
                        if assignment.attempt == attempt && assignment.allocation == allocation =>
                    {
                        Launch::Prepared(assignment)
                    }
                    (Launch::Prepared(original), Step::Spawn(proposed))
                        if proposed.assignment == original =>
                    {
                        Launch::Spawning(proposed)
                    }
                    (Launch::Spawning(proposed), Step::Running(child)) if child == proposed => {
                        Launch::Running(child)
                    }
                    _ => return Err(Refusal::OutOfOrder),
                };
                self.advance(Change::Task)
            }
            _ => Err(Refusal::OutOfOrder),
        }
    }

    fn publish(&mut self, request: Report) -> Result<Decision, Refusal> {
        if let Some(report) = self.report {
            return report.replay(request);
        }
        self.check_new_report(request.expected_task, request.input)?;
        self.input = request.input;
        let decision = self.advance(Change::Run)?;
        self.report = Some(Recorded { request, decision });
        Ok(decision)
    }

    fn check_new_report(&self, expected_task: u32, input: Id) -> Result<(), Refusal> {
        if self.versions.task != Some(expected_task)
            || input == self.input
            || input == self.binding.initial_input
        {
            return Err(Refusal::Stale);
        }
        Ok(())
    }

    fn ready(&mut self, request: Readiness) -> Result<Decision, Refusal> {
        // A later eligible Stop observes the first gate, including a UI gate.
        if let Some(ready) = self.readiness {
            return Ok(ready.decision);
        }
        let decision = self.advance(Change::Task)?;
        self.readiness = Some(Recorded { request, decision });
        Ok(decision)
    }

    fn coordinate(
        &mut self,
        request: Coordination,
        read: Option<&events::Snapshot>,
    ) -> Result<Decision, Refusal> {
        if self.launch.attached_child() != Some(request.child) {
            return Err(Refusal::Unauthorized);
        }
        // A current parent can recover its exact receipt after the live
        // version advances. Only a new result needs a fresh collection.
        if let Some(result) = self.result {
            return result.replay(request);
        }
        let read = read.ok_or(Refusal::Unauthorized)?;
        if !read.current(self)
            || !read.ready()
            || read.task_version() != Some(request.expected_task)
        {
            return Err(Refusal::Stale);
        }
        let change = match request.outcome {
            Outcome::Completed { head, value } => {
                if read.report().map(|r| (r.head, r.value)) != Some((head, value)) {
                    return Err(Refusal::Stale);
                }
                self.phase = Phase::Synthesizing;
                Change::PlanAndTask
            }
            Outcome::Blocked | Outcome::Failed => {
                self.phase = Phase::Blocked;
                Change::Task
            }
        };
        let decision = self.advance(change)?;
        self.result = Some(Recorded { request, decision });
        Ok(decision)
    }

    fn advance(&mut self, change: Change) -> Result<Decision, Refusal> {
        self.versions.run = increment(self.versions.run)?;
        if matches!(change, Change::Plan | Change::PlanAndTask) {
            self.versions.plan = Some(increment(self.versions.plan.unwrap_or(0))?);
        }
        if matches!(change, Change::Task | Change::PlanAndTask) {
            self.versions.task = Some(increment(self.versions.task.unwrap_or(0))?);
        }
        Ok(Decision {
            versions: self.versions,
            phase: self.phase,
        })
    }
}

enum Change {
    Run,
    Plan,
    Task,
    PlanAndTask,
}

const COUNTER_MAX: u32 = i32::MAX as u32;

fn increment(n: u32) -> Result<u32, Refusal> {
    if n >= COUNTER_MAX {
        return Err(Refusal::Exhausted);
    }
    Ok(n + 1)
}
