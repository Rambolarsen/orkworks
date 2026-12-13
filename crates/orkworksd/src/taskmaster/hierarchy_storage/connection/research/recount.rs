//! Accounting projections of source-validated occurrences at H. The qualified
//! owner must prove the independent key inventory, source joins (including
//! custody, permits and receipts), original links and cumulative read budget.
//! These private projections are neither wire codecs nor a store constructor.
use super::{domain, exact, id, identity, number, proof::ASSIGNMENT_RESOURCES};
use crate::taskmaster::root_bootstrap::wire::{canonical, digest, hash};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Inventory {
    pub(super) predecessor: Value,
    // Full key to the independently resolved charging assignment.
    pub(super) expected: BTreeMap<(&'static str, Vec<u8>), Value>,
    pub(super) rows: Vec<Occurrence>,
}

pub(super) struct Occurrence {
    pub(super) key: Value,
    pub(super) source: Source,
}

pub(super) enum Source {
    Object { body: Value, digest: Value },
    Payload(Vec<u8>),
    Receipt { consumed: bool },
    Mapping(Value), // value excluding lastCommit
    Debit(Value),   // immutable intent from the permit-keyed debit
}

impl Source {
    pub(super) fn table(&self) -> &'static str {
        match self {
            Self::Object { .. } => "objects",
            Self::Payload(_) => "payloads",
            Self::Receipt { .. } => "receipt_slots",
            Self::Mapping(_) => "evaluation_artifact_streams",
            Self::Debit(_) => "artifact_read_debits",
        }
    }
}

#[derive(Default)]
pub(super) struct Totals {
    pub(super) run: (u64, u64),
    pub(super) workspace: (u64, u64),
}

struct Charge<'a> {
    resource: &'static str,
    owner: &'a Value,
    used: u64,
    reserved: u64,
}

impl Charge<'_> {
    fn add(&self, counters: &mut (u64, u64)) -> Option<()> {
        counters.0 = counters.0.checked_add(self.used)?;
        counters.1 = counters.1.checked_add(self.reserved)?;
        Some(())
    }
}

impl Inventory {
    pub(super) fn recount(&self, child: &Value) -> Option<BTreeMap<&'static str, Totals>> {
        if self.rows.len() > 4096 || self.rows.len() != self.expected.len() {
            return None;
        }
        let mut totals = BTreeMap::from(ASSIGNMENT_RESOURCES.map(|name| (name, Totals::default())));
        let mut seen = BTreeSet::new();
        let mut outputs = BTreeMap::new();
        let mut payloads = BTreeMap::new();
        for row in &self.rows {
            let key = canonical(&row.key).ok()?;
            let slot = (row.source.table(), key);
            let indexed_owner = self.expected.get(&slot)?;
            if !seen.insert(slot) {
                return None;
            }
            let charge = row.measure(&mut outputs, &mut payloads)?;
            let owner = charge.owner;
            if owner != indexed_owner
                || owner["workspaceId"] != child["workspaceId"]
                || owner == child
            {
                return None;
            }
            match owner["kind"].as_str()? {
                "child" => identity(owner).ok()?,
                "root" => {
                    exact(owner,"kind workspaceId runId rootAssignmentId parentSessionId bootstrapId bootstrapConfigurationDigest").ok()?;
                    for field in [
                        "runId",
                        "rootAssignmentId",
                        "parentSessionId",
                        "bootstrapId",
                    ] {
                        id(&owner[field]).ok()?;
                    }
                    digest(&owner["bootstrapConfigurationDigest"]).ok()?;
                }
                _ => return None,
            }
            let t = totals.get_mut(charge.resource)?;
            charge.add(&mut t.workspace)?;
            if owner["runId"] == child["runId"] {
                charge.add(&mut t.run)?;
            }
        }
        (outputs == payloads).then_some(totals)
    }
}

type Payloads = BTreeMap<Vec<u8>, (u64, String)>;

