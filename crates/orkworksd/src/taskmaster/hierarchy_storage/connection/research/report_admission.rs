//! The publishing run predates its runtimes, proposals and reports. Rebuild
//! its two initial controls and their charges independently of today's run
//! version. Other runs supply their own immutable seeds, not this profile.
use super::super::super::{accounting::Charge, domain, ledger::sequence};
use super::{insertion, BTreeMap, Budget, CustodyRow, ResearchPreparation, Selection, Value};
use crate::taskmaster::root_bootstrap::wire::{exact, id, number};
use serde_json::json;

#[derive(Default)]
pub(super) struct Admissions<'a> {
    seeds: BTreeMap<&'a str, u64>,
    parents: BTreeMap<&'a str, u64>,
}

impl<'a> Admissions<'a> {
    pub(super) fn record(&mut self, row: &'a CustodyRow, seq: u64) -> Option<()> {
        // SQLite key order is independent of startup order. The parent
        // replay checks each row against its original root and proof.
        if row.table == "research_runtime_attachments" && row.key["kind"] == "parent" {
            self.parents
                .entry(id(&row.key["runId"]).ok()?)
                .and_modify(|at| *at = (*at).min(seq))
                .or_insert(seq);
        }
        if row.table != "run_states" {
            return Some(());
        }
        let run = id(&row.key["runId"]).ok()?;
        let (epoch, number) = run.split_once('-')?;
        if epoch.len() != 64
            || !epoch
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || number.starts_with('0')
            || !number.bytes().all(|b| b.is_ascii_digit())
            || number.parse::<i64>().ok()? <= 0
            || self.seeds.insert(run, seq).is_some()
        {
            return None;
        }
        Some(())
    }

    pub(super) fn require_producer(
        &self,
        selection: &Selection<'_>,
        history: &super::History,
        expected: &mut BTreeMap<u64, Vec<Value>>,
        budget: &mut Budget,
    ) -> Option<()> {
        let root = selection.before.root;
        let at = *self.seeds.get(root["runId"].as_str()?)?;
        for row in history
            .runtimes
            .iter()
            .chain(&history.inputs)
            .flat_map(|p| &p.entries)
        {
            if sequence(&row["value"]["lastCommit"])? <= at {
                return None;
            }
        }
        let changes = controls(root, budget)?;
        expected.insert(at, changes).is_none().then_some(())
    }

    // Each original object has exactly one direct insertion through H.
    pub(super) fn precedes(&self, object: &Value, at: u64) -> Option<()> {
        let identity = &object["identity"];
        let owner = match object["kind"].as_str()? {
            "research-report" => {
                if *self.parents.get(identity["runId"].as_str()?)? >= at {
                    return None;
                }
                identity
            }
            "assignment-evaluation" => &identity["assignmentIdentity"],
            _ => return Some(()),
        };
        (*self.seeds.get(owner["runId"].as_str()?)? < at).then_some(())
    }
}

// A mutable selector keeps its own link. The physical controls pass
// checks that link and the exact body against its last direct write.
pub(super) fn selector_link<'a>(
    row: &'a Value,
    prep: &ResearchPreparation,
    key: &Value,
    budget: &mut Budget,
) -> Option<&'a Value> {
    budget.observe()?;
    budget.json(row)?;
    exact(row, "table key value").ok()?;
    let value = &row["value"];
    exact(value, "schemaVersion body lastCommit").ok()?;
    if row["table"] != "research_lifecycle_state"
        || row["key"] != *key
        || value["schemaVersion"] != 1
    {
        return None;
    }
    let inventory = prep.inventory.as_ref()?;
    let prior = inventory
        .retained
        .rows
        .iter()
        .flat_map(|p| &p.entries)
        .find(|r| r.table == "research_lifecycle_state" && r.key == *key)?;
    exact(&prior.committed, "schemaVersion body").ok()?;
    let link = &value["lastCommit"];
    if prior.committed["schemaVersion"] != 1
        || prior.run != *key
        || (sequence(link)? <= sequence(&inventory.view.predecessor)?
            && value["body"] != prior.committed["body"])
    {
        return None;
    }
    // A proof gap can hide a replacement, never a decrease of the
    // summary counter. Invalidating a summary leaves the counter intact.
    let version = |body: &Value| {
        exact(body, "schemaVersion run summaryVersion completedResearchPlan currentSummary pendingStageContinue finishDisposition").ok()?;
        if body["schemaVersion"] != 1 || body["run"] != *key || !body["finishDisposition"].is_null()
        {
            return None;
        }
        number(&body["summaryVersion"], 0, 64).ok()
    };
    (version(&prior.committed["body"])? <= version(&value["body"])?).then_some(link)
}

