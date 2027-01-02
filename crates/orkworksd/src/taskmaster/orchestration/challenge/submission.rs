//! Project only the canonical first-child request into the private decision model.
//! Identity labels are supplied by the fixture, not reconstructed from a path.
use super::*;
use crate::taskmaster::{
    child_sources::reports::{evidence_source, validate_descriptor},
    root_bootstrap::{wire, RootBootstrapError},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};

const REQUEST_LIMIT: usize = 32 * 1024;

pub(super) struct Publication {
    pub(super) answer: [u8; 32],
    pub(super) citation: Value,
    pub(super) receipt: Box<[u8]>,
}

impl Source {
    pub(super) fn project(
        &mut self,
        state: &RunState,
        scope: &ReportScope,
        submission: Submission<'_>,
        root: Option<&HeldDir>,
    ) -> Result<(Report, Option<Publication>), Refusal> {
        // Authentication and the rate check precede even a receipt lookup.
        if let Some(saved) = state.report {
            let Source::Accepted { request, receipt } = self else {
                return Err(Refusal::Conflict);
            };
            if request.as_ref() != submission.request
                || saved.request.input != submission.input
                || saved.request.request != fingerprint(submission.request)
            {
                return Err(Refusal::Conflict);
            }
            check_replay(request, receipt, saved.request)?;
            return Ok((saved.request, None));
        }
        let Source::Held {
            file,
            answer: Some(read),
        } = self
        else {
            return Err(Refusal::OutOfOrder);
        };
        let (request, expected_task) =
            decode(submission, scope, file.digest).map_err(|_| Refusal::Unauthorized)?;
        state.check_new_report(expected_task, submission.input)?;

        // The descriptor checker needs the actual captured bytes. Never use the
        // proposed answer to manufacture its own supporting evidence.
        let Some(digits) = root.and_then(|dir| file.verify(dir).ok()) else {
            *self = Source::Closed;
            return Err(Refusal::Stale);
        };
        let (head, answer) =
            check_descriptor(&request, submission.child, submission.current, digits)
                .map_err(|_| Refusal::Unauthorized)?;
        let value = Id(Sha256::digest(answer.as_bytes()).into());
        if answer.as_bytes() != digits || *read != value {
            *self = Source::Closed;
            return Err(Refusal::Conflict);
        }

        Ok((
            Report {
                child: submission.child,
                expected_task,
                request: fingerprint(submission.request),
                head,
                value,
                input: submission.input,
            },
            Some(Publication {
                answer: digits,
                receipt: receipt(&request["report"], &digits)?,
                citation: evidence_source(&request["report"], &request["stream"]["workspaceId"])
                    .map_err(|_| Refusal::Unauthorized)?,
            }),
        ))
    }
}

// Only the original bytes passed the file and descriptor checks. Bind the
// cached reply to those bytes, even if readiness has advanced the live task.
fn check_replay(bytes: &[u8], reply: &[u8], saved: Report) -> Result<(), Refusal> {
    let request = wire::decode(bytes, REQUEST_LIMIT).map_err(|_| Refusal::Conflict)?;
    let report = &request["report"];
    let answer: &[u8; 32] = report["findings"][0]["answer"]
        .as_str()
        .and_then(|text| text.as_bytes().try_into().ok())
        .ok_or(Refusal::Conflict)?;
    let expected = receipt(report, answer).map_err(|_| Refusal::Conflict)?;
    if request["expectedTaskVersion"] != saved.expected_task
        || report["contentDigest"] != hex::encode(saved.head.0)
        || Id(Sha256::digest(answer).into()) != saved.value
        || expected.as_ref() != reply
    {
        return Err(Refusal::Conflict);
    }
    Ok(())
}

fn receipt(report: &Value, answer: &[u8; 32]) -> Result<Box<[u8]>, Refusal> {
    let body = wire::canonical(&json!({
        "schemaVersion": 1,
        "acceptedHead": {
            "reportId": report["reportId"],
            "reportVersion": report["reportVersion"],
            "contentDigest": report["contentDigest"]
        }
    }))
    .map_err(|_| Refusal::Unauthorized)?;
    // Even a syntactically valid report ID can repeat the file's hex value.
    if body
        .windows(answer.len())
        .any(|part| part.eq_ignore_ascii_case(answer))
    {
        return Err(Refusal::Unauthorized);
    }
    Ok(body.into_boxed_slice())
}

