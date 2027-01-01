//! Original local membership in the direct input proofs. In this prefix
//! a new proposal supersedes only an unapproved, unreserved predecessor.
//! The command owner still owes full effects, authority and physical coverage.
use super::super::super::{
    accounting::LaunchCharges,
    exact,
    first_report_codec::input::{advance_run, history::RetiredTask},
    ledger::sequence,
    number,
    prepared::{advance, replace},
    proof::insertion,
    report_coverage::Proposal,
};
use super::super::LocalChanges;
use super::{Budget, History, ResearchPreparation, Value};
use serde_json::json;
use std::collections::BTreeMap;

const COLLECTION: &str = "research_collections";
const EXPECTATION: &str = "research_expectations";
const PLAN: &str = "research_plan_controls";
const TASK: &str = "research_task_controls";

fn control(body: Value) -> Value {
    json!({"schemaVersion":1,"body":body})
}

impl Proposal<'_> {
    fn revision(&self) -> Option<u64> {
        let binding = &self.source.committed["body"]["parentPlanBinding"];
        number(&binding["preparationRevision"], 2, 63).ok()
    }

    fn initial_expectation(&self) -> Value {
        let mut body = self.expectation["value"]["body"].clone();
        body["collecting"] = json!(true);
        body["expectationVersion"] = json!(1);
        body["reservation"] = Value::Null;
        control(body)
    }

    fn proposed(&self) -> Value {
        control(
            json!({"schemaVersion":1, "plan":self.control.key, "planVersion":1,
            "status":"proposed","latestApproval":null,"task":self.expectation["key"],"replaces":null}),
        )
    }

    fn inserts(&self, seq: u64, charges: &mut LaunchCharges) -> Option<Vec<Value>> {
        let source = self.source;
        let task = &self.expectation["key"];
        let pending = control(json!({"schemaVersion":1,"task":task,"taskVersion":1,
            "status":"pending","reservation":null,"coordinationResult":null}));
        Some(vec![
            insertion(source.table, &source.key, source.committed.clone())?,
            charges.insert(seq, PLAN, &self.control.key, self.proposed())?,
            charges.insert(seq, TASK, task, pending)?,
            charges.insert(seq, EXPECTATION, task, self.initial_expectation())?,
        ])
    }

    fn retire(&self, origin: &Value, changes: &mut Vec<Value>) -> Option<()> {
        let value = &self.expectation["value"];
        if value["lastCommit"] != *origin
            || value["body"]["expectationVersion"] != 2
            || self.control.committed["body"]["planVersion"] != 2
        {
            return None;
        }
        changes.push(replace(
            PLAN,
            &self.control.key,
            self.proposed(),
            self.control.committed.clone(),
        )?);
        changes.push(replace(
            EXPECTATION,
            &self.expectation["key"],
            self.initial_expectation(),
            control(value["body"].clone()),
        )?);
        Some(())
    }
}

// Earlier assessments retain their own source set up to, but excluding, the
// next submission. Never validate them with the current child's assignment.
pub(super) fn retired_inputs<'a>(plans: &[Proposal<'a>]) -> Option<BTreeMap<u64, RetiredTask<'a>>> {
    let mut inputs = BTreeMap::new();
    for pair in plans.windows(2) {
        let start = pair[0].revision()?;
        let end = pair[1].revision()?;
        let scope = pair[0].scope?;
        let expectation = &pair[0].expectation["value"]["body"];
        exact(&scope.key, "kind identity").ok()?;
        exact(&scope.committed, "body digest").ok()?;
        if end <= start || scope.committed["digest"] != expectation["scope"]["scopeDigest"] {
            return None;
        }
        let task = RetiredTask {
            scope: &scope.committed["body"],
            expectation,
        };
        for n in start..end {
            inputs.insert(n, task);
        }
    }
    Some(inputs)
}

// The input pages and ordered proposal owners have already been checked and
// charged. Derive the changes independently of the supplied manifests.
pub(super) fn required(
    p: &ResearchPreparation,
    local: &LocalChanges<'_>,
    history: &History,
    charges: &mut LaunchCharges,
    budget: &mut Budget,
) -> Option<BTreeMap<u64, Vec<Value>>> {
    let inputs: BTreeMap<_, _> = history
        .inputs
        .iter()
        .flat_map(|p| &p.entries)
        .map(|r| Some((r["key"]["preparationRevision"].as_u64()?, &r["value"])))
        .collect::<Option<_>>()?;
    let mut expected = BTreeMap::new();
    let run = &local.changes[0]["key"];
    let mut collection = None;
    let mut previous = 1;
    for (i, item) in local.proposals.iter().enumerate() {
        let binding = &item.source.committed["body"]["parentPlanBinding"];
        let input = inputs.get(&item.revision()?)?;
        let origin = &input["lastCommit"];
        let seq = sequence(origin)?;
        let task = &item.expectation["key"];
        if seq <= previous
            || input["body"]["inputDigest"] != binding["inputDigest"]
            || input["body"]["decision"]["scope"] != item.expectation["value"]["body"]["scope"]
            || !item.control.committed["body"]["replaces"].is_null()
        {
            return None;
        }
        let mut effects = item.inserts(seq, charges)?;
        let new = control(json!({"schemaVersion":1, "workspaceId":run["workspaceId"],
            "runId":run["runId"],"active":true,"task":task,"collectionVersion":i+1}));
        let retarget = if let Some(old) = collection.replace(new.clone()) {
            local.proposals[i - 1].retire(origin, &mut effects)?;
            replace(COLLECTION, run, old, new)?
        } else {
            charges.insert(seq, COLLECTION, run, new)?
        };
        effects.push(retarget);
        expected.insert(seq, effects);
        previous = seq;
    }
    let current = local.proposals.last()?;
    let reserved = sequence(&p.reservation_commit)?;
    if previous != sequence(&p.approved.plan_commit)?
        || previous >= reserved
        || local.prior[0] != p.reservation_commit
        || local.prior[1] != p.reservation_commit
        || current.expectation["value"]["body"]["expectationVersion"] != 2
    {
        return None;
    }
    let old = collection?;
    let mut bound = old.clone();
    bound["body"]["collectionVersion"] = json!(local.proposals.len() + 1);
    expected.insert(
        reserved,
        vec![
            insertion(
                "research_reservations",
                &p.reservation_key,
                control(p.reservation.clone()),
            )?,
            charges.replace(reserved, COLLECTION, run, old, bound)?,
            charges.replace(
                reserved,
                EXPECTATION,
                &current.expectation["key"],
                current.initial_expectation(),
                control(current.expectation["value"]["body"].clone()),
            )?,
        ],
    );
    for change in expected.values().flatten() {
        budget.json(&change["key"])?;
    }
    Some(expected)
}