impl Occurrence {
    fn measure(&self, outputs: &mut Payloads, payloads: &mut Payloads) -> Option<Charge<'_>> {
        let key = &self.key;
        let (resource, owner, used, reserved) = match &self.source {
            Source::Receipt { consumed } => {
                exact(key, "assignmentIdentity slotId").ok()?;
                number(&key["slotId"], 0, 1087).ok()?;
                let (used, reserved) = if *consumed { (16384, 0) } else { (0, 16384) };
                (
                    "reporting-receipt-bytes",
                    &key["assignmentIdentity"],
                    used,
                    reserved,
                )
            }
            Source::Payload(bytes) => {
                let size = u64::try_from(bytes.len()).ok()?;
                payloads.insert(canonical(key).ok()?, (size, hash(bytes)));
                ("result-payload-bytes", &key["assignmentIdentity"], size, 0)
            }
            Source::Mapping(value) => {
                exact(key, "producerAssignment declarationId").ok()?;
                exact(value, "schemaVersion artifactId target").ok()?;
                let owner = &key["producerAssignment"];
                identity(owner).ok()?;
                let size = len(key)?.checked_add(len(value)?)?;
                ("evaluation-artifact-bytes", owner, size, 0)
            }
            Source::Debit(intent) => {
                exact(key, "sidecarGeneration sequence").ok()?;
                digest(&key["sidecarGeneration"]).ok()?;
                let sequence = key["sequence"].as_str()?.parse::<u64>().ok()?;
                if sequence == 0 || key["sequence"] != sequence.to_string() {
                    return None;
                }
                let owner = &intent["reviewerAssignment"];
                identity(owner).ok()?;
                let descriptor = &intent["descriptor"];
                exact(descriptor, "artifactId version sizeBytes contentDigest").ok()?;
                let reply = json!({"schemaVersion":1,"artifact":descriptor,"evaluation":null});
                // The canonical evaluation bytes replace the four bytes of null.
                let bound = len(&reply)?
                    .checked_sub(4)?
                    .checked_add(descriptor["sizeBytes"].as_u64()?)?;
                if bound > 528 * 1024 || intent["replyBound"] != bound.to_string() {
                    return None;
                }
                ("evaluation-artifact-read-bytes", owner, bound, 0)
            }
            Source::Object { body, digest } => {
                exact(key, "kind identity").ok()?;
                let kind = key["kind"].as_str()?;
                let source_domain = match kind {
                    "assignment-result-candidate" => "orkworks.assignment-result-candidate.v1",
                    "assignment-result" => "orkworks.assignment-result.v1",
                    "assignment-evaluation" => "orkworks.assignment-evaluation.v1",
                    "assignment-disposition" => "orkworks.assignment-disposition.v1",
                    "assignment-evaluation-artifact" => {
                        "orkworks.assignment-evaluation-artifact.v1"
                    }
                    _ => return None,
                };
                if body["schemaVersion"] != 1 || *digest != domain(source_domain, body).ok()? {
                    return None;
                }
                // Evaluation and disposition keys require joined source references.
                // The qualified source owner verifies those complete joins.
                let expected = match kind {
                    "assignment-result-candidate" => Some(
                        json!({"assignmentIdentity":body["assignmentIdentity"],"candidateDigest":digest}),
                    ),
                    "assignment-result" => Some(
                        json!({"assignmentIdentity":body["assignmentIdentity"],"resultRevision":body["resultRevision"],"resultDigest":digest}),
                    ),
                    "assignment-evaluation-artifact" => Some(json!({
                        "producerAssignment":body["producerAssignment"],"declarationId":body["declarationId"],
                        "artifactId":body["artifactId"],"version":body["version"]
                    })),
                    _ => None,
                };
                if expected.is_some_and(|k| k != key["identity"]) {
                    return None;
                }
                if kind == "assignment-evaluation-artifact" {
                    let owner = &body["producerAssignment"];
                    identity(owner).ok()?;
                    let envelope = json!({"body":body,"digest":digest});
                    let size = body["sizeBytes"]
                        .as_u64()?
                        .checked_add(len(key)?)?
                        .checked_add(len(&envelope)?)?;
                    ("evaluation-artifact-bytes", owner, size, 0)
                } else {
                    let size = len(body)?;
                    if size > 512 * 1024 {
                        return None;
                    }
                    if kind == "assignment-result" {
                        declared_payloads(body, outputs)?;
                    }
                    (
                        "assignment-record-bytes",
                        &body["assignmentIdentity"],
                        size,
                        0,
                    )
                }
            }
        };
        Some(Charge {
            resource,
            owner,
            used,
            reserved,
        })
    }
}

fn len(value: &Value) -> Option<u64> {
    u64::try_from(canonical(value).ok()?.len()).ok()
}

fn declared_payloads(body: &Value, outputs: &mut Payloads) -> Option<()> {
    let revision = number(&body["resultRevision"], 1, 32).ok()?;
    for entry in body["outputs"].as_array()? {
        match entry["state"].as_str()? {
            "missing" => continue,
            "present" => {}
            _ => return None,
        }
        let key = json!({"assignmentIdentity":body["assignmentIdentity"],"resultRevision":revision,"declarationId":id(&entry["declarationId"]).ok()?});
        let expected = (
            entry["sizeBytes"].as_u64()?,
            digest(&entry["contentDigest"]).ok()?.to_owned(),
        );
        if outputs.insert(canonical(&key).ok()?, expected).is_some() {
            return None;
        }
    }
    Some(())
}
