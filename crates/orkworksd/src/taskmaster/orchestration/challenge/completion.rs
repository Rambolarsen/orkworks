//! First summary and explicit research-only closure of the one-file trial.
//! All host and Main observations are supplied. No live grant or durable receipt.
use super::*;
use crate::taskmaster::root_bootstrap::{wire, RootBootstrapError};
use serde_json::{json, Value};
use std::sync::Arc;

// A child can exit before synthesis. Keep its citation independently of the
// child replay bytes. Do not put the prose or reviewed request into RunState.
pub(super) enum Record {
    Empty,
    Report(Value),
    Published {
        body: Arc<[u8]>,
        finish: Option<Box<[u8]>>,
    },
}

// Main retains this exact review through a possible lost reply. Equal labels
// and summary bytes on a different owner do not transfer the review.
pub(in crate::taskmaster::orchestration) struct FinishReview {
    action: Review,
    body: Arc<[u8]>,
    request: Box<[u8]>,
}

impl FinishReview {
    pub(in crate::taskmaster::orchestration) fn summary(&self) -> &[u8] {
        &self.body
    }
}

impl Trial {
    pub(in crate::taskmaster::orchestration) fn summary_source(
        &mut self,
        current: &Binding,
        parent: Runtime,
    ) -> Result<&Value, Refusal> {
        let read = self.parent_events(current, parent).snapshot()?;
        match &self.completion {
            Record::Report(source) if read.decision().phase == Phase::Synthesizing => Ok(source),
            _ => Err(Refusal::OutOfOrder),
        }
    }

    pub(in crate::taskmaster::orchestration) fn synthesize(
        &mut self,
        current: &Binding,
        parent: Runtime,
        now: Duration,
        request: &[u8],
    ) -> Result<Decision, Refusal> {
        if !self.observe_binding(current)
            || matches!(self.parent_record, collection::Record::Revoked)
        {
            return Err(Refusal::Unauthorized);
        }
        self.run.admit_parent(parent, now)?;
        let state = &self.run.state;
        if state.phase != Phase::Synthesizing {
            return Err(Refusal::OutOfOrder);
        }
        let report = state.report.ok_or(Refusal::Stale)?.request;
        let publication = Publication::decode(request).map_err(|_| Refusal::Unauthorized)?;
        let summary = summary_digest(&publication.bytes);
        match (&self.completion, state.summary) {
            (Record::Published { body, .. }, Some(saved)) => {
                // expectedRunVersion is a new-write precondition, not part of
                // the identity of the immutable summary.
                if body.as_ref() != publication.bytes || saved.request != summary {
                    return Err(Refusal::Conflict);
                }
                return Ok(saved.decision);
            }
            (Record::Report(source), None) => {
                validate_summary(&publication.body, self, source)
                    .map_err(|_| Refusal::Unauthorized)?;
            }
            _ => return Err(Refusal::Conflict),
        }
        let action = Action::Synthesize {
            expected_run: publication.expected_run,
            input: report.input,
            head: report.head,
            summary,
        };
        let (next, decision) = self.run.stage(action, |next| next.parent(action))?;
        self.completion = Record::Published {
            body: publication.bytes.into(),
            finish: None,
        };
        self.install(next);
        Ok(decision)
    }

    pub(in crate::taskmaster::orchestration) fn review_finish(
        &mut self,
        current: &Binding,
        main: &Binding,
        shown: Review,
        request: &[u8],
    ) -> Result<FinishReview, Refusal> {
        if !self.observe_binding(current) || main != current {
            return Err(Refusal::Unauthorized);
        }
        let state = &self.run.state;
        let Record::Published { body, finish: None } = &self.completion else {
            return Err(Refusal::OutOfOrder);
        };
        let summary = summary_digest(body);
        if state.phase != Phase::Synthesizing
            || state.summary.map(|s| s.request) != Some(summary)
            || shown.target != Target::FinishResearch(summary)
            || shown.expected_run != state.versions.run
            || shown.input != state.input
        {
            return Err(Refusal::Stale);
        }
        validate_finish(request, self, shown, summary).map_err(|_| Refusal::Unauthorized)?;
        Ok(FinishReview {
            action: shown,
            body: Arc::clone(body),
            request: request.into(),
        })
    }

    pub(in crate::taskmaster::orchestration) fn finish(
        &mut self,
        current: &Binding,
        main: &Binding,
        shown: &FinishReview,
        request: &[u8],
    ) -> Result<Decision, Refusal> {
        if !self.observe_binding(current) || main != current {
            return Err(Refusal::Unauthorized);
        }
        let Record::Published { body, finish } = &mut self.completion else {
            return Err(Refusal::Unauthorized);
        };
        if !Arc::ptr_eq(body, &shown.body) || shown.request.as_ref() != request {
            return Err(Refusal::Unauthorized);
        }
        // The decision and the accepted request must have been installed
        // together. A projected decision cannot rebuild missing evidence.
        if finish.is_some() != self.run.state.closure.is_some()
            || finish
                .as_deref()
                .is_some_and(|original| original != request)
        {
            return Err(Refusal::Conflict);
        }
        let (next, decision) = self
            .run
            .staged(Evidence::Main(main, shown.action), Action::Ui(shown.action))?;
        if finish.is_none() {
            *finish = Some(request.into());
        }
        self.install(next);
        Ok(decision)
    }
}