// Derive the first input pointer from the selected root independently of
// the historical seed and the run's mutable current input.
fn initial_control(root: &Value, budget: &mut Budget) -> Option<Value> {
    let input = json!({
        "schemaVersion": 1,
        "workspaceId": root["workspaceId"],
        "runId": root["runId"],
        "preparationRevision": 1,
        "inputRevision": 1,
        "goalDigest": root["goalDigest"],
        "bootstrapConfigurationDigest": root["bootstrapConfigurationDigest"],
        "decision": null,
        "records": []
    });
    budget.json(&input)?;
    let hash = domain("orkworks.preparation-input.v1", &input).ok()?;
    Some(json!({"schemaVersion": 1, "body": {
        "schemaVersion": 1,
        "profile": "single-task-retained-file-research-prefix-v1",
        "workspaceId": root["workspaceId"],
        "runId": root["runId"],
        "parentSessionId": root["parentSessionId"],
        "runDefinitionDigest": root["runDefinitionDigest"],
        "bootstrapConfigurationDigest": root["bootstrapConfigurationDigest"],
        "repositoryBindingDigest": root["repositoryBindingDigest"],
        "sourceWorktreeBindingDigest": root["sourceWorktreeBindingDigest"],
        "runVersion": 1,
        "state": "assessing",
        "currentInput": {
            "workspaceId": root["workspaceId"],
            "runId": root["runId"],
            "preparationRevision": 1,
            "inputRevision": 1,
            "inputDigest": hash
        },
        "planReferences": [],
        "currentPlan": null,
        "pendingPlan": null,
        "parentRuntime": null,
        "blockers": [],
        "stageContinueRequired": false,
        "pendingClarification": null,
        "pauseReason": null,
        "resumeTarget": null
    }}))
}

fn controls(root: &Value, budget: &mut Budget) -> Option<Vec<Value>> {
    let key = json!({"workspaceId": root["workspaceId"], "runId": root["runId"]});
    let run = initial_control(root, budget)?;
    let selector = json!({"schemaVersion": 1, "body": {
        "schemaVersion": 1,
        "run": key,
        "summaryVersion": 0,
        "completedResearchPlan": null,
        "currentSummary": null,
        "pendingStageContinue": null,
        "finishDisposition": null
    }});
    let mut charge = Charge::default();
    let mut effects = Vec::new();
    for (table, body) in [
        ("research_run_controls", run),
        ("research_lifecycle_state", selector),
    ] {
        charge.record(&key, None, &body)?;
        budget.json(&body)?;
        effects.push(insertion(table, &key, body)?);
    }
    let owner = json!({"kind":"run","workspaceId":root["workspaceId"],"runId":root["runId"]});
    for (resource, used) in [
        (
            "child-control-retained-bytes",
            charge.apply(0, 8 * 1024 * 1024)?,
        ),
        ("report-retained-bytes", 0),
    ] {
        let quota = json!({"owner":owner,"resource":resource});
        effects.push(insertion(
            "quota_usage",
            &quota,
            json!({"used":used.to_string(),"reserved":"0"}),
        )?);
    }
    for effect in &effects {
        budget.json(&effect["key"])?;
    }
    Some(effects)
}
