//! Reconstruct the dependency projection of supplied #744 records. The
//! owner still validates finalization, reviewer authority and disposition.
use super::super::super::super::{prepared::snapshot_digests, retained::Row};
use super::{domain, exact, json, Budget, HashSet, Value};
use crate::taskmaster::{
    child_sources::wire::identity,
    root_bootstrap::wire::{canonical, digest, id, list, number, sorted, tags, text},
};

fn check_reference(row: &Row) -> Option<&Value> {
    exact(&row.key, "kind identity").ok()?;
    exact(&row.committed, "body digest").ok()?;
    let body = &row.committed["body"];
    exact(body,"schemaVersion assignmentIdentity resultRevision resultDigest reviewerIdentity reporterSource evaluationRevision predecessor criteriaSnapshotDigest rubricSnapshotDigest criterionOutcomes qualityDimensionOutcomes rating findings findingDisputes correctionReason reviewedEvaluationRef").ok()?;
    let assignment = assignment(row)?;
    let reviewer = &body["reviewerIdentity"];
    let reporter = &body["reporterSource"];
    // A child review requires a published artifact. A performance review
    // requires that artifact in a present output. Both owners are empty here.
    exact(reviewer, "kind userReviewId").ok()?;
    id(&reviewer["userReviewId"]).ok()?;
    exact(reporter, "kind").ok()?;
    if reviewer["kind"] != "user"
        || reporter["kind"] != "user"
        || !body["reviewedEvaluationRef"].is_null()
    {
        return None;
    }
    number(&body["evaluationRevision"], 1, 2).ok()?;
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

// The stream replay pairs this immutable proposal with one result and
// compares the shared fields. Hash the proposal itself, even for an
// empty output contract.
pub(super) fn candidate(row: &Row) -> Option<()> {
    exact(&row.key, "kind identity").ok()?;
    exact(&row.committed, "body digest").ok()?;
    let body = &row.committed["body"];
    exact(
        body,
        "schemaVersion assignmentIdentity predecessor authorityGeneration outputs",
    )
    .ok()?;
    let owner = assignment(row)?;
    let hash = domain("orkworks.assignment-result-candidate.v1", body).ok()?;
    let id = &row.key["identity"];
    exact(id, "assignmentIdentity candidateDigest").ok()?;
    (&id["assignmentIdentity"] == owner
        && id["candidateDigest"] == hash
        && row.committed["digest"] == hash)
        .then_some(())
}

fn check_outputs(outputs: &Value, declarations: &[Value]) -> Option<()> {
    // The bootstrap codec checks declaration IDs, kinds and order. Even
    // a zero-byte present output requires a retained payload row.
    let entries = list(outputs, 32, declarations.len()).ok()?;
    if entries.len() != declarations.len() {
        return None;
    }
    for (entry, declaration) in entries.iter().zip(declarations) {
        exact(entry, "declarationId declarationKind state").ok()?;
        if entry["declarationId"] != declaration["id"]
            || entry["declarationKind"] != declaration["kind"]
            || entry["state"] != "missing"
        {
            return None;
        }
    }
    Some(())
}

// Bind the result stream and immutable bytes. Candidate disposition,
// payloads and reporting authority still belong to the result producer.
pub(super) fn result(row: &Row, declarations: &[Value]) -> Option<()> {
    exact(&row.key, "kind identity").ok()?;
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
    check_outputs(&body["outputs"], declarations)?;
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

fn covers(outcomes: &[Value], field: &str, expected: &Value) -> Option<()> {
    sorted(outcomes, Some(field)).ok()?;
    let mut ids: HashSet<_> = expected
        .as_array()?
        .iter()
        .map(|item| &item["id"])
        .collect();
    for outcome in outcomes {
        ids.remove(&outcome[field]).then_some(())?;
    }
    ids.is_empty().then_some(())
}

// These are failures in this revision alone, before any aggregation.
fn failed_targets<'a>(
    criteria: &'a [Value],
    dimensions: &'a [Value],
    rating: &'a Value,
    approved: &Value,
) -> Option<HashSet<(&'static str, &'a str)>> {
    let required: HashSet<_> = approved
        .as_array()?
        .iter()
        .filter(|c| c["requirement"] == "required")
        .map(|c| &c["id"])
        .collect();
    let mut failures = HashSet::new();
    for criterion in criteria {
        exact(
            criterion,
            "criterionId outcome rationale evidenceReferences",
        )
        .ok()?;
        let result = &criterion["outcome"];
        tags(result, &["satisfied", "unsatisfied", "unassessed"]).ok()?;
        let key = &criterion["criterionId"];
        if result == "unsatisfied" && required.contains(key) {
            failures.insert(("criterion", key.as_str()?));
        }
    }
    for dimension in dimensions {
        exact(
            dimension,
            "dimensionId outcome rationale evidenceReferences",
        )
        .ok()?;
        let result = &dimension["outcome"];
        tags(result, &["meets", "below-standard", "unassessed"]).ok()?;
        if result == "below-standard" {
            failures.insert(("quality-dimension", dimension["dimensionId"].as_str()?));
        }
    }
    exact(rating, "rating rationale evidenceReferences").ok()?;
    let score = &rating["rating"];
    if score != "unassessed" && number(score, 0, 3).ok()? < 3 {
        failures.insert(("rating", ""));
    }
    Some(failures)
}

fn impact(finding: &Value, failures: &HashSet<(&str, &str)>) -> Option<()> {
    exact(
        finding,
        "id description location severity evidenceReference requiresRework requiredImpactTargets",
    )
    .ok()?;
    id(&finding["id"]).ok()?;
    id(&finding["severity"]).ok()?;
    let description = text(&finding["description"], 2048, 0).ok()?;
    text(&finding["location"], 2048 - description.len(), 0).ok()?;
    let rework = finding["requiresRework"].as_bool()?;
    let targets = list(&finding["requiredImpactTargets"], 49, 0).ok()?;
    if rework == targets.is_empty() {
        return None;
    }
    let mut previous = None;
    for target in targets {
        let kind = target["kind"].as_str()?;
        let key = match kind {
            "criterion" | "quality-dimension" => {
                exact(target, "kind id").ok()?;
                (kind, id(&target["id"]).ok()?)
            }
            "rating" => {
                exact(target, "kind").ok()?;
                (kind, "")
            }
            _ => return None,
        };
        if previous.is_some_and(|prior| prior >= key) || !failures.contains(&key) {
            return None;
        }
        previous = Some(key);
    }
    Some(())
}

pub(super) fn source_keys<'a>(
    row: &'a Row,
    subject: super::owners::Subject<'_>,
    budget: &mut Budget,
) -> Option<HashSet<&'a str>> {
    let body = check_reference(row)?;
    let (approved, rubric) = (subject.criteria, subject.rubric);
    budget.json(approved)?;
    budget.json(rubric)?;
    let (criteria_digest, rubric_digest) = snapshot_digests(approved, rubric)?;
    if body["criteriaSnapshotDigest"] != criteria_digest
        || body["rubricSnapshotDigest"] != rubric_digest
    {
        return None;
    }
    // A dispute needs another eligible review of this result. There are
    // no child review artifacts or user stream invalidations in this prefix.
    list(&body["findingDisputes"], 0, 0).ok()?;
    let criteria = list(&body["criterionOutcomes"], 32, 0).ok()?;
    let dimensions = list(&body["qualityDimensionOutcomes"], 16, 0).ok()?;
    covers(criteria, "criterionId", approved)?;
    covers(dimensions, "dimensionId", &rubric["dimensions"])?;
    let failures = failed_targets(criteria, dimensions, &body["rating"], approved)?;
    let mut keys = HashSet::new();
    let mut remaining = MAX_REFERENCES;
    for (outcomes, field) in [
        (criteria, "outcome"),
        (dimensions, "outcome"),
        (std::slice::from_ref(&body["rating"]), "rating"),
    ] {
        for outcome in outcomes {
            text(&outcome["rationale"], 2048, 1).ok()?;
            let min = usize::from(outcome[field] != "unassessed");
            let refs = list(&outcome["evidenceReferences"], remaining, min).ok()?;
            remaining -= refs.len();
            sorted(refs, None).ok()?;
            for citation in refs {
                keys.insert(digest(citation).ok()?);
            }
        }
    }
    let findings = list(&body["findings"], remaining.min(32), 0).ok()?;
    sorted(findings, Some("id")).ok()?;
    for finding in findings {
        impact(finding, &failures)?;
        keys.insert(digest(&finding["evidenceReference"]).ok()?);
    }
    Some(keys)
}

#[test]
fn missing_outputs_must_cover_the_original_declarations_in_order() {
    let declarations = [
        json!({"id":"a","kind":"notes","maxBytes":10,"source":{"kind":"server-artifact"}}),
        json!({"id":"b","kind":"data","maxBytes":10,"source":{"kind":"server-artifact"}}),
    ];
    let a = json!({"declarationId":"a","declarationKind":"notes","state":"missing"});
    let b = json!({"declarationId":"b","declarationKind":"data","state":"missing"});
    assert!(check_outputs(&json!([a, b]), &declarations).is_some());
    for outputs in [
        json!([a]),
        json!([a, a]),
        json!([b, a]),
        json!([a, b, b]),
        json!([a, {"declarationId":"b","declarationKind":"notes","state":"missing"}]),
        json!([a, {"declarationId":"b","declarationKind":"data","state":"present"}]),
        json!([a, {"declarationId":"b","declarationKind":"data","state":"missing","sizeBytes":0}]),
    ] {
        assert!(
            check_outputs(&outputs, &declarations).is_none(),
            "{outputs}"
        );
    }
}
