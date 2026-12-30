//! Local membership at one predecessor and first selection. The reader owns
//! physical completeness and proof resolution. Selection also checks every
//! retained proposal against the preparation inventory.
use super::{
    digest,
    discovery::{traverse, Budget, Page, View},
    exact,
    first_report_codec::{input::Before, Binding},
    id, identity,
    ledger::{add_link, sequence},
    number,
    prepared::{advance, replace},
    report_coverage::Proposal,
    ResearchPreparation,
};
use crate::taskmaster::root_bootstrap::wire::canonical;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[path = "report_proofs.rs"]
pub(super) mod proofs;

pub(super) struct Consumers {
    // Independent source rows and lookup results, scoped to the producer run.
    pub(super) collections: Vec<Page<Value>>,
    pub(super) expectations: Vec<Page<Value>>,
    pub(super) by_collection: Vec<Page<Value>>,
    pub(super) collecting: Vec<Page<Value>>,
    pub(super) by_stream: Vec<Page<(Value, Value)>>, // (resolved stream, task)
}

pub(super) struct Selection<'a> {
    pub(super) before: Before<'a>,
    pub(super) input: &'a Value,
    pub(super) run: &'a Value,
    pub(super) collection: &'a Value,
    pub(super) expectation: &'a Value,
}

pub(super) struct LocalChanges<'a> {
    pub(super) changes: [Value; 4],
    view: View,
    proposals: Vec<Proposal<'a>>,
    // The mutable before-images were resolved at H, possibly at three
    // different origins. The new input has no before-image.
    prior: [Value; 3],
}

impl Consumers {
    // Return the four local commitments together, in table order. The reader
    // still owes all other effects, the original proofs and a complete history.
    pub(super) fn selection_changes<'a>(
        &'a self,
        preparation: &'a ResearchPreparation,
        report: &Binding,
        selected: &Selection<'a>,
        budget: &mut Budget,
    ) -> Option<LocalChanges<'a>> {
        let before = &selected.before;
        let plan = &preparation.approved.plan;
        if *before.assignment != preparation.source
            || plan["planDefinitionDigest"] != before.assignment["plan"]["planDefinitionDigest"]
            || plan["parentPlanBinding"]["runDefinitionDigest"]
                != before.root["runDefinitionDigest"]
        {
            return None;
        }
        let [input, run] = report.input_changes(before, selected.input, selected.run)?;
        let view = View {
            workspace: preparation.workspace_id.clone(),
            predecessor: before.header.clone(),
        };
        let (collection, expectation) = self.local_pair(preparation, &view, budget)?;

        let origins = check_origins(preparation, before, collection, expectation)?;
        let proposals = self.check_plan_coverage(preparation, before, origins, budget)?;

        let mut group = collection["value"]["body"].clone();
        group["collectionVersion"] = advance(&group["collectionVersion"])?;
        let mut task = expectation["value"]["body"].clone();
        task["expectationVersion"] = advance(&task["expectationVersion"])?;
        task["selectedReport"] = report.source.clone();

        // input_changes already compared this link with the bound report.
        let origin = &selected.input["value"]["lastCommit"];
        let changes = [
            replacement(collection, selected.collection, group, origin)?,
            input,
            replacement(expectation, selected.expectation, task, origin)?,
            run,
        ];
        let prior =
            [collection, expectation, before.run].map(|row| row["value"]["lastCommit"].clone());
        Some(LocalChanges {
            changes,
            view,
            prior,
            proposals,
        })
    }
}

// Two independently valid ranges can disagree about a single commit.
// Register these links together before comparing their positions.
fn check_origins<'a>(
    preparation: &'a ResearchPreparation,
    before: &Before<'a>,
    collection: &'a Value,
    expectation: &'a Value,
) -> Option<BTreeMap<u64, &'a Value>> {
    let h = before.header;
    let mut links = BTreeMap::from([(sequence(h)?, h)]);
    add_link(&mut links, h, &before.assessment["value"]["lastCommit"])?;
    add_link(&mut links, h, &preparation.approved.plan_commit)?;
    let reserved = add_link(&mut links, h, &preparation.reservation_commit)?;
    let prepared = add_link(&mut links, h, &preparation.commit)?;
    let task = add_link(&mut links, h, &expectation["value"]["lastCommit"])?;
    let group = add_link(&mut links, h, &collection["value"]["lastCommit"])?;
    let run = add_link(&mut links, h, &before.run["value"]["lastCommit"])?;

    // Preparation advanced the allocated run once. Spawn intent and actual
    // spawn must then advance it separately, at most once per commit. This
    // arithmetic cannot prove what happened in the intervening commits.
    let controls = &preparation.authorization["body"]["intent"]["controls"];
    let allocated = &controls["run"]["value"]["body"]["runVersion"];
    let prepared_version = advance(allocated)?.as_u64()?;
    let delta = before.run["value"]["body"]["runVersion"]
        .as_u64()?
        .checked_sub(prepared_version)?;
    if !(2..=run.checked_sub(prepared)?).contains(&delta) {
        return None;
    }
    // Binding the reservation changed the expectation, collection and run.
    (reserved < prepared && reserved <= task && task <= group && group <= run).then_some(links)
}

fn replacement(prior: &Value, actual: &Value, body: Value, origin: &Value) -> Option<Value> {
    let table = prior["table"].as_str()?;
    let key = &prior["key"];
    let value = json!({"schemaVersion":1,"body":body,"lastCommit":origin});
    if *actual != json!({"table":table,"key":key,"value":value}) {
        return None;
    }
    bounded(actual)?;
    replace(
        table,
        key,
        json!({"schemaVersion":1,"body":prior["value"]["body"]}),
        json!({"schemaVersion":1,"body":body}),
    )
}

