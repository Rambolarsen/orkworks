//! One retained-file stream, from the first parent assessment through later
//! reassessments. The reader must establish physical coverage, custody and
//! direct proofs. Matching these supplied rows never restores runtime rights.
use super::super::super::discovery::{traverse, Budget, Page, View};
use super::{
    canonical, check_row, domain, exact, id, json, number, retained_at, sequence, Before, Binding,
    Input, Value, INPUT,
};
use std::collections::{BTreeMap, BTreeSet};

// The scope body and unreserved expectation are from the retained inventory,
// independently of the input rows being checked.
#[derive(Clone, Copy)]
pub(in super::super::super) struct RetiredTask<'a> {
    pub(in super::super::super) scope: &'a Value,
    pub(in super::super::super) expectation: &'a Value,
}

pub(in super::super::super) struct History {
    pub(in super::super::super) inputs: Vec<Page<Value>>,
    // Independently resolved (full report source, immutable input key) pairs.
    pub(in super::super::super) consumers: Vec<Page<(Value, Value)>>,
    pub(in super::super::super) runtimes: Vec<Page<Value>>,
    pub(in super::super::super) root_assignment: String,
    pub(in super::super::super) current: Value,
}

impl History {
    pub(in super::super::super) fn verify(
        &self,
        binding: &Binding,
        before: &Before<'_>,
        updated: &Value,
        view: &View,
        retired: &BTreeMap<u64, RetiredTask<'_>>,
        budget: &mut Budget,
    ) -> Option<[Value; 2]> {
        if before.root["workspaceId"] != view.workspace {
            return None;
        }
        let mut links = BTreeMap::new();
        let mut observe = |link| {
            let seq = sequence(link)?;
            retained_at(link, &view.predecessor)?;
            let digest = link["changeDigest"].as_str()?;
            (*links.entry(seq).or_insert(digest) == digest).then_some(seq)
        };
        observe(&view.predecessor)?;
        observe(before.header)?;
        observe(&before.run["value"]["lastCommit"])?;
        observe(&binding.origin)?;
        let mut inputs = BTreeMap::new();
        traverse(&self.inputs, view, budget, |row, b| {
            b.json(row)?;
            let n = number(&row["key"]["inputRevision"], 2, 64).ok()?;
            inputs.insert(n, row).is_none().then_some(())
        })?;
        let end = number(&self.current["inputRevision"], 2, 64).ok()?;
        let k = number(&before.assessment["key"]["inputRevision"], 2, 63).ok()?;
        if inputs.len() as u64 != end - 1 || *inputs.get(&k)? != before.assessment {
            return None;
        }

        // Reuse the original transition, including its exact parent decision,
        // child producer and H-to-C ordering. Never derive it from today's run.
        let changes = binding.input_changes(before, inputs.get(&(k + 1))?, updated)?;
        let mut consumers = BTreeSet::new();
        traverse(&self.consumers, view, budget, |pair, b| {
            b.json(pair)?;
            let (source, key) = pair;
            let n = number(&key["inputRevision"], k + 1, end).ok()?;
            (source == &binding.source && inputs.get(&n)?["key"] == *key && consumers.insert(n))
                .then_some(())
        })?;
        let runtimes = self.producers(before, view, budget)?;
        for (_, origin) in runtimes.values() {
            observe(*origin)?;
        }
        let mut records = before.records(&before.assignment["assignmentIdentity"])?;
        let mut previous = 0;
        for n in 2..=end {
            let row = *inputs.get(&n)?;
            let value = &row["value"];
            let link = &value["lastCommit"];
            let seq = observe(link)?;
            if seq <= previous {
                return None;
            }
            previous = seq;
            let producer = &value["producer"];
            let (reference, origin) = runtimes.get(&generation(producer)?)?;
            if producer != reference {
                return None;
            }
            if n > k && !consumers.remove(&n) {
                return None;
            }
            if n == k + 1 {
                // Publication cannot create the child runtime that authorized it.
                retained_at(origin, before.header)?;
                records.push(json!({"kind":"research-report","source":binding.source}));
            } else {
                retained_at(origin, link)?;
                let decision = &value["body"]["decision"];
                let (scope, original) = if let Some(task) = retired.get(&n) {
                    if n >= k {
                        return None;
                    }
                    let reference = &task.expectation["scope"];
                    (
                        reference,
                        before.scope_records(
                            task.scope,
                            reference,
                            &task.expectation["configuration"],
                        )?,
                    )
                } else {
                    (&before.assignment["scope"], records.clone())
                };
                if producer["kind"] != "parent"
                    || Before::assessment_revision(decision, scope, 64)? != n
                {
                    return None;
                }
                let expected = Input::derive(before.root, n, decision, original, producer)?;
                check_row(row, INPUT, &expected.key, &expected.value, link)?;
            }
            if n == end {
                let mut pointer = row["key"].clone();
                pointer["inputDigest"] = value["body"]["inputDigest"].clone();
                if pointer != self.current {
                    return None;
                }
            }
        }
        consumers.is_empty().then_some(changes)
    }

