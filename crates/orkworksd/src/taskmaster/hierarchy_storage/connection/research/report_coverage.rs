//! Compare the local lookup results with the independent plan history captured
//! before preparation. Only unreserved, superseded proposals may precede the
//! current task here. A pending replacement needs a different input check.
use super::{
    digest,
    discovery::Budget,
    exact,
    first_report_codec::input::Before,
    ledger::{add_link, sequence},
    number,
    report_consumers::Consumers,
    retained::Row,
    ResearchPreparation,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn revision(key: &Value) -> Option<(&str, u64)> {
    Some((key["planId"].as_str()?, key["planRevision"].as_u64()?))
}

#[derive(Default)]
struct Owners<'a> {
    source: Option<&'a Row>,
    scope: Option<&'a Row>,
    plan: Option<&'a Row>,
    task: Option<&'a Row>,
    expectation: Option<&'a Row>,
}

// Borrow the already checked rows in submission order. Direct proof
// resolution must use the very same owners as selection.
pub(super) struct Proposal<'a> {
    pub(super) source: &'a Row,
    pub(super) scope: Option<&'a Row>,
    pub(super) control: &'a Row,
    pub(super) expectation: &'a Value,
}

impl ResearchPreparation {
    // In this prefix only the current task can have reached approval or
    // reservation. Check the full owner even when the short task ID is reused.
    pub(super) fn conflicts_with_proposal(&self, table: &str, key: &Value) -> bool {
        let (owner, expected) = match table {
            "research_plan_approvals" => (&key["plan"], &self.source["plan"]),
            "research_reservations" | "research_launch_controls" => (key, &self.reservation_key),
            "research_allocations" => (&key["task"], &self.reservation_key),
            _ => return false,
        };
        owner["runId"] == self.frozen["runId"] && owner != expected
    }
}

impl Consumers {
    // input_changes checked the ordered references and local_pair checked
    // both lookup directions. Neither alone can detect a shared omission.
    pub(super) fn check_plan_coverage<'a>(
        &'a self,
        preparation: &'a ResearchPreparation,
        before: &Before<'_>,
        mut origins: BTreeMap<u64, &'a Value>,
        budget: &mut Budget,
    ) -> Option<Vec<Proposal<'a>>> {
        let run = &before.run["value"]["body"];
        let plans = run["planReferences"].as_array()?;
        let intent = &preparation.authorization["body"]["intent"];
        let original = &intent["controls"]["run"]["value"]["body"];
        let inventory = preparation.inventory.as_ref()?;
        let predecessor = &inventory.view.predecessor;
        if !preparation.matches_authorization(intent)
            || inventory.view.workspace != preparation.workspace_id
            || *predecessor != intent["expectedCommit"]
            || predecessor["storageEpoch"] != preparation.commit["storageEpoch"]
            || sequence(predecessor)?.checked_add(1)? != sequence(&preparation.commit)?
            || !run["pendingPlan"].is_null()
            || !original["pendingPlan"].is_null()
            || original["planReferences"] != run["planReferences"]
            || original["currentPlan"] != run["currentPlan"]
            || plans.last()? != &run["currentPlan"]
        {
            return None;
        }

        // Charge every page, occurrence and end probe to this selection.
        // Reuse only borrowed rows below, without copying keys or re-reading.
        preparation.check_retained(inventory, budget)?;
        let mut owners = BTreeMap::new();
        for expectation in self.expectations.iter().flat_map(|page| &page.entries) {
            let key = revision(&expectation["key"])?;
            if owners
                .insert(key, (expectation, Owners::default()))
                .is_some()
            {
                return None;
            }
        }
        for row in inventory.retained.rows.iter().flat_map(|p| &p.entries) {
            if row.run["runId"] != run["runId"] {
                continue;
            }
            if preparation.conflicts_with_proposal(row.table, &row.key) {
                return None;
            }
            let slot = match row.table {
                "research_objects" if row.key["kind"] == "research-source-plan" => {
                    &mut owners.get_mut(&revision(&row.key["identity"])?)?.1.source
                }
                "research_objects" if row.key["kind"] == "research-source-scope" => {
                    let scope = &row.key["identity"];
                    let Some((expectation, owner)) = owners.get_mut(&revision(&scope["task"])?)
                    else {
                        continue;
                    };
                    if scope != &expectation["value"]["body"]["scope"] {
                        continue;
                    }
                    &mut owner.scope
                }
                "research_plan_controls" => &mut owners.get_mut(&revision(&row.key)?)?.1.plan,
                "research_task_controls" => &mut owners.get_mut(&revision(&row.key)?)?.1.task,
                "research_expectations" => &mut owners.get_mut(&revision(&row.key)?)?.1.expectation,
                _ => continue,
            };
            if slot.replace(row).is_some() {
                return None;
            }
        }
        // The next proposal retired its unreserved predecessor in the same
        // commit. Discovery order need not be submission order.
        let mut proposals = Vec::with_capacity(plans.len());
        let mut retired_at = 1; // initialization
        for reference in plans {
            let (expectation, rows) = owners.remove(&revision(reference)?)?;
            rows.check(reference, run, expectation)?;
            proposals.push(Proposal {
                source: rows.source?,
                scope: rows.scope,
                control: rows.plan?,
                expectation,
            });
            if reference != &run["currentPlan"] {
                let at = add_link(
                    &mut origins,
                    before.header,
                    &expectation["value"]["lastCommit"],
                )?;
                if at <= retired_at {
                    return None;
                }
                retired_at = at;
            }
        }
        (owners.is_empty()
            && (plans.len() == 1 || retired_at == sequence(&preparation.approved.plan_commit)?))
        .then_some(proposals)
    }
}

