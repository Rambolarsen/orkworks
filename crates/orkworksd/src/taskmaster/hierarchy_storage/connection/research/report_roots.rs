//! Reconstruct the source and parent effects of an original admission.
//! These comparisons cannot grant UI approval or prove a native launch.
use super::super::super::{domain, ledger::sequence, prepared::replace};
use super::{insertion, BTreeMap, Budget, CustodyRow, ResearchPreparation, Selection, Value};
use crate::taskmaster::root_bootstrap::wire::{digest, exact, id};
use serde_json::json;
use std::collections::HashMap;

#[path = "report_drafts.rs"]
mod drafts;
pub(super) use drafts::check_command;

const PARENT: &str = "parent_attachments";

// The producer retains the draft's fields, not a second raw request log.
// Reconstruct from those fields before comparing the receipt and the
// consumed draft's original row commitment.
fn consumed(source: &CustodyRow, budget: &mut Budget) -> Option<Value> {
    let body = &source.committed;
    exact(&source.key, "workspaceId runId").ok()?;
    exact(
        body,
        "schemaVersion bootstrap runDefinition approval receipt",
    )
    .ok()?;
    let bootstrap = &body["bootstrap"];
    let run = &body["runDefinition"];
    let approval = &body["approval"];
    exact(
        approval,
        "approvalId draftId draftDigest reviewContextId sidecarGeneration requestDigest",
    )
    .ok()?;
    let workspace = id(&source.key["workspaceId"]).ok()?;
    let run_id = id(&source.key["runId"]).ok()?;
    let parent = id(&bootstrap["parentSessionId"]).ok()?;
    let root = id(&bootstrap["rootAssignmentId"]).ok()?;
    let bootstrap_id = id(&bootstrap["bootstrapId"]).ok()?;
    let draft_id = id(&approval["draftId"]).ok()?;
    let approval_id = id(&approval["approvalId"]).ok()?;
    let context = digest(&approval["reviewContextId"]).ok()?;
    let sidecar = digest(&approval["sidecarGeneration"]).ok()?;
    let configuration = digest(&bootstrap["bootstrapConfigurationDigest"]).ok()?;
    let definition = digest(&run["runDefinitionDigest"]).ok()?;
    if body["schemaVersion"] != 1 || run["workspaceId"] != workspace || run["runId"] != run_id {
        return None;
    }
    budget.json(body)?;
    let mut draft = json!({
        "schemaVersion":1, "draftId":draft_id, "workspaceId":workspace, "runId":run_id,
        "parentSessionId":parent, "rootAssignmentId":root, "sidecarGeneration":sidecar,
        "reviewContextId":context, "bootstrap":bootstrap, "runDefinition":run
    });
    let hash = domain("orkworks.root-preparation-draft.v1", &draft).ok()?;
    draft["draftDigest"] = json!(hash);
    if approval["draftDigest"] != hash {
        return None;
    }
    let request = json!({
        "schemaVersion":1,"action":"orkworks.root-preparation.approve.v1",
        "workspaceId":workspace,"runId":run_id,"draftId":draft_id,
        "draftDigest":hash,"reviewContextId":context,"approvalId":approval_id
    });
    budget.json(&request)?;
    let request_hash = domain("orkworks.root-preparation-request.v1", &request).ok()?;
    let receipt = json!({
        "schemaVersion":1,"workspaceId":workspace,"runId":run_id,
        "rootAssignmentIdentity":{
            "kind":"root","workspaceId":workspace,"runId":run_id,"rootAssignmentId":root,
            "parentSessionId":parent,"bootstrapId":bootstrap_id,
            "bootstrapConfigurationDigest":configuration
        },
        "bootstrapConfigurationDigest":configuration,
        "runDefinitionDigest":definition,"draftDigest":hash,
        "approvalId":approval_id,"requestDigest":request_hash
    });
    budget.json(&receipt)?;
    if approval["requestDigest"] != request_hash || body["receipt"] != receipt {
        return None;
    }
    Some(json!({"schemaVersion":1,"draft":draft}))
}

// Join the exact immutable runtime and its key. The selected run's
// History also checks the parent that produced each assessment.
fn attached(reserved: &Value, runtime: &CustodyRow, budget: &mut Budget) -> Option<Value> {
    let key = &runtime.key;
    let mut value = reserved.clone();
    let parent = &mut value["attachment"];
    parent["kind"] = json!("attached");
    for field in ["sidecarGeneration", "launchGeneration"] {
        parent[field] = json!(digest(&key[field]).ok()?);
    }
    let body = json!({"schemaVersion":1,"kind":"parent","parent":parent});
    budget.json(&body)?;
    let hash = domain("orkworks.research-source-runtime-attachment.v1", &body).ok()?;
    if key
        != &json!({
            "kind":"parent","workspaceId":parent["workspaceId"],"runId":parent["runId"],
            "sessionId":parent["parentSessionId"],"sidecarGeneration":parent["sidecarGeneration"],
            "launchGeneration":parent["launchGeneration"]
        })
        || runtime.committed != json!({"schemaVersion":1,"body":body,"digest":hash})
    {
        return None;
    }
    Some(value)
}

