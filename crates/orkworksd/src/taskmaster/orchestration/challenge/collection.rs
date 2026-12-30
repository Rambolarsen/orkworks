//! Original parent only, with an authoritative read separate from event hints.
//! No durable receipt, wire endpoint or live authority is provided here.
use super::*;
use crate::taskmaster::root_bootstrap::{wire, RootBootstrapError};
use serde_json::Value;

// Child exit closes its receipt lookup, but can itself make a reported task
// ready for the parent. Keep just its answer until the result is installed.
pub(super) enum Record {
    Waiting,
    Answer([u8; 32]),
    Receipt(Box<[u8]>),
    Revoked,
}

impl Trial {
    pub(in crate::taskmaster::orchestration) fn collect(
        &mut self,
        current: &Binding,
        parent: Runtime,
    ) -> Result<Collection, Refusal> {
        let snapshot = self.parent_events(current, parent).snapshot()?;
        let answer = match &self.parent_record {
            Record::Revoked => return Err(Refusal::Unauthorized),
            Record::Waiting if snapshot.report().is_none() => None,
            Record::Answer(digits)
                if snapshot.report().map(|r| r.value)
                    == Some(Id(Sha256::digest(digits).into())) =>
            {
                Some(*digits)
            }
            _ => return Err(Refusal::OutOfOrder),
        };
        Ok(Collection { snapshot, answer })
    }

    pub(in crate::taskmaster::orchestration) fn coordinate(
        &mut self,
        result: ParentResult<'_>,
    ) -> Result<Decision, Refusal> {
        if !self.observe_binding(result.current) || matches!(self.parent_record, Record::Revoked) {
            return Err(Refusal::Unauthorized);
        }
        let read = result.read.map(Collection::snapshot);
        let (next, decision) = self
            .run
            .stage_result(result.parent, result.now, read, |state| {
                if let Some(saved) = state.result {
                    // Authorization and rate precede lookup. Exact bytes and the
                    // recorded fingerprint precede the current task version check.
                    let Record::Receipt(bytes) = &self.parent_record else {
                        return Err(Refusal::Conflict);
                    };
                    if bytes.as_ref() != result.request
                        || saved.request.request != fingerprint(bytes)
                    {
                        return Err(Refusal::Conflict);
                    }
                    return Ok(saved.request);
                }
                let collection = result.read.ok_or(Refusal::Unauthorized)?;
                let child = state.launch.attached_child().ok_or(Refusal::Stale)?;
                // Even the complete row including this request must fit in 16 KiB.
                let value =
                    wire::decode(result.request, 16 * 1024).map_err(|_| Refusal::Unauthorized)?;
                let request = validate(&value, state, &self.report_scope, child)
                    .map_err(|_| Refusal::Unauthorized)?;
                let outcome = match request.outcome {
                    "completed" => {
                        let answer = collection.answer().ok_or(Refusal::Stale)?;
                        if request.summary.as_bytes() != answer {
                            return Err(Refusal::Stale);
                        }
                        let report = collection.snapshot().report().ok_or(Refusal::Stale)?;
                        Outcome::Completed {
                            head: report.head,
                            value: Id(Sha256::digest(request.summary.as_bytes()).into()),
                        }
                    }
                    "blocked" => Outcome::Blocked,
                    "failed" => Outcome::Failed,
                    _ => return Err(Refusal::Unauthorized),
                };
                Ok(Coordination {
                    child,
                    expected_task: request.version,
                    request: fingerprint(result.request),
                    outcome,
                })
            })?;
        if self.run.state.result.is_none() {
            self.parent_record = Record::Receipt(result.request.into());
            // A blocked or failed outcome before publication also ends custody.
            if matches!(self.source, Source::Held { .. }) {
                self.source = Source::Closed;
            }
        }
        self.run.state = next;
        Ok(decision)
    }
}

fn fingerprint(bytes: &[u8]) -> Id {
    let mut hash = Sha256::new();
    hash.update(b"orkworks.research-source-coordination-request.v1\n");
    hash.update(bytes);
    Id(hash.finalize().into())
}

struct Request<'a> {
    version: u32,
    outcome: &'a str,
    summary: &'a str,
}

fn validate<'a>(
    request: &'a Value,
    state: &RunState,
    scope: &ReportScope,
    child: Child,
) -> Result<Request<'a>, RootBootstrapError> {
    wire::exact(
        request,
        "schemaVersion task reservation childSessionId expectedTaskVersion outcome summary",
    )?;
    let task = &request["task"];
    let reservation = &request["reservation"];
    let attempt = child.assignment.attempt;
    wire::exact(task, "workspaceId runId planId planRevision taskId")?;
    wire::exact(reservation, "task reservationId reservationDigest")?;
    for (label, key) in [
        (&task["workspaceId"], state.binding.workspace),
        (&task["runId"], state.binding.run),
        (&task["planId"], scope.plan_id),
        (&task["taskId"], state.binding.plan.task),
        (&reservation["reservationId"], scope.reservation_id),
        (&request["childSessionId"], attempt.child_session),
    ] {
        wire::id(label)?;
        submission::matches_label(label, key)?;
    }
    wire::ensure(
        request["schemaVersion"] == 1
            && task["planRevision"] == state.binding.plan.revision
            && reservation["task"] == *task
            && reservation["reservationDigest"] == hex::encode(attempt.reservation.0),
        "original parent result",
    )?;
    Ok(Request {
        version: wire::number(&request["expectedTaskVersion"], 1, COUNTER_MAX.into())? as u32,
        outcome: wire::s(&request["outcome"])?,
        summary: wire::text(&request["summary"], 2048, 1)?,
    })
}
