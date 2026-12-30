//! In-memory collection by the original research parent. The owner supplies
//! fresh binding and runtime evidence, never a bearer or terminal transcript.
use super::*;
use std::sync::{Arc, Weak};

#[cfg(test)]
mod tests;

const RETAINED: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Notice {
    Attached,
    Proposal(Id),
    Approval(Id),
    Launch(Id),
    Blocker(Id),
    Report(Id),
    Ready(Id),
    CapacityReleased(Id),
    Result(Id),
    Summary(Id),
    Closed,
    Revoked,
}

impl Notice {
    fn for_action(action: Action, plan: &Plan) -> Self {
        match action {
            Action::AttachParent(_) => Self::Attached,
            Action::Propose { .. } => Self::Proposal(plan.definition),
            Action::Ui(review) => match review.target {
                Target::Approve(_) => Self::Approval(plan.definition),
                Target::Ready { .. } => Self::Ready(plan.task),
                Target::FinishResearch(_) | Target::Cancel(_) => Self::Closed,
            },
            Action::Reserve { .. } | Action::Launch(..) => Self::Launch(plan.task),
            Action::Interrupted(_) => Self::Blocker(plan.task),
            Action::Publish(report) => Self::Report(report.head),
            Action::Ready => Self::Ready(plan.task),
            Action::Ended(_) => Self::CapacityReleased(plan.task),
            Action::Coordinate(result) => match result.outcome {
                Outcome::Completed { .. } => Self::Result(plan.task),
                Outcome::Blocked | Outcome::Failed => Self::Blocker(plan.task),
            },
            Action::Synthesize { summary, .. } => Self::Summary(summary),
            Action::ParentLost(_) | Action::WorkspaceLost => Self::Revoked,
        }
    }
}

/// A fixed-size reference. No report value, request, approval grant or input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Hint {
    pub(super) cursor: u32,
    pub(super) run: u32,
    pub(super) notice: Notice,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct History {
    // Even identical serialized bindings cannot transfer a read to another run.
    owner: Arc<()>,
    cursor: u32,
    hints: VecDeque<Hint>,
}

impl History {
    pub(super) fn record(&mut self, run: u32, action: Action, plan: &Plan) -> Result<(), Refusal> {
        self.cursor = increment(self.cursor)?;
        if self.hints.len() == RETAINED {
            self.hints.pop_front();
        }
        self.hints.push_back(Hint {
            cursor: self.cursor,
            run,
            notice: Notice::for_action(action, plan),
        });
        Ok(())
    }

    fn changes(&self, from: &Cursor) -> Option<Reply> {
        let count = (self.cursor - from.index) as usize;
        if count > self.hints.len() {
            return Some(Reply::RefreshRequired {
                run: self.hints.back()?.run,
            });
        }
        (count != 0).then(|| {
            Reply::Changed(
                self.hints
                    .range(self.hints.len() - count..)
                    .copied()
                    .collect(),
            )
        })
    }
}

/// Only a snapshot can issue a cursor. Notifications cannot advance it.
#[derive(Clone, Debug)]
pub(super) struct Cursor {
    owner: Arc<()>,
    versions: Versions,
    index: u32,
}

#[derive(Debug)]
pub(super) struct Snapshot {
    cursor: Cursor,
    phase: Phase,
    launch: Launch,
    ready: bool,
    report: Option<Report>,
    result: Option<Coordination>,
    summary: Option<Id>,
}

impl Snapshot {
    pub(super) fn cursor(&self) -> &Cursor {
        &self.cursor
    }

    pub(super) fn decision(&self) -> Decision {
        Decision {
            versions: self.cursor.versions,
            phase: self.phase,
        }
    }

    pub(super) fn occupied(&self) -> bool {
        self.launch.occupied()
    }

    pub(super) fn result(&self) -> Option<&Coordination> {
        self.result.as_ref()
    }

    pub(super) fn summary(&self) -> Option<Id> {
        self.summary
    }

    pub(super) fn task_version(&self) -> Option<u32> {
        self.cursor.versions.task
    }

    pub(super) fn child(&self) -> Option<Child> {
        self.launch.attached_child()
    }

    pub(super) fn ready(&self) -> bool {
        self.ready
    }

    pub(super) fn report(&self) -> Option<&Report> {
        self.report.as_ref()
    }

    pub(super) fn issued_by(&self, state: &RunState) -> bool {
        Arc::ptr_eq(&self.cursor.owner, &state.events.owner)
    }

    pub(super) fn current(&self, state: &RunState) -> bool {
        self.issued_by(state)
            && self.cursor.versions == state.versions
            && self.cursor.index == state.events.cursor
    }
}

