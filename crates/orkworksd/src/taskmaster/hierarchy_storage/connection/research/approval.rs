//! Original, historical plan approval. This cannot recover a live grant.
//! The reader still qualifies the UI context, complete configuration,
//! prepared input and the authority of the recorded commands.
use super::{domain, exact, id, number, sealed, ResearchPreparation};
use crate::taskmaster::root_bootstrap::wire::{canonical, digest};
use serde_json::{json, Value};

pub(super) struct ApprovedPlan {
    pub(super) plan: Value,
    pub(super) plan_commit: Value,
    pub(super) key: Value,
    pub(super) approval: Value,
    // Body at approval, independent of a later same-plan reapproval.
    pub(super) activated: Value,
}

impl ApprovedPlan {
    pub(super) fn rows(&self) -> Option<[(&'static str, Value, Value); 2]> {
        let mut committed = self.approval.clone();
        committed.as_object_mut()?.remove("lastCommit")?;
        committed
            .get_mut("receipt")?
            .as_object_mut()?
            .remove("commit")?;
        let key = json!({"kind":"research-source-plan","identity":self.key["plan"]});
        let object = json!({"body":self.plan,"digest":self.plan["planDefinitionDigest"]});
        Some([
            ("research_objects", key, object),
            ("research_plan_approvals", self.key.clone(), committed),
        ])
    }
}

impl ResearchPreparation {
    pub(super) fn check_approval(&self) -> Option<()> {
        let evidence = &self.approved;
        let value = &evidence.approval;
        let body = &value["body"];
        let plan = &self.source["plan"];
        let approval = &self.reservation["approval"];
        let receipt = &value["receipt"];
        exact(
            plan,
            "workspaceId runId planId planRevision planDefinitionDigest",
        )
        .ok()?;
        exact(value, "schemaVersion body digest receipt lastCommit").ok()?;
        exact(
            body,
            "schemaVersion plan approvalId reviewContextId sidecarGeneration requestDigest",
        )
        .ok()?;
        let approval_id = id(&body["approvalId"]).ok()?;
        digest(&body["reviewContextId"]).ok()?;
        digest(&body["sidecarGeneration"]).ok()?;
        let request = json!({"schemaVersion":1,"action":"orkworks.research-source-plan.approve.v1","plan":plan,"approvalId":approval_id,"reviewContextId":body["reviewContextId"]});
        let request_digest = domain("orkworks.research-source-plan-request.v1", &request).ok()?;
        let approval_digest = domain("orkworks.research-source-plan-approval.v1", body).ok()?;
        if value["schemaVersion"] != 1
            || body["schemaVersion"] != 1
            || body["plan"] != *plan
            || body["requestDigest"] != request_digest
            || value["digest"] != approval_digest
            || evidence.key != json!({"plan":plan,"approvalId":approval_id})
            || approval
                != &json!({"plan":plan,"approvalId":approval_id,"approvalDigest":approval_digest})
            || receipt
                != &json!({"schemaVersion":1,"plan":plan,"approvalId":approval_id,"approvalDigest":approval_digest,"requestDigest":request_digest,"commit":value["lastCommit"]})
            || canonical(receipt).ok()?.len() > 4096
            || canonical(&evidence.key)
                .ok()?
                .len()
                .checked_add(canonical(value).ok()?.len())?
                > 16 * 1024
        {
            return None;
        }
        let latest = &self.authorization["body"]["intent"]["controls"]["plan"]["value"]["body"];
        let current = &latest["latestApproval"];
        exact(current, "plan approvalId approvalDigest").ok()?;
        id(&current["approvalId"]).ok()?;
        digest(&current["approvalDigest"]).ok()?;
        if current["plan"] != *plan || (current["approvalId"] == approval_id && current != approval)
        {
            return None;
        }
        let active = &evidence.activated;
        exact(
            active,
            "schemaVersion plan planVersion status latestApproval task replaces",
        )
        .ok()?;
        number(&active["planVersion"], 2, i32::MAX as u64).ok()?;
        if active["schemaVersion"] != 1
            || active["plan"] != *plan
            || active["task"] != self.reservation_key
            || active["status"] != "active"
            || active["latestApproval"] != *approval
        {
            return None;
        }
        self.check_plan_source(plan)
    }

    fn check_plan_source(&self, reference: &Value) -> Option<()> {
        let plan = &self.approved.plan;
        let run = &self.history.run_before[0];
        let task = Self::plan_task(plan, reference, run)?;
        if task["taskId"] != self.reservation_key["taskId"]
            || task["scope"] != self.reservation["scope"]
            || task["configuration"]
                != json!({"configurationId":self.reservation["configurationId"],"configurationDigest":self.reservation["configurationDigest"]})
            || task["group"] != self.allocation["group"]
            || ["preparationRevision", "inputDigest"]
                .iter()
                .any(|&k| plan["parentPlanBinding"][k] != run["currentInput"][k])
        {
            return None;
        }
        Some(())
    }

    // A retained source can identify its task without implying approval.
    pub(super) fn plan_task<'a>(
        plan: &'a Value,
        reference: &Value,
        run: &Value,
    ) -> Option<&'a Value> {
        let task = &plan["task"];
        let parent = &plan["parentPlanBinding"];
        exact(plan,"schemaVersion kind parentPlanBinding task batches maxParallelChildren scopeText planDefinitionDigest").ok()?;
        exact(task, "taskId configuration scope initialPrompt group").ok()?;
        exact(parent,"runId parentSessionId runDefinitionDigest bootstrapConfigurationDigest repositoryBindingDigest sourceWorktreeBindingDigest planId planRevision preparationRevision inputDigest").ok()?;
        sealed(
            plan,
            "planDefinitionDigest",
            "orkworks.research-source-plan.v1",
        )
        .ok()?;
        if plan["schemaVersion"] != 1
            || plan["kind"] != "single-task-retained-file-research"
            || plan["planDefinitionDigest"] != reference["planDefinitionDigest"]
            || canonical(plan).ok()?.len() > 64 * 1024
            || !(1..=4096).contains(&plan["scopeText"].as_str()?.len())
            || plan["maxParallelChildren"] != 1
            || plan["batches"] != json!([[task["taskId"]]])
            || task["initialPrompt"].as_str()?.is_empty()
            || ["planId", "planRevision"]
                .iter()
                .any(|&k| parent[k] != reference[k])
            || [
                "runId",
                "parentSessionId",
                "runDefinitionDigest",
                "bootstrapConfigurationDigest",
                "repositoryBindingDigest",
                "sourceWorktreeBindingDigest",
            ]
            .iter()
            .any(|&k| parent[k] != run[k])
        {
            return None;
        }
        Some(task)
    }
}
