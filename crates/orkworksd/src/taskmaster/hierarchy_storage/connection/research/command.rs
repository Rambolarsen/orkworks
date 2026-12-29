//! Project the original v3 launch inputs for the private Codex bridge.
//! The source owner still has to qualify the full configuration and its
//! delivery. Neither a matching command nor unverified evidence allows spawn.
use super::{matches_native_path, ResearchReservation};
use crate::harness::{registry::ResolvedHarnessRegistry, CommandSpec};
use crate::taskmaster::root_bootstrap::{
    source,
    wire::{canonical, digest, exact, hash, id, list, raw, sealed, text},
};
use serde_json::Value;
use std::sync::Arc;

mod executable;
#[cfg(test)]
pub(super) mod tests;

pub(super) struct CommandInputs {
    pub(super) config: Value,
    settings: Value,
    policy: Value,
    executable: Arc<executable::Executable>,
}

// Keep the two approved digests and original handles after binding, never
// the approved prompt or the catalog.
pub(crate) struct ReviewedHarness {
    definition: String,
    executable: Arc<executable::Executable>,
    content_digest: String,
}

impl ReviewedHarness {
    pub(crate) fn verify_executable(&self) -> Option<()> {
        self.executable.verify(&self.content_digest)
    }

    // Registration can wait for application locks after hashing. Compare
    // the name, directory and held file stamp without reading the contents.
    pub(crate) fn executable_is_current(&self) -> bool {
        self.executable.current_name().is_some()
    }

    pub(crate) fn matches_definition(&self, catalog: &ResolvedHarnessRegistry) -> bool {
        let Some(harness) = catalog.get("codex") else {
            return false;
        };
        let definition = &harness.definition;
        definition.id == "codex"
            && !definition.retired
            && serde_json::to_value(definition)
                .ok()
                .and_then(|value| raw(&value).ok())
                .is_some_and(|d| d == self.definition)
    }
}

pub(crate) struct ApprovedCommand<'a> {
    pub(crate) prompt: &'a str,
    pub(crate) model: &'a str,
    pub(crate) harness: ReviewedHarness,
}

impl ApprovedCommand<'_> {
    pub(crate) fn matches_startup(
        &self,
        harness: Option<&str>,
        model: Option<&str>,
        initial: Option<&str>,
        runtime_prompt: Option<&str>,
        command: &CommandSpec,
    ) -> bool {
        harness == Some("codex")
            && model == Some(self.model)
            && initial == Some(self.prompt)
            && runtime_prompt == initial
            && self.harness.executable.program == command.program
            && command.args == ["--model", self.model]
    }
}

impl ResearchReservation {
    pub(crate) fn approved_command(&self) -> Option<ApprovedCommand<'_>> {
        let task = &self.plan["task"];
        let parent = &self.plan["parentPlanBinding"];
        let c = &self.inputs.config;
        let a = &c["assignment"];
        sealed(
            c,
            "configurationDigest",
            "orkworks.assignment-configuration.v3",
        )
        .ok()?;
        id(&c["configurationId"]).ok()?;
        if c["schemaVersion"] != 3
            || c["assignmentKind"] != "child"
            || c["roleTemplate"]["role"] != "research"
            || ["configurationId", "configurationDigest"]
                .iter()
                .any(|&k| c[k] != task["configuration"][k] || c[k] != self.row[k])
            || ["workspaceId", "planId", "planRevision", "taskId"]
                .iter()
                .any(|&k| c[k] != self.row["task"][k])
            || c["taskId"] != task["taskId"]
            || self.row["task"]["runId"] != parent["runId"]
            || c["planId"] != parent["planId"]
            || c["planRevision"] != parent["planRevision"]
            || self.row["scope"] != task["scope"]
            || c["parentSessionId"] != parent["parentSessionId"]
            || c["repositoryBinding"]["bindingDigest"] != parent["repositoryBindingDigest"]
            || c["sourceWorktreeBinding"]["worktreeBindingDigest"]
                != parent["sourceWorktreeBindingDigest"]
            || a["description"] != task["initialPrompt"]
            || a["baseCommit"] != task["group"]["baseCommit"]
            || a["worktreeGroupId"] != task["group"]["groupId"]
        {
            return None;
        }
        self.inputs.command(task)
    }
}