fn bounded(row: &Value) -> Option<()> {
    let wrapper = json!({"key":row["key"], "value":row["value"]});
    (canonical(&wrapper).ok()?.len() <= 16 * 1024).then_some(())
}

fn retained(origin: &Value, at: &Value) -> Option<()> {
    let seq = sequence(origin)?;
    let latest = sequence(at)?;
    (origin["storageEpoch"] == at["storageEpoch"] && (origin == at || seq < latest)).then_some(())
}

fn control<'a>(row: &'a Value, table: &str, view: &View) -> Option<&'a Value> {
    exact(row, "table key value").ok()?;
    let value = &row["value"];
    exact(value, "schemaVersion body lastCommit").ok()?;
    retained(&value["lastCommit"], &view.predecessor)?;
    bounded(row)?;
    (row["table"] == table && value["schemaVersion"] == 1 && value["body"]["schemaVersion"] == 1)
        .then_some(&value["body"])
}

fn singleton<'a, T: serde::Serialize>(
    pages: &'a [Page<T>],
    view: &View,
    budget: &mut Budget,
) -> Option<&'a T> {
    let mut found = None;
    traverse(pages, view, budget, |row, b| {
        b.json(row)?;
        found.replace(row).is_none().then_some(())
    })?;
    found
}

impl Consumers {
    pub(super) fn local_pair(
        &self,
        preparation: &ResearchPreparation,
        view: &View,
        budget: &mut Budget,
    ) -> Option<(&Value, &Value)> {
        let intent = &preparation.authorization["body"]["intent"];
        let owner = &preparation.frozen;
        identity(owner).ok()?;
        retained(&preparation.commit, &view.predecessor)?;
        if view.workspace != preparation.workspace_id
            || owner["workspaceId"] != view.workspace
            || !preparation.matches_reservation(intent)
            || !preparation.matches_sources(intent)
        {
            return None;
        }
        let task = &preparation.reservation_key;
        let run = json!({"workspaceId":owner["workspaceId"],"runId":owner["runId"]});
        let collection = singleton(&self.collections, view, budget)?;
        let body = control(collection, "research_collections", view)?;
        exact(
            body,
            "schemaVersion workspaceId runId collectionVersion active task",
        )
        .ok()?;
        advance(&body["collectionVersion"])?;
        if collection["key"] != run
            || body["workspaceId"] != run["workspaceId"]
            || body["runId"] != run["runId"]
            || body["active"] != true
            || body["task"] != *task
            || singleton(&self.collecting, view, budget)? != task
        {
            return None;
        }

        let (stream, indexed_task) = singleton(&self.by_stream, view, budget)?;
        let mut expected = task.clone();
        for field in ["reservationId", "childSessionId", "configurationDigest"] {
            expected[field] = owner[field].clone();
        }
        if *stream != expected || indexed_task != task {
            return None;
        }

        let mut tasks = BTreeSet::new();
        traverse(&self.by_collection, view, budget, |key, b| {
            b.json(key)?;
            // The owned canonical lookup copy counts separately from the read.
            b.json(key)?;
            tasks.insert(canonical(key).ok()?).then_some(())
        })?;
        let mut selected = None;
        traverse(&self.expectations, view, budget, |row, b| {
            b.json(row)?;
            let body = control(row, "research_expectations", view)?;
            let key = &row["key"];
            b.json(key)?;
            if !tasks.remove(&canonical(key).ok()?) {
                return None;
            }
            validate_expectation(body, key, &run)?;
            if key == task {
                advance(&body["expectationVersion"])?;
                if body["collecting"] != true
                    || ["configuration", "scope", "reservation"]
                        .iter()
                        .any(|&k| body[k] != preparation.source[k])
                {
                    return None;
                }
                selected = Some(row);
            } else if body["collecting"] != false || !body["reservation"].is_null() {
                // A second reserved task needs its own source and stream resolution.
                return None;
            }
            Some(())
        })?;
        tasks.is_empty().then_some((collection, selected?))
    }
}

fn validate_expectation(body: &Value, task: &Value, run: &Value) -> Option<()> {
    exact(body,"schemaVersion task collection collecting configuration scope reservation selectedReport expectationVersion").ok()?;
    exact(task, "workspaceId runId planId planRevision taskId").ok()?;
    id(&task["planId"]).ok()?;
    id(&task["taskId"]).ok()?;
    number(&task["planRevision"], 1, 64).ok()?;
    number(&body["expectationVersion"], 1, i32::MAX as u64).ok()?;
    let cfg = &body["configuration"];
    let scope = &body["scope"];
    exact(cfg, "task configurationId configurationDigest").ok()?;
    exact(scope, "task scopeDigest").ok()?;
    id(&cfg["configurationId"]).ok()?;
    digest(&cfg["configurationDigest"]).ok()?;
    digest(&scope["scopeDigest"]).ok()?;
    (body["task"] == *task
        && cfg["task"] == *task
        && scope["task"] == *task
        && body["collection"] == *run
        && task["workspaceId"] == run["workspaceId"]
        && task["runId"] == run["runId"]
        && body["selectedReport"].is_null())
    .then_some(())
}

#[cfg(test)]
#[path = "report_consumers_tests.rs"]
mod tests;