fn fingerprint(bytes: &[u8]) -> Id {
    let mut hash = Sha256::new();
    hash.update(b"orkworks.research-report-request.v1\n");
    hash.update(bytes);
    Id(hash.finalize().into())
}

pub(super) fn matches_label(value: &Value, key: Id) -> Result<(), RootBootstrapError> {
    wire::ensure(
        Id(Sha256::digest(wire::s(value)?.as_bytes()).into()) == key,
        "label",
    )
}

fn decode(
    submission: Submission<'_>,
    scope: &ReportScope,
    line_digest: Id,
) -> Result<(Value, u32), RootBootstrapError> {
    let request = wire::decode(submission.request, REQUEST_LIMIT)?;
    wire::exact(&request, "schemaVersion operation stream expectedTaskVersion expectedRunVersion expectedReportHead report")?;
    wire::ensure(
        request["schemaVersion"] == 1
            && request["operation"] == "submitResearchReport"
            && request["expectedRunVersion"].is_null()
            && request["expectedReportHead"].is_null(),
        "first submission",
    )?;
    let expected_task = wire::number(&request["expectedTaskVersion"], 1, i32::MAX as u64)? as u32;
    let binding = submission.current;
    let attempt = submission.child.assignment.attempt;
    let stream = &request["stream"];
    for (name, key) in [
        ("workspaceId", binding.workspace),
        ("runId", binding.run),
        ("planId", scope.plan_id),
        ("taskId", binding.plan.task),
        ("reservationId", scope.reservation_id),
        ("childSessionId", attempt.child_session),
    ] {
        matches_label(&stream[name], key)?;
    }
    wire::ensure(
        stream["planRevision"] == binding.plan.revision
            && stream["configurationDigest"] == hex::encode(binding.plan.configuration.0),
        "original assignment",
    )?;

    let report = &request["report"];
    let evidence = &wire::list(&report["evidenceReferences"], 1, 1)?[0];
    let finding = &wire::list(&report["findings"], 1, 1)?[0];
    matches_label(
        &wire::list(&report["questionIds"], 1, 1)?[0],
        scope.question_id,
    )?;
    matches_label(&evidence["id"], scope.reference_id)?;
    matches_label(&evidence["revision"], scope.revision)?;
    wire::ensure(
        report["reportVersion"] == 1
            && report["author"]["kind"] == "child"
            && finding["classification"] == "established"
            && evidence["kind"] == "file"
            && evidence["path"] == NAME
            && evidence["location"] == "bytes:0-33"
            && evidence["excerptDigest"] == hex::encode(line_digest.0),
        "challenge evidence",
    )?;
    Ok((request, expected_task))
}

fn check_descriptor<'a>(
    request: &'a Value,
    child: Child,
    binding: &Binding,
    digits: [u8; 32],
) -> Result<(Id, &'a str), RootBootstrapError> {
    let report = &request["report"];
    let mut line = [b'\n'; 33];
    line[..32].copy_from_slice(&digits);
    let profile = json!({
        "stream": request["stream"],
        "lineage": {
            "sidecarGeneration": hex::encode(binding.sidecar.0),
            "launchGeneration": hex::encode(child.generation.0)
        },
        "questionIds": report["questionIds"],
        "captures": [{
            "reference": report["evidenceReferences"][0],
            "bytesBase64": STANDARD.encode(line)
        }]
    });
    validate_descriptor(report, &profile)?;
    let mut head = [0; 32];
    hex::decode_to_slice(wire::digest(&report["contentDigest"])?, &mut head)
        .map_err(|_| RootBootstrapError("report digest"))?;
    let answer = wire::s(&report["findings"][0]["answer"])?;
    Ok((Id(head), answer))
}
