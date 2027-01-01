//! Reconstruct the dependency projection of supplied #744 records. The
//! owner still validates subject, reviewer authority and disposition.
use super::super::super::super::retained::Row;
use super::{domain, exact, json, HashSet, Value};
use crate::taskmaster::{
    child_sources::wire::identity,
    root_bootstrap::wire::{canonical, digest, id, list, number, sorted},
};

fn check_reference(row: &Row) -> Option<&Value> {
    exact(&row.key, "kind identity").ok()?;
    exact(&row.committed, "body digest").ok()?;
    let body = &row.committed["body"];
    exact(body,"schemaVersion assignmentIdentity resultRevision resultDigest reviewerIdentity reporterSource evaluationRevision predecessor criteriaSnapshotDigest rubricSnapshotDigest criterionOutcomes qualityDimensionOutcomes rating findings findingDisputes correctionReason reviewedEvaluationRef").ok()?;
    let assignment = assignment(row)?;
    let reviewer = &body["reviewerIdentity"];
    match reviewer["kind"].as_str()? {
        "child" => {
            exact(reviewer, "kind assignmentIdentity").ok()?;
            identity(&reviewer["assignmentIdentity"]).ok()?;
        }
        "user" => {
            exact(reviewer, "kind userReviewId").ok()?;
            id(&reviewer["userReviewId"]).ok()?;
        }
        _ => return None,
    }
    number(&body["evaluationRevision"], 1, 16).ok()?;
    number(&body["resultRevision"], 1, 32).ok()?;
    digest(&body["resultDigest"]).ok()?;
    let hash = domain("orkworks.assignment-evaluation.v1", body).ok()?;
    let reference = json!({"assignmentIdentity":assignment,"resultRevision":body["resultRevision"],
        "resultDigest":body["resultDigest"],"reviewerIdentity":reviewer,
        "evaluationRevision":body["evaluationRevision"],"evaluationDigest":hash});
    (row.committed["digest"] == hash && row.key["identity"] == reference).then_some(body)
}

fn assignment(row: &Row) -> Option<&Value> {
    let body = &row.committed["body"];
    let assignment = &body["assignmentIdentity"];
    match assignment["kind"].as_str()? {
        "child" => identity(assignment).ok()?,
        "root" => {
            exact(assignment,"kind workspaceId runId rootAssignmentId parentSessionId bootstrapId bootstrapConfigurationDigest").ok()?;
            for field in ["rootAssignmentId", "parentSessionId", "bootstrapId"] {
                id(&assignment[field]).ok()?;
            }
            digest(&assignment["bootstrapConfigurationDigest"]).ok()?;
        }
        _ => return None,
    }
    if body["schemaVersion"] != 1
        || canonical(body).ok()?.len() > 512 * 1024
        || assignment["workspaceId"] != row.run["workspaceId"]
        || assignment["runId"] != row.run["runId"]
    {
        return None;
    }
    Some(assignment)
}

// Bind the result stream and immutable bytes. Candidate disposition,
// payloads and reporting authority still belong to the result producer.
pub(super) fn result(row: &Row) -> Option<()> {
    exact(&row.committed, "body digest").ok()?;
    let body = &row.committed["body"];
    exact(body, "schemaVersion assignmentIdentity predecessor authorityGeneration outputs resultRevision candidateDigest timeCostEvidence").ok()?;
    let assignment = assignment(row)?;
    number(&body["resultRevision"], 1, 32).ok()?;
    digest(&body["candidateDigest"]).ok()?;
    let generation = &body["authorityGeneration"];
    exact(generation, "kind sidecarGeneration generation").ok()?;
    let kind = if assignment["kind"] == "root" {
        "parent-runtime"
    } else {
        "child-launch"
    };
    if generation["kind"] != kind {
        return None;
    }
    digest(&generation["sidecarGeneration"]).ok()?;
    digest(&generation["generation"]).ok()?;
    // This projection proves an empty payload table. Even zero bytes
    // would need their own immutable row for a present declaration.
    let outputs = list(&body["outputs"], 32, 0).ok()?;
    sorted(outputs, Some("declarationId")).ok()?;
    for entry in outputs {
        exact(entry, "declarationId declarationKind state").ok()?;
        id(&entry["declarationId"]).ok()?;
        id(&entry["declarationKind"]).ok()?;
        (entry["state"] == "missing").then_some(())?;
    }
    // Only elapsed evidence has a generation binding in this profile.
    // There is no approved cost source.
    for metric in list(&body["timeCostEvidence"], 1, 0).ok()? {
        exact(metric, "kind elapsedMilliseconds authorityGeneration").ok()?;
        number(&metric["elapsedMilliseconds"], 0, 604_800_000).ok()?;
        (metric["kind"] == "elapsed" && &metric["authorityGeneration"] == generation)
            .then_some(())?;
    }
    let hash = domain("orkworks.assignment-result.v1", body).ok()?;
    let reference = json!({"assignmentIdentity":assignment,"resultRevision":body["resultRevision"],"resultDigest":hash});
    (row.committed["digest"] == hash && row.key["identity"] == reference).then_some(())
}

const MAX_REFERENCES: usize = 113;

pub(super) fn source_keys(row: &Row) -> Option<HashSet<&str>> {
    let body = check_reference(row)?;
    let mut keys = HashSet::new();
    let mut remaining = MAX_REFERENCES;
    let criteria = list(&body["criterionOutcomes"], 32, 0).ok()?;
    let dimensions = list(&body["qualityDimensionOutcomes"], 16, 0).ok()?;
    for (outcomes, field) in [
        (criteria, "outcome"),
        (dimensions, "outcome"),
        (std::slice::from_ref(&body["rating"]), "rating"),
    ] {
        for outcome in outcomes {
            let min = usize::from(outcome.get(field)? != "unassessed");
            let refs = list(&outcome["evidenceReferences"], remaining, min).ok()?;
            remaining -= refs.len();
            sorted(refs, None).ok()?;
            for citation in refs {
                keys.insert(digest(citation).ok()?);
            }
        }
    }
    let findings = list(&body["findings"], remaining.min(32), 0).ok()?;
    remaining -= findings.len();
    for finding in findings {
        keys.insert(digest(&finding["evidenceReference"]).ok()?);
    }
    for dispute in list(&body["findingDisputes"], remaining.min(32), 0).ok()? {
        if !keys.contains(digest(&dispute["evidenceReference"]).ok()?) {
            return None;
        }
    }
    Some(keys)
}