pub(super) fn pointer(runtime: &CustodyRow) -> Value {
    let mut key = runtime.key.clone();
    key["attachmentDigest"] = runtime.committed["digest"].clone();
    key
}

fn producer(
    history: &BTreeMap<u64, &CustodyRow>,
    through: u64,
    preparation: &ResearchPreparation,
    selection: &Selection<'_>,
) -> Option<()> {
    // Preparation binds the original generation. A later resume can
    // advance the run pointer at H without changing that authorization.
    let prepared = pointer(history.range(..=through).next_back()?.1);
    let intent = &preparation.authorization["body"]["intent"];
    let selected = &selection.before.run["value"]["body"]["parentRuntime"];
    (intent["authority"]["parentRuntime"] == prepared
        && intent["controls"]["run"]["value"]["body"]["parentRuntime"] == prepared
        && (selected.is_null() || *selected == pointer(history.last_key_value()?.1)))
    .then_some(())
}

pub(super) fn require<'a>(
    rows: &'a [CustodyRow],
    preparation: &ResearchPreparation,
    selection: &Selection<'_>,
    expected: &mut BTreeMap<u64, Vec<Value>>,
    budget: &mut Budget,
) -> Option<&'a CustodyRow> {
    let checkpoint = preparation.inventory.as_ref()?;
    let through = sequence(&checkpoint.view.predecessor)?;
    let mut drafts = drafts::Drafts::new(rows, preparation, through)?;
    let mut earlier: HashMap<_, _> = checkpoint
        .retained
        .rows
        .iter()
        .flat_map(|p| &p.entries)
        .filter(|r| r.table == PARENT)
        .map(|r| (&r.key, r))
        .collect();
    let mut current = HashMap::new();
    let mut starts = HashMap::<_, BTreeMap<_, _>>::new();
    for row in rows {
        match row.table {
            PARENT => {
                if current.insert(&row.key, row).is_some() {
                    return None;
                }
            }
            "research_runtime_attachments"
                if row.key["kind"] == "parent" || row.committed["body"]["kind"] == "parent" =>
            {
                let history = starts.entry(&row.key["sessionId"]).or_default();
                if history.insert(sequence(&row.origin)?, row).is_some() || history.len() > 64 {
                    return None;
                }
            }
            _ => (),
        }
    }
    let mut first = None;
    for source in rows.iter().filter(|r| r.table == "root_preparations") {
        let at = sequence(&source.origin)?;
        let bootstrap = &source.committed["bootstrap"];
        let parent = &bootstrap["parentSessionId"];
        let reserved = json!({"schemaVersion":1,"attachment":{
            "schemaVersion":1,"kind":"reserved","workspaceId":bootstrap["workspaceId"],
            "runId":bootstrap["runId"],"parentSessionId":parent,
            "rootAssignmentId":bootstrap["rootAssignmentId"],
            "bootstrapConfigurationDigest":bootstrap["bootstrapConfigurationDigest"]
        }});
        budget.json(&reserved)?;
        let draft = consumed(source, budget)?;
        drafts.admit(source, draft, &reserved, expected, budget)?;
        expected
            .entry(at)
            .or_default()
            .push(insertion(PARENT, parent, reserved.clone())?);

        // Start with the reservation. A new generation replaces the last
        // attached generation, even if intervening unrelated proofs were pruned.
        let mut value = reserved.clone();
        let mut previous = &source.origin;
        let mut prepared = (at <= through).then(|| value.clone());
        let history = starts.remove(parent).unwrap_or_default();
        for (&seq, runtime) in &history {
            if seq <= at {
                return None;
            }
            let next = attached(&reserved, runtime, budget)?;
            drafts.attach(runtime, parent, &value, &next)?;
            let change = replace(PARENT, parent, value, next.clone())?;
            expected.entry(seq).or_default().push(change);
            if seq <= through {
                prepared = Some(next.clone());
            }
            value = next;
            previous = &runtime.origin;
        }
        let installed = current.remove(parent)?;
        if installed.origin != *previous || installed.committed != value {
            return None;
        }
        if let Some(body) = prepared {
            let prior = earlier.remove(parent)?;
            if prior.run != source.key || prior.committed != body {
                return None;
            }
        }
        if source.key == selection.before.run["key"] {
            producer(&history, through, preparation, selection)?;
            first = Some(*history.first_key_value()?.1);
        }
    }
    if !starts.is_empty() || !earlier.is_empty() || !current.is_empty() {
        return None;
    }
    drafts.finish(expected, budget)?;
    first
}