#[derive(Debug)]
pub(super) enum Reply {
    Pending(Ticket),
    Changed(Vec<Hint>),
    RefreshRequired { run: u32 },
    NoChange,
    RunClosed,
    Revoked,
}

// A ticket is single-use. Only a pending poll returns it to the caller.
// Dropping it releases the one live wait without keeping a request registry.
#[derive(Debug)]
pub(super) struct Ticket(Arc<Pending>);

#[derive(Debug)]
struct Pending {
    from: Cursor,
    deadline: Duration,
}

#[derive(Default)]
pub(super) struct Waits {
    active: Weak<Pending>,
    requests: RequestWindow<60>,
    observed: Duration,
}

impl Waits {
    fn observe(&mut self, now: Duration) -> Result<(), Refusal> {
        if now < self.observed {
            return Err(Refusal::Stale);
        }
        self.observed = now;
        Ok(())
    }
}

/// Each observation consumes its own evidence. The view cannot install
/// decisions, change the launch or access a file.
pub(super) struct ParentEvents<'a> {
    state: &'a RunState,
    waits: &'a mut Waits,
    current: &'a Binding,
    parent: Runtime,
}

impl ResearchRun {
    pub(super) fn parent_events<'a>(
        &'a mut self,
        current: &'a Binding,
        parent: Runtime,
    ) -> ParentEvents<'a> {
        ParentEvents {
            state: &self.state,
            waits: &mut self.parent_waits,
            current,
            parent,
        }
    }
}

impl ParentEvents<'_> {
    fn authorize(&self) -> Result<(), Refusal> {
        if self.current != &self.state.binding {
            return Err(Refusal::Stale);
        }
        if self.state.workspace_lost || self.state.closed() || !self.state.has_parent(self.parent) {
            return Err(Refusal::Unauthorized);
        }
        Ok(())
    }

    pub(super) fn snapshot(self) -> Result<Snapshot, Refusal> {
        self.authorize()?;
        let state = self.state;
        Ok(Snapshot {
            cursor: Cursor {
                owner: state.events.owner.clone(),
                versions: state.versions,
                index: state.events.cursor,
            },
            phase: state.phase,
            launch: state.launch,
            ready: state.readiness.is_some(),
            report: state.report.map(|record| record.request),
            result: state.result.map(|record| record.request),
            summary: state.summary.map(|record| record.request),
        })
    }

    pub(super) fn wait(self, from: &Cursor, now: Duration, seconds: u8) -> Result<Reply, Refusal> {
        self.authorize()?;
        self.waits.observe(now)?;
        self.waits.requests.admit(now)?;
        let history = &self.state.events;
        if !Arc::ptr_eq(&from.owner, &history.owner) {
            return Err(Refusal::Unauthorized);
        }
        // Each installed mutation advances both counters exactly once.
        if seconds > 30
            || from.index > history.cursor
            || self.state.versions.run.checked_sub(from.versions.run)
                != Some(history.cursor - from.index)
        {
            return Err(Refusal::Stale);
        }
        if self
            .waits
            .active
            .upgrade()
            .is_some_and(|pending| now < pending.deadline)
        {
            return Err(Refusal::Capacity);
        }
        if let Some(reply) = history.changes(from) {
            return Ok(reply);
        }
        // Keep the last event and snapshot readable. No new event can be
        // installed once either counter is exhausted.
        if history.cursor >= COUNTER_MAX || self.state.versions.run >= COUNTER_MAX {
            return Err(Refusal::Exhausted);
        }
        if seconds == 0 {
            return Ok(Reply::NoChange);
        }
        let deadline = now
            .checked_add(Duration::from_secs(seconds.into()))
            .ok_or(Refusal::Exhausted)?;
        let pending = Arc::new(Pending {
            from: from.clone(),
            deadline,
        });
        self.waits.active = Arc::downgrade(&pending);
        Ok(Reply::Pending(Ticket(pending)))
    }

    pub(super) fn poll(self, ticket: Ticket, now: Duration) -> Result<Reply, Refusal> {
        if !self.waits.active.ptr_eq(&Arc::downgrade(&ticket.0)) {
            return Err(Refusal::Unauthorized);
        }
        // Only a previously admitted wait can collect a terminal response.
        // Neither revocation nor closure releases any outstanding hints.
        if self.current != &self.state.binding
            || self.state.workspace_lost
            || !self.state.has_parent(self.parent)
        {
            return Ok(Reply::Revoked);
        }
        if self.state.closed() {
            return Ok(Reply::RunClosed);
        }
        self.waits.observe(now)?;
        if now >= ticket.0.deadline {
            return Ok(Reply::NoChange);
        }
        Ok(self
            .state
            .events
            .changes(&ticket.0.from)
            .unwrap_or(Reply::Pending(ticket)))
    }
}
