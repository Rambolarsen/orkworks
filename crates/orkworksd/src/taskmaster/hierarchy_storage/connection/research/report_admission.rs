//! Reconstruct the first controls, fresh quotas and summary of each
//! admitted research root, including runs other than the publisher.
use super::super::super::{
    accounting::Charge,
    domain,
    ledger::sequence,
    prepared::{self, replace, SummaryUsage},
    proof::ASSIGNMENT_RESOURCES as SUBJECT,
};
use super::{
    insertion, parent::Initial, BTreeMap, Budget, CustodyRow, ResearchPreparation, Selection, Value,
};
use crate::taskmaster::root_bootstrap::wire::{exact, id, number};
use serde_json::json;

// Captured at the original research admission's immediate predecessor.
// The caller must qualify the profile and the supplied snapshot.
pub(in super::super::super) struct Before {
    pub(in super::super::super) run: Value,
    pub(in super::super::super) summary: SummaryUsage,
    pub(in super::super::super) workspace_control: u64,
}

#[derive(Default)]
pub(super) struct Admissions<'a> {
    sources: Vec<&'a CustodyRow>,
    summaries: usize,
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
        if row.table == "root_preparations" {
            self.sources.push(row);
        }
        if row.table == "summary_state" && row.key["kind"] == "root" {
            self.summaries += 1;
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

    pub(super) fn require(
        &self,
        selection: &Selection<'_>,
        history: &super::History,
        snapshots: &BTreeMap<u64, Before>,
        expected: &mut BTreeMap<u64, Vec<Value>>,
        budget: &mut Budget,
    ) -> Option<Initial> {
        let root = selection.before.root;
        let at = *self.seeds.get(root["runId"].as_str()?)?;
        if snapshots.len() != self.seeds.len()
            || self.sources.len() != snapshots.len()
            || self.summaries != snapshots.len()
        {
            return None;
        }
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
        let mut initial = None;
        for source in &self.sources {
            let seq = sequence(&source.origin)?;
            let before = snapshots.get(&seq)?;
            budget.observe()?;
            budget.json(&before.run)?;
            budget.json(&before.summary.predecessor)?;
            if before.run != source.key
                || *self.seeds.get(source.key["runId"].as_str()?)? != seq
                || (seq == at && source.committed["runDefinition"] != *root)
            {
                return None;
            }
            let (changes, admitted) = before.effects(source, budget)?;
            if seq == at {
                initial = Some(admitted);
            }
            if expected.insert(seq, changes).is_some() {
                return None;
            }
        }
        initial
    }

    // Each original object has exactly one direct insertion through H.
    pub(super) fn precedes(&self, object: &Value, at: u64, attached: u64) -> Option<()> {
        let identity = &object["identity"];
        let owner = match object["kind"].as_str()? {
            "research-report" => {
                if *self.parents.get(identity["runId"].as_str()?)? >= at {
                    return None;
                }
                identity
            }
            "assignment-evaluation" | "assignment-result" | "assignment-result-candidate" => {
                let assignment = &identity["assignmentIdentity"];
                // Custody admits only the one frozen child in this prefix.
                if assignment["kind"] == "child" && attached >= at {
                    return None;
                }
                assignment
            }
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

const CONTROL: &str = "child-control-retained-bytes";
const SOURCE: &str = "child-source-retained-bytes";
const REPORT: &str = "report-retained-bytes";

pub(in super::super::super) fn admission_quota(key: &Value) -> bool {
    let owner = &key["owner"];
    if owner["kind"] == "assignment" {
        return true;
    }
    let Some(resource) = key["resource"].as_str() else {
        return false;
    };
    match owner["kind"].as_str() {
        Some("workspace") => resource == SOURCE || prepared::summary_cap(resource).is_some(),
        Some("run") => SUBJECT.contains(&resource) || matches!(resource, CONTROL | REPORT | SOURCE),
        _ => false,
    }
}

fn counters(used: u64) -> Value {
    json!({"used":used.to_string(),"reserved":"0"})
}

fn fresh(owner: &Value, resource: &str, used: u64) -> Option<Value> {
    let key = json!({"owner":owner,"resource":resource});
    insertion("quota_usage", &key, counters(used))
}

// The two preparation rows are already reconstructed by the draft replay.
pub(super) fn initialize(
    workspace: &str,
    expected: &mut Vec<Value>,
    budget: &mut Budget,
) -> Option<()> {
    let owner = json!({"kind":"workspace","workspaceId":workspace});
    for resource in SUBJECT.into_iter().chain([
        CONTROL,
        SOURCE,
        REPORT,
        prepared::COUNT,
        prepared::ROWS,
        prepared::LINEAGE,
        "summary-pending-count",
    ]) {
        let change = fresh(&owner, resource, 0)?;
        budget.json(&change)?;
        expected.push(change);
    }
    Some(())
}

impl Before {
    fn effects(&self, source: &CustodyRow, budget: &mut Budget) -> Option<(Vec<Value>, Initial)> {
        let root = &source.committed["runDefinition"];
        let key = &source.key;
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
            ("research_run_controls", run.clone()),
            ("research_lifecycle_state", selector),
        ] {
            charge.record(key, None, &body)?;
            budget.json(&body)?;
            effects.push(insertion(table, key, body)?);
        }
        let identity = &source.committed["receipt"]["rootAssignmentIdentity"];
        let assignment = json!({"kind":"assignment","assignmentIdentity":identity});
        let owner = json!({"kind":"run","workspaceId":key["workspaceId"],"runId":key["runId"]});
        for resource in SUBJECT {
            effects.push(fresh(&owner, resource, 0)?);
            effects.push(fresh(&assignment, resource, 0)?);
        }
        effects.push(fresh(&owner, SOURCE, 0)?);
        effects.push(fresh(&owner, REPORT, 0)?);
        let initial = Initial {
            run,
            used: charge.apply(0, 8 * 1024 * 1024)?,
            workspace: charge.apply(self.workspace_control, 64 * 1024 * 1024)?,
        };
        effects.push(fresh(&owner, CONTROL, initial.used)?);
        let workspace = json!({"kind":"workspace","workspaceId":key["workspaceId"]});
        effects.push(replace(
            "quota_usage",
            &json!({"owner":workspace,"resource":CONTROL}),
            counters(self.workspace_control),
            counters(initial.workspace),
        )?);
        let bootstrap = &source.committed["bootstrap"];
        budget.json(&bootstrap["assignment"]["criteria"])?;
        budget.json(&bootstrap["rubric"])?;
        self.summary.append_initial(
            identity,
            &bootstrap["assignment"]["criteria"],
            &bootstrap["rubric"],
            &mut effects,
        )?;
        for effect in &effects {
            budget.json(effect)?;
        }
        Some((effects, initial))
    }
}