fn summary_digest(body: &[u8]) -> Id {
    let mut hash = Sha256::new();
    hash.update(b"orkworks.research-summary.v1\n");
    hash.update(body);
    Id(hash.finalize().into())
}

struct Publication {
    expected_run: u32,
    body: Value,
    bytes: Vec<u8>,
}

impl Publication {
    fn decode(request: &[u8]) -> Result<Self, RootBootstrapError> {
        // The closed envelope adds only two integers and the three field names.
        let mut value = wire::decode(request, 8192 + 128)?;
        wire::exact(&value, "schemaVersion expectedRunVersion summary")?;
        wire::ensure(value["schemaVersion"] == 1, "publication version")?;
        let expected_run =
            wire::number(&value["expectedRunVersion"], 1, COUNTER_MAX.into())? as u32;
        let body = value["summary"].take();
        let bytes = wire::canonical(&body)?;
        wire::ensure(bytes.len() <= 8192, "summary size")?;
        Ok(Self {
            expected_run,
            body,
            bytes,
        })
    }
}

// The qualified trace has initial input 1, assessment 2 and exactly one
// accepted report producing input 3. No later input or replacement plan.
fn validate_selection(value: &Value, trial: &Trial) -> Result<(), RootBootstrapError> {
    let state = &trial.run.state;
    let binding = &state.binding;
    let run = &value["run"];
    let plan = &value["researchPlan"];
    let input = &value["input"];
    wire::exact(run, "workspaceId runId")?;
    wire::exact(
        plan,
        "workspaceId runId planId planRevision planDefinitionDigest",
    )?;
    wire::exact(
        input,
        "workspaceId runId preparationRevision inputRevision inputDigest",
    )?;
    for (label, expected) in [
        (&run["workspaceId"], binding.workspace),
        (&run["runId"], binding.run),
        (&plan["planId"], trial.report_scope.plan_id),
    ] {
        wire::id(label)?;
        submission::matches_label(label, expected)?;
    }
    wire::ensure(
        value["schemaVersion"] == 1
            && [plan, input]
                .iter()
                .all(|v| v["workspaceId"] == run["workspaceId"] && v["runId"] == run["runId"])
            && plan["planRevision"] == binding.plan.revision
            && plan["planDefinitionDigest"] == hex::encode(binding.plan.definition.0)
            && input["preparationRevision"] == 3
            && input["inputRevision"] == 3
            && input["inputDigest"] == hex::encode(state.input.0),
        "one-file selection",
    )
}

fn validate_summary(body: &Value, trial: &Trial, source: &Value) -> Result<(), RootBootstrapError> {
    wire::exact(body, "schemaVersion run summaryVersion researchPlan input producer findings uncertainties assignmentChoices reportReferences reviewReferences")?;
    validate_selection(body, trial)?;
    let producer = &body["producer"];
    let binding = &trial.run.state.binding;
    wire::exact(
        producer,
        "kind workspaceId runId sessionId sidecarGeneration launchGeneration attachmentDigest",
    )?;
    wire::id(&producer["sessionId"])?;
    submission::matches_label(&producer["sessionId"], binding.parent.session)?;
    wire::ensure(
        body["summaryVersion"] == 1
            && producer["kind"] == "parent"
            && producer["workspaceId"] == body["run"]["workspaceId"]
            && producer["runId"] == body["run"]["runId"]
            && producer["sidecarGeneration"] == hex::encode(binding.sidecar.0)
            && producer["launchGeneration"] == hex::encode(binding.parent.generation.0)
            && producer["attachmentDigest"] == hex::encode(trial.parent_attachment.0),
        "original parent",
    )?;
    // This exact profile contains one task and no review sources.
    wire::list(&body["reviewReferences"], 0, 0)?;
    wire::ensure(
        &wire::list(&body["reportReferences"], 1, 1)?[0] == source,
        "selected report",
    )?;
    for list in ["findings", "uncertainties"] {
        for item in wire::list(&body[list], 16, 0)? {
            wire::text(item, 2048, 1)?;
        }
    }
    for choice in wire::list(&body["assignmentChoices"], 16, 0)? {
        wire::exact(choice, "description reason")?;
        wire::text(&choice["description"], 2048, 1)?;
        wire::text(&choice["reason"], 2048, 1)?;
    }
    Ok(())
}

fn validate_finish(
    request: &[u8],
    trial: &Trial,
    shown: Review,
    summary: Id,
) -> Result<(), RootBootstrapError> {
    // Every field of this variant is a bounded identity, version or fixed tag.
    let value = wire::decode(request, 8192)?;
    wire::exact(&value,"schemaVersion kind run expectedRunVersion input decisionId researchPlan summary disposition reviewContextId sidecarGeneration")?;
    validate_selection(&value, trial)?;
    wire::id(&value["decisionId"])?;
    wire::tags(
        &value["disposition"],
        &["research-only", "no-go", "declined-execution"],
    )?;
    let run = &value["run"];
    let selected = json!({
        "workspaceId":run["workspaceId"], "runId":run["runId"],
        "summaryVersion":1, "summaryDigest":hex::encode(summary.0)
    });
    wire::ensure(
        value["kind"] == "finish-research"
            && value["expectedRunVersion"] == shown.expected_run
            && value["summary"] == selected
            && value["reviewContextId"] == hex::encode(shown.context.0)
            && value["sidecarGeneration"] == hex::encode(trial.run.state.binding.sidecar.0),
        "shown finish",
    )
}
