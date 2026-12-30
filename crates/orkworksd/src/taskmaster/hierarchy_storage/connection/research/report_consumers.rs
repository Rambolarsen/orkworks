//! Supplied local preselection ranges at one predecessor. The reader owns
//! physical completeness, plan dispositions and proof resolution. This join
//! neither classifies non-collecting tasks nor grants publication authority.
use super::{
    commit, digest,
    discovery::{traverse, Budget, Page, View},
    exact, id, identity, number,
    prepared::advance,
    ResearchPreparation,
};
use crate::taskmaster::root_bootstrap::wire::canonical;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub(super) struct Consumers {
    // Independent source rows and lookup results, scoped to the producer run.
    pub(super) collections: Vec<Page<Value>>,
    pub(super) expectations: Vec<Page<Value>>,
    pub(super) by_collection: Vec<Page<Value>>,
    pub(super) collecting: Vec<Page<Value>>,
    pub(super) by_stream: Vec<Page<(Value, Value)>>, // (resolved stream, task)
}

fn at_view(origin: &Value, view: &View) -> Option<()> {
    commit(origin).ok()?;
    let sequence = |c: &Value| c["commitSequence"].as_str()?.parse::<u64>().ok();
    let h = &view.predecessor;
    (origin["storageEpoch"] == h["storageEpoch"]
        && (origin == h || sequence(origin)? < sequence(h)?))
    .then_some(())
}

fn control<'a>(row: &'a Value, table: &str, view: &View) -> Option<&'a Value> {
    exact(row, "table key value").ok()?;
    let value = &row["value"];
    exact(value, "schemaVersion body lastCommit").ok()?;
    at_view(&value["lastCommit"], view)?;
    (row["table"] == table
        && value["schemaVersion"] == 1
        && value["body"]["schemaVersion"] == 1
        && canonical(value).ok()?.len() <= 16 * 1024)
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
        commit(&view.predecessor).ok()?;
        at_view(&preparation.commit, view)?;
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
