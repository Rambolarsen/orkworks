//! Report key evidence at H, independent of the original publication at C.
//! Only a qualified reader can supply complete ranges in a single snapshot.
use super::super::{canonical, digest, exact, id, number, traverse, Page};
use super::{BTreeMap, BTreeSet, Budget, ResearchPreparation, Value, View};

const FAMILIES: [&str; 4] = ["objects", "report_heads", "report_receipts", "heads"];
const STREAM: &str =
    "workspaceId runId planId planRevision taskId reservationId childSessionId configurationDigest";

pub(in super::super::super) type PriorReports = BTreeMap<&'static str, Ranges>;

// Each cursor includes its actual selector, even on a miss. Project only
// research-report keys from the two shared families.
pub(in super::super::super) struct Ranges {
    pub(in super::super::super) run: Value,
    pub(in super::super::super) owners: Vec<Page<Value>>,
    pub(in super::super::super) stream: Value,
    pub(in super::super::super) by_stream: Vec<Page<Value>>,
}

fn same_stream(key: &Value, owner: &Value) -> bool {
    STREAM
        .split_whitespace()
        .all(|field| key[field] == owner[field])
}

// Only project after report_identity has checked the full physical key.
pub(super) fn stream_key(identity: &Value) -> Value {
    Value::Object(
        STREAM
            .split_whitespace()
            .map(|field| (field.to_owned(), identity[field].clone()))
            .collect(),
    )
}

pub(in super::super) fn check(
    prior: &PriorReports,
    preparation: &ResearchPreparation,
    view: &View,
    budget: &mut Budget,
) -> Option<()> {
    // Selection already resolved the full assignment against the original
    // reservation, source, task index and reporting child.
    let owner = &preparation.frozen;
    if prior.len() != FAMILIES.len() {
        return None;
    }
    for table in FAMILIES {
        let range = prior.get(table)?;
        budget.json(&range.run)?;
        budget.json(&range.stream)?;
        exact(&range.run, "workspaceId runId").ok()?;
        exact(&range.stream, STREAM).ok()?;
        if range.run["workspaceId"] != owner["workspaceId"]
            || range.run["runId"] != owner["runId"]
            || !same_stream(&range.stream, owner)
        {
            return None;
        }
        let mut keys = BTreeSet::new();
        traverse(&range.owners, view, budget, |key, b| {
            b.json(key)?;
            let stream = report_identity(table, key)?;
            if stream["workspaceId"] != owner["workspaceId"]
                || stream["runId"] != owner["runId"]
                || same_stream(stream, owner)
            {
                return None;
            }
            b.json(key)?; // owned canonical copy for duplicate detection
            keys.insert(canonical(key).ok()?).then_some(())
        })?;
        traverse(&range.by_stream, view, budget, |_, _| None)?;
    }

    // Reuse the already charged preparation snapshot. An older retained
    // report contradicts even two mutually consistent empty projections.
    let retained = &preparation.inventory.as_ref()?.retained;
    for row in retained.rows.iter().flat_map(|p| &p.entries) {
        disjoint(row.table, &row.key, owner)?;
    }
    Some(())
}

pub(super) fn disjoint(table: &str, key: &Value, owner: &Value) -> Option<()> {
    if !FAMILIES.contains(&table)
        || (matches!(table, "objects" | "heads") && key["kind"].as_str()? != "research-report")
    {
        return Some(());
    }
    let stream = report_identity(table, key)?;
    (stream["workspaceId"] == owner["workspaceId"] && !same_stream(stream, owner)).then_some(())
}

// ReportIdentity is flat. Its runtime generations, report ID and version
// are mandatory, but none can distinguish a new stream.
pub(in super::super::super) fn report_identity<'a>(
    table: &str,
    key: &'a Value,
) -> Option<&'a Value> {
    let stream = match table {
        "objects" | "heads" => {
            exact(key, "kind identity").ok()?;
            if key["kind"] != "research-report" {
                return None;
            }
            &key["identity"]
        }
        "report_heads" => key,
        "report_receipts" => {
            exact(key, "stream reportVersion").ok()?;
            number(&key["reportVersion"], 1, 8).ok()?;
            &key["stream"]
        }
        _ => return None,
    };
    if table == "objects" {
        exact(stream, "workspaceId runId planId planRevision taskId reservationId childSessionId configurationDigest sidecarGeneration launchGeneration reportId reportVersion").ok()?;
        digest(&stream["sidecarGeneration"]).ok()?;
        digest(&stream["launchGeneration"]).ok()?;
        id(&stream["reportId"]).ok()?;
        number(&stream["reportVersion"], 1, 8).ok()?;
    } else {
        exact(stream, STREAM).ok()?;
    }
    for field in [
        "workspaceId",
        "runId",
        "planId",
        "taskId",
        "reservationId",
        "childSessionId",
    ] {
        id(&stream[field]).ok()?;
    }
    number(&stream["planRevision"], 1, 64).ok()?;
    digest(&stream["configurationDigest"]).ok()?;
    Some(stream)
}