impl CommandInputs {
    fn command<'a>(&'a self, task: &'a Value) -> Option<ApprovedCommand<'a>> {
        let h = &self.config["harness"];
        let evidence = &self.config["capabilityEvidence"];
        source::unverified_evidence_for_role(evidence, &self.config, "research").ok()?;
        exact(h, "harnessId definitionDigest adapterId adapterVersion executableIdentity toolVersion platform instructionMechanism effectiveSettingsDigest evidenceId evidenceDigest").ok()?;
        let direct = &h["executableIdentity"]["executable"];
        if h["harnessId"] != "codex"
            || h["executableIdentity"]["kind"] != "direct"
            || !matches_native_path(&direct["path"], &self.executable.program)
            || h.as_object()?.iter().any(|(k, v)| evidence[k] != *v)
        {
            return None;
        }
        let model = self.pinned_model()?;
        self.check_settings(model, digest(&task["scope"]["scopeDigest"]).ok()?)?;
        Some(ApprovedCommand {
            prompt: text(&task["initialPrompt"], 4096, 1).ok()?,
            model,
            harness: ReviewedHarness {
                definition: digest(&h["definitionDigest"]).ok()?.to_owned(),
                executable: Arc::clone(&self.executable),
                content_digest: digest(&direct["contentDigest"]).ok()?.to_owned(),
            },
        })
    }

    // The owner retains the original bytes. Both artifacts must be cited
    // by the same evidence and refer to the exact adapter in that evidence.
    fn check_artifact(&self, artifact: &Value, expected: &Value) -> Option<()> {
        let h = &self.config["harness"];
        let refs = self.config["capabilityEvidence"]["references"].as_array()?;
        let bytes = canonical(artifact).ok()?;
        (bytes.len() <= 65536
            && *expected == hash(bytes)
            && refs.iter().any(|r| r["contentDigest"] == *expected)
            && ["harnessId", "adapterId", "adapterVersion"]
                .iter()
                .all(|&k| artifact[k] == h[k]))
        .then_some(())
    }

    fn pinned_model(&self) -> Option<&str> {
        let model = &self.config["model"];
        let p = &self.policy;
        exact(
            model,
            "schemaVersion mode modelId policyId policyDigest adapterGeneration",
        )
        .ok()?;
        id(&model["policyId"]).ok()?;
        id(&model["adapterGeneration"]).ok()?;
        exact(p, "schemaVersion kind harnessId adapterId adapterVersion policyId mode modelId settings unknownModelAllowed").ok()?;
        self.check_artifact(p, &model["policyDigest"])?;
        if model["schemaVersion"] != 1
            || model["mode"] != "pinned"
            || p["schemaVersion"] != 1
            || p["kind"] != "child-model-policy"
            || p["unknownModelAllowed"] != false
            || !p["settings"].as_array()?.is_empty()
            || ["policyId", "mode", "modelId"]
                .iter()
                .any(|&k| p[k] != model[k])
        {
            return None;
        }
        text(&model["modelId"], 512, 1).ok()
    }

    fn check_settings(&self, model_id: &str, scope: &str) -> Option<()> {
        let h = &self.config["harness"];
        let s = &self.settings;
        exact(s, "schemaVersion kind harnessId adapterId adapterVersion argv nonsecretBindings configurationSources discoveredInstructions deliveryOrder instructionMechanism").ok()?;
        self.check_artifact(s, &h["effectiveSettingsDigest"])?;
        if s["schemaVersion"] != 1
            || s["kind"] != "child-startup-settings"
            || s["instructionMechanism"] != "startup-context"
            || s["instructionMechanism"] != h["instructionMechanism"]
            || !s["nonsecretBindings"].as_array()?.is_empty()
            || !s["configurationSources"].as_array()?.is_empty()
            || s["argv"].as_array()?.as_slice() != ["--model", model_id]
        {
            return None;
        }
        // The supplied instructions and the one retained input must be
        // adjacent. Automatic entries retain their discovery order. This
        // checks the declaration only, never actual delivery.
        let discovered = list(&s["discoveredInstructions"], 32, 0).ok()?;
        let mut order = list(&s["deliveryOrder"], 34, 2).ok()?.iter();
        let mut supplied = false;
        let mut next = 0;
        while let Some(item) = order.next() {
            if item["kind"] == "supplied" && !supplied {
                exact(item, "kind").ok()?;
                let input = order.next()?;
                exact(input, "kind scopeDigest").ok()?;
                if input["kind"] != "research-input" || input["scopeDigest"] != scope {
                    return None;
                }
                supplied = true;
            } else {
                exact(item, "kind precedence").ok()?;
                if item["kind"] != "automatic"
                    || item["precedence"] != next
                    || discovered.get(next)?["precedence"] != next
                {
                    return None;
                }
                next += 1;
            }
        }
        (supplied && next == discovered.len()).then_some(())
    }
}
