//! One original child preparation, independent of the current runtime.
//! The report can use its evidence, never recover the permit or reattach.
use super::super::super::{ledger::sequence, retained::Retained};
use super::{add_link, BTreeMap, Budget, CustodyRow, ResearchPreparation, Value};
use crate::taskmaster::root_bootstrap::wire::{digest, exact};
use serde_json::json;
use std::collections::HashMap;

const LINEAGE: &str = "ordinary_child_lineage";
const ATTACHMENT: &str = "research_attachments";
const AUTHORIZATION: &str = "research_preparation_authorizations";
const OBJECTS: &str = "research_objects";

pub(in super::super::super) fn assignment_row(table: &str, key: &Value) -> bool {
    match table {
        LINEAGE
        | ATTACHMENT
        | AUTHORIZATION
        | "child_attachments"
        | "child_preparation_authorizations" => true,
        OBJECTS | "objects" => matches!(
            key["kind"].as_str(),
            Some(
                "research-assignment-source"
                    | "research-execution-assignment-source"
                    | "child-assignment-source"
            )
        ),
        _ => false,
    }
}

// The reservation, parent, source digest and allocation are joined by the
// selection checks. Check the closed envelopes too, including the original
// ordinary identity. Nothing here observes a live ordinary database.
fn original(p: &ResearchPreparation) -> Option<()> {
    let authorization = &p.authorization;
    let body = &authorization["body"];
    let permit = &body["permit"];
    let intent = &body["intent"];
    let ordinary = &intent["ordinary"];
    let created = ordinary["createdAt"].as_str()?;
    let epoch = ordinary["databaseEpoch"].as_str()?;
    let generation = ordinary["historyGeneration"]
        .as_str()?
        .parse::<i64>()
        .ok()?;
    let serial = permit["sequence"].as_str()?.parse::<u64>().ok()?;
    exact(authorization, "body digest lastCommit").ok()?;
    exact(body, "schemaVersion permit intent").ok()?;
    exact(permit, "sidecarGeneration sequence").ok()?;
    exact(intent, "workspaceId storageEpoch admissionEpoch expectedCommit ordinary assignmentIdentity authority attachment producerSource controls").ok()?;
    exact(ordinary, "databaseEpoch historyGeneration createdAt").ok()?;
    exact(&intent["authority"], "kind parentRuntime").ok()?;
    exact(
        &intent["attachment"],
        "childSessionId attachmentId attachmentDigest",
    )
    .ok()?;
    exact(&intent["producerSource"], "key digest").ok()?;
    exact(&intent["producerSource"]["key"], "kind identity").ok()?;
    exact(
        &p.attachment,
        "schemaVersion attachmentId reservation allocation assignmentIdentity attachmentDigest",
    )
    .ok()?;
    exact(&p.source, "schemaVersion assignmentIdentity plan configuration scope approval reservation allocation attachmentId criteria rubric").ok()?;
    digest(&intent["admissionEpoch"]).ok()?;
    digest(&permit["sidecarGeneration"]).ok()?;
    (p.command == "research-source-attach"
        && p.commit["storageEpoch"] == intent["storageEpoch"]
        && authorization["lastCommit"] == p.commit
        && p.source_commit == p.commit
        && p.attachment_commit == p.commit
        && p.matches_allocation()
        && (1..=2048).contains(&created.len())
        && p.matches_lineage(created)
        && uuid::Uuid::parse_str(epoch).ok()?.to_string() == epoch
        && generation >= 0
        && ordinary["historyGeneration"] == generation.to_string()
        && serial > 0
        && permit["sequence"] == serial.to_string()
        && permit["sidecarGeneration"] == intent["authority"]["parentRuntime"]["sidecarGeneration"])
        .then_some(())
}

pub(super) fn require<'a>(
    p: &'a ResearchPreparation,
    h: &Value,
    links: &mut BTreeMap<u64, &'a Value>,
    rows: &[CustodyRow],
    budget: &mut Budget,
) -> Option<u64> {
    for value in [
        &p.authorization,
        &p.attachment,
        &p.lineage,
        &p.member,
        &p.source,
    ] {
        budget.json(value)?;
    }
    original(p)?;
    let at = add_link(links, h, &p.commit)?;
    let intent = &p.authorization["body"]["intent"];
    let predecessor = &intent["expectedCommit"];
    let allocated = sequence(&p.allocation_commit)?;
    let approved = sequence(&p.approved.approval["lastCommit"])?;
    for name in ["run", "plan", "task", "launch"] {
        let link = &intent["controls"][name]["value"]["lastCommit"];
        let first = if name == "plan" { approved } else { allocated };
        if add_link(links, predecessor, link)? < first {
            return None;
        }
    }
    // Direct insertion verification below pairs each physical key and body
    // with the exact attachment proof. A second child or source class needs
    // its own original preparation evidence, unavailable in this prefix.
    let mut expected = HashMap::from([
        (LINEAGE, &p.frozen),
        (AUTHORIZATION, &p.frozen),
        (ATTACHMENT, &p.frozen["childSessionId"]),
        (OBJECTS, &intent["producerSource"]["key"]),
        ("summary_state", &p.frozen),
    ]);
    for row in rows {
        // A successful runtime registration requires a separate spawn
        // intent after preparation. Both must precede report publication.
        if row.table == "research_runtime_attachments"
            && row.key["kind"] == "child"
            && row.key["sessionId"] == p.frozen["childSessionId"]
            && (row.key["runId"] != p.frozen["runId"]
                || sequence(&row.origin)? < at.checked_add(2)?)
        {
            return None;
        }
        let owned = assignment_row(row.table, &row.key)
            || (row.table == "summary_state" && row.key["kind"] != "root");
        if owned && (row.origin != p.commit || expected.remove(row.table)? != &row.key) {
            return None;
        }
    }
    expected.is_empty().then_some(at)
}

// Join the already charged, independently paired inventories. All earlier
// sources survive. Only the four original child occurrences are new here.
pub(in super::super::super) fn retained(
    p: &ResearchPreparation,
    retained: &Retained,
    rows: &[CustodyRow],
) -> Option<()> {
    let previous = &p.inventory.as_ref()?.retained;
    let mut prior = HashMap::new();
    for r in previous.rows.iter().flat_map(|page| &page.entries) {
        if r.source_table() {
            prior.insert((r.table, &r.key), (&r.run, &r.committed));
        }
    }
    let mut physical: HashMap<_, _> = rows
        .iter()
        .filter(|r| r.table == OBJECTS || assignment_row(r.table, &r.key))
        .map(|r| ((r.table, &r.key), &r.committed))
        .collect();
    let run = json!({"workspaceId":p.workspace_id,"runId":p.frozen["runId"]});
    for r in retained.rows.iter().flat_map(|page| &page.entries) {
        let key = (r.table, &r.key);
        let added = assignment_row(r.table, &r.key);
        if (r.table == OBJECTS || added)
            && (!r.source_table() || physical.remove(&key)? != &r.committed)
        {
            return None;
        }
        if added {
            if run != r.run {
                return None;
            }
        } else if r.source_table() && prior.remove(&key)? != (&r.run, &r.committed) {
            return None;
        }
    }
    (prior.is_empty() && physical.is_empty()).then_some(())
}