    fn producers<'a>(
        &'a self,
        before: &Before<'_>,
        view: &View,
        budget: &mut Budget,
    ) -> Option<BTreeMap<Generation<'a>, (Value, &'a Value)>> {
        let mut producers = BTreeMap::new();
        let mut counts = [0, 0];
        traverse(&self.runtimes, view, budget, |row, b| {
            b.json(row)?;
            let key = &row["key"];
            let value = &row["value"];
            exact(row, "table key value").ok()?;
            exact(
                key,
                "kind workspaceId runId sessionId sidecarGeneration launchGeneration",
            )
            .ok()?;
            exact(value, "schemaVersion body digest lastCommit").ok()?;
            let link = &value["lastCommit"];
            sequence(link)?;
            retained_at(link, &view.predecessor)?;
            let mut reference = key.clone();
            reference["attachmentDigest"] = value["digest"].clone();
            // The retained lookup copy is separate from the source read.
            b.json(&reference)?;
            let (kind, sidecar, launch) = generation(key)?;
            let expected = match kind {
                "parent" => {
                    counts[0] += 1;
                    before.runtime(&reference, kind, &before.root["parentSessionId"])?;
                    let parent = &value["body"]["parent"];
                    id(&parent["rootAssignmentId"]).ok()?;
                    json!({"schemaVersion":1,"kind":kind,"parent":{
                        "schemaVersion":1,"kind":"attached","workspaceId":view.workspace,
                        "runId":before.root["runId"],"parentSessionId":key["sessionId"],
                        "bootstrapConfigurationDigest":before.root["bootstrapConfigurationDigest"],
                        "rootAssignmentId":self.root_assignment,"sidecarGeneration":sidecar,"launchGeneration":launch
                    }})
                }
                "child" => {
                    counts[1] += 1;
                    let assignment = before.assignment;
                    before.runtime(
                        &reference,
                        kind,
                        &assignment["assignmentIdentity"]["childSessionId"],
                    )?;
                    id(&assignment["attachmentId"]).ok()?;
                    json!({"schemaVersion":1,"kind":kind,"assignmentIdentity":assignment["assignmentIdentity"],
                        "attachmentId":assignment["attachmentId"],"sidecarGeneration":sidecar,"launchGeneration":launch})
                }
                _ => return None,
            };
            if row["table"] != "research_runtime_attachments"
                || value["schemaVersion"] != 1
                || counts.iter().any(|&n| n > 64)
                || value["body"] != expected
                || value["digest"]
                    != domain("orkworks.research-source-runtime-attachment.v1", &expected).ok()?
                || canonical(&json!({"key":key,"value":value})).ok()?.len() > 4096
            {
                return None;
            }
            producers
                .insert((kind, sidecar, launch), (reference, link))
                .is_none()
                .then_some(())
        })?;
        Some(producers)
    }
}

// The run and the single session of each kind are checked before insertion.
type Generation<'a> = (&'a str, &'a str, &'a str);
fn generation(key: &Value) -> Option<Generation<'_>> {
    Some((
        key["kind"].as_str()?,
        key["sidecarGeneration"].as_str()?,
        key["launchGeneration"].as_str()?,
    ))
}
