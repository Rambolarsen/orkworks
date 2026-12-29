//! Project the retained input from the original owner. The qualified source
//! reader remains responsible for the research question and excerpt codecs.
use super::{canonical, digest, exact, hash, id, list, sealed, source, text, CommandInputs, Value};
use crate::taskmaster::{
    child_sources::{automatic_instructions, supplied_instructions},
    continuation_provenance::validate_root_relative_path,
    root_bootstrap::wire::sorted,
};

const MAX_STARTUP: usize = 256 * 1024;

impl CommandInputs {
    pub(super) fn startup(&self, task: &Value) -> Option<Vec<u8>> {
        let c = &self.config;
        source::snapshots_for_assignment(c, "research", &c["taskId"]).ok()?;
        let supplied = supplied_instructions(c).ok()?;
        let automatic = automatic_instructions(c, &self.settings).ok()?;
        let payload = self.retained_payload(task)?;
        let framing = format!("\nORKWORKS RETAINED RESEARCH INPUT v1\n{}\n", payload.len());
        let order = list(&self.settings["deliveryOrder"], 34, 2).ok()?;
        let mut parts: Vec<&[u8]> = Vec::with_capacity(order.len() + 2);
        let mut entries = order.iter();
        let mut included = false;
        let mut next = 0;
        while let Some(entry) = entries.next() {
            if entry["kind"] == "supplied" && !included {
                exact(entry, "kind").ok()?;
                let input = entries.next()?;
                exact(input, "kind scopeDigest").ok()?;
                if input["kind"] != "research-input"
                    || input["scopeDigest"] != task["scope"]["scopeDigest"]
                {
                    return None;
                }
                parts.extend([supplied.as_bytes(), framing.as_bytes(), &payload, b"\n"]);
                included = true;
            } else {
                exact(entry, "kind precedence").ok()?;
                if entry["kind"] != "automatic" || entry["precedence"] != next {
                    return None;
                }
                parts.push(automatic.get(next)?.as_bytes());
                next += 1;
            }
        }
        // Count every byte, including repeated automatic content, before
        // allocating the joined startup. Never truncate to fit.
        if !included || next != automatic.len() {
            return None;
        }
        let size = parts
            .iter()
            .try_fold(0usize, |n, part| n.checked_add(part.len()))?;
        (size <= MAX_STARTUP).then(|| parts.concat())
    }

    fn retained_payload(&self, task: &Value) -> Option<Vec<u8>> {
        exact(&self.input, "scope captures").ok()?;
        let scope = &self.input["scope"];
        exact(scope, "schemaVersion task repositoryBindingDigest sourceWorktreeBindingDigest captures questions excerpts scopeDigest").ok()?;
        if scope["schemaVersion"] != 1
            || scope["task"] != task["scope"]["task"]
            || scope["scopeDigest"] != digest(&task["scope"]["scopeDigest"]).ok()?
            || scope["repositoryBindingDigest"] != self.config["repositoryBinding"]["bindingDigest"]
            || scope["sourceWorktreeBindingDigest"]
                != self.config["sourceWorktreeBinding"]["worktreeBindingDigest"]
            || canonical(scope).ok()?.len() > 32768
        {
            return None;
        }
        sealed(scope, "scopeDigest", "orkworks.research-task-scope.v1").ok()?;
        let captures = list(&self.input["captures"], 16, 1).ok()?;
        sorted(captures, Some("sourceId")).ok()?;
        let refs = list(&scope["captures"], captures.len(), captures.len()).ok()?;
        for (capture, reference) in captures.iter().zip(refs) {
            check_capture(
                capture,
                reference,
                scope,
                &self.config["assignment"]["baseCommit"],
            )?;
        }
        canonical(&self.input).ok()
    }
}

fn check_capture(c: &Value, reference: &Value, scope: &Value, revision: &Value) -> Option<()> {
    exact(c, "schemaVersion task sourceId repositoryBindingDigest sourceWorktreeBindingDigest path revision content sizeBytes contentDigest captureDigest").ok()?;
    exact(reference, "task sourceId captureDigest").ok()?;
    id(&c["sourceId"]).ok()?;
    validate_root_relative_path(c["path"].as_str()?, "capture.path").ok()?;
    let content = text(&c["content"], 65536, 1).ok()?;
    if c["schemaVersion"] != 1
        || ["task", "sourceId", "captureDigest"]
            .iter()
            .any(|&k| c[k] != reference[k])
        || [
            "task",
            "repositoryBindingDigest",
            "sourceWorktreeBindingDigest",
        ]
        .iter()
        .any(|&k| c[k] != scope[k])
        || c["revision"] != *revision
        || content.contains('\0')
        || c["sizeBytes"] != content.len()
        || c["contentDigest"] != hash(content)
    {
        return None;
    }
    sealed(c, "captureDigest", "orkworks.research-source-capture.v1").ok()
}