// Derive both run transitions from admission, the original runtime and
// input 2. Neither the later reservation nor two matching digests can
// establish the state on which the parent made its first proposal.
pub(super) fn activation(
    p: &ResearchPreparation,
    current: &Proposal<'_>,
    history: &History,
    started: Value,
    changes: &mut BTreeMap<u64, Vec<Value>>,
    charges: &mut LaunchCharges,
    budget: &mut Budget,
) -> Option<()> {
    budget.json(&p.history.run_before)?;
    let active = &p.approved.activated;
    let plan = &current.control.key;
    let input = history
        .inputs
        .iter()
        .flat_map(|page| &page.entries)
        .find(|row| row["value"]["lastCommit"] == p.approved.plan_commit)?;
    let key = json!({"workspaceId":p.workspace_id, "runId":p.frozen["runId"]});
    let parent = &started["body"]["parentRuntime"];
    if active["planVersion"] != 2
        || !active["replaces"].is_null()
        || current.revision()? != 2
        || input["value"]["producer"] != *parent
        || *parent != p.authorization["body"]["intent"]["authority"]["parentRuntime"]
    {
        return None;
    }
    let mut proposed = advance_run(&started["body"], &input["key"], &input["value"])?;
    proposed["state"] = json!("awaiting_research_approval");
    proposed["planReferences"] = json!([plan]);
    proposed["pendingPlan"] = plan.clone();
    let mut approved = proposed.clone();
    approved["runVersion"] = advance(&proposed["runVersion"])?;
    approved["state"] = json!("researching");
    approved["currentPlan"] = plan.clone();
    approved["pendingPlan"] = Value::Null;
    if approved != p.history.run_before[0] {
        return None;
    }
    budget.json(plan)?;
    budget.json(&key)?;
    budget.json(&proposed)?;
    let pending = sequence(&p.approved.plan_commit)?;
    let mut assessment = input["value"].clone();
    assessment.as_object_mut()?.remove("lastCommit")?;
    let proposal = control(proposed);
    changes.get_mut(&pending)?.extend([
        charges.insert(
            pending,
            "research_control_inputs",
            &input["key"],
            assessment,
        )?,
        charges.replace(
            pending,
            "research_run_controls",
            &key,
            started,
            proposal.clone(),
        )?,
    ]);
    let seq = sequence(&p.approved.approval["lastCommit"])?;
    changes.entry(seq).or_default().extend([
        charges.replace(seq, PLAN, plan, current.proposed(), control(active.clone()))?,
        charges.replace(
            seq,
            "research_run_controls",
            &key,
            proposal,
            control(approved),
        )?,
    ]);
    Some(())
}

// A second occurrence of these keys cannot repair a missing change.
// The active task and plan have separate approval and launch transitions.
pub(super) fn contradicts(
    p: &ResearchPreparation,
    change: &Value,
    seq: u64,
    publication: u64,
) -> Option<bool> {
    let key = &change["key"];
    let run = &p.frozen["runId"];
    let table = change["table"].as_str()?;
    if p.conflicts_with_proposal(table, key) {
        return Some(true);
    }
    if table == "research_objects" {
        return Some(key["kind"] == "research-source-plan" && key["identity"]["runId"] == *run);
    }
    if table == "research_plan_approvals" && key["plan"]["runId"] == *run {
        return Some(
            seq <= sequence(&p.approved.plan_commit)?
                || seq == publication
                || key == &p.approved.key && seq != sequence(&p.approved.approval["lastCommit"])?,
        );
    }
    if table == "research_allocations" && key["task"]["runId"] == *run {
        return Some(key != &p.allocation_key || seq != sequence(&p.allocation_commit)?);
    }
    if key["runId"] != *run {
        return Some(false);
    }
    Some(match table {
        "research_reservations" => true,
        "research_launch_controls" => seq < sequence(&p.reservation_commit)? || seq == publication,
        COLLECTION => seq < publication,
        EXPECTATION => seq < publication || key != &p.reservation_key,
        PLAN | TASK => {
            let (active, first_change) = if table == PLAN {
                (&p.source["plan"], &p.approved.approval["lastCommit"])
            } else {
                (&p.reservation_key, &p.reservation_commit)
            };
            key != active
                || seq < sequence(first_change)?
                || seq == publication
                || change["beforeDigest"].is_null()
                || change["afterDigest"].is_null()
        }
        _ => false,
    })
}