fn control<'a>(row: &'a Row, key: &Value, fields: &str) -> Option<&'a Value> {
    exact(&row.committed, "schemaVersion body").ok()?;
    let body = &row.committed["body"];
    exact(body, fields).ok()?;
    (row.key == *key && row.committed["schemaVersion"] == 1 && body["schemaVersion"] == 1)
        .then_some(body)
}

impl Owners<'_> {
    fn check(&self, reference: &Value, run: &Value, expectation: &Value) -> Option<()> {
        let source = self.source?;
        exact(&source.committed, "body digest").ok()?;
        let declared = ResearchPreparation::plan_task(&source.committed["body"], reference, run)?;
        let key = &expectation["key"];
        let body = &expectation["value"]["body"];
        let retained = self.expectation?;
        let config = &body["configuration"];
        let plan = control(
            self.plan?,
            reference,
            "schemaVersion plan planVersion status latestApproval task replaces",
        )?;
        let task = control(
            self.task?,
            key,
            "schemaVersion task taskVersion status reservation coordinationResult",
        )?;
        if source.key != json!({"kind":"research-source-plan","identity":reference})
            || source.committed["digest"] != reference["planDefinitionDigest"]
            || retained.key != *key
            || retained.committed != json!({"schemaVersion":1,"body":body})
            || declared["taskId"] != key["taskId"]
            || declared["scope"] != body["scope"]
            || declared["configuration"]
                != json!({"configurationId":config["configurationId"],"configurationDigest":config["configurationDigest"]})
            || plan["plan"] != *reference
            || plan["task"] != *key
            || task["task"] != *key
            || task["reservation"] != body["reservation"]
            || !task["coordinationResult"].is_null()
        {
            return None;
        }
        if reference == &run["currentPlan"] {
            return (body["collecting"] == true
                && plan["status"] == "active"
                && task["status"] == "launching")
                .then_some(());
        }

        // A non-collecting key is not evidence of retirement. Require the
        // original unreserved task and its already retired expectation.
        let binding = &source.committed["body"]["parentPlanBinding"];
        digest(&binding["inputDigest"]).ok()?;
        number(&binding["preparationRevision"], 2, 64).ok()?;
        number(&plan["planVersion"], 2, i32::MAX as u64).ok()?;
        number(&body["expectationVersion"], 2, i32::MAX as u64).ok()?;
        (plan["status"] == "superseded"
            && plan["latestApproval"].is_null()
            && plan["replaces"].is_null()
            && task["status"] == "pending"
            && task["taskVersion"] == 1
            && task["reservation"].is_null()
            && body["collecting"] == false)
            .then_some(())
    }
}
