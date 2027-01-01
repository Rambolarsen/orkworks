//! Retain only the verified member and fixed-size references needed at startup.
//! A receipt from storage alone is never a live startup observation.
use super::{ResearchPreparation, VerifiedAssignment};
use crate::taskmaster::root_bootstrap::wire::{canonical, digest, raw};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

type Key = [u8; 32];

#[derive(PartialEq, Eq)]
pub(in crate::taskmaster) struct StartupIdentity {
    pub run: Key,
    pub workspace: Key,
    pub sidecar: Key,
    pub repository: Key,
    pub source_tree: Key,
    pub parent: Key,
    pub parent_generation: Key,
    pub definition: Key,
    pub revision: u8,
    pub input: Key,
    pub configuration: Key,
    pub task: Key,
    pub destination: Key,
    pub approval: Key,
    pub context: Key,
    pub reservation: Key,
    pub child: Key,
    pub frozen_task: u32,
    pub allocation: Key,
    pub attachment: Key,
}

fn key(value: &Value) -> Option<Key> {
    Some(Sha256::digest(value.as_str()?.as_bytes()).into())
}

fn decode(hex: &str) -> Option<Key> {
    let mut bytes = [0; 32];
    hex::decode_to_slice(hex, &mut bytes).ok()?;
    Some(bytes)
}

fn reference(value: &Value) -> Option<Key> {
    decode(digest(value).ok()?)
}

impl VerifiedAssignment {
    // Project the original prepared -> running transition, independently
    // of the hierarchy rows. The bytes alone prove no runtime ownership.
    pub(crate) fn started_session(&self, generation: &str) -> Option<Box<[u8]>> {
        let launch = Value::from(generation);
        digest(&launch).ok()?;
        let identity = &self.member["assignmentIdentity"];
        let task = json!({
            "workspaceId": identity["workspaceId"], "runId": identity["runId"],
            "planId": identity["planId"], "planRevision": identity["planRevision"],
            "taskId": identity["taskId"]
        });
        let reservation = json!({
            "task": task, "reservationId": identity["reservationId"],
            "reservationDigest": hex::encode(self.startup.reservation)
        });
        let sidecar = hex::encode(self.startup.sidecar);
        let attachment = json!({
            "schemaVersion": 1, "kind": "child", "assignmentIdentity": identity,
            "attachmentId": self.member["attachmentId"], "sidecarGeneration": sidecar,
            "launchGeneration": launch
        });
        let runtime = json!({
            "kind": "child", "workspaceId": identity["workspaceId"], "runId": identity["runId"],
            "sessionId": identity["childSessionId"], "sidecarGeneration": sidecar,
            "launchGeneration": launch,
            "attachmentDigest": super::domain("orkworks.research-source-runtime-attachment.v1", &attachment).ok()?
        });
        // Preparation was revision 1. Only the first confirmed start
        // advances it to 2. Publication and replay leave it unchanged.
        let body = canonical(&json!({
            "schemaVersion": 1, "task": task, "reservation": reservation,
            "assignmentIdentity": identity, "attachmentId": self.member["attachmentId"],
            "sessionId": identity["childSessionId"], "producerRevision": "2",
            "state": "nonterminal", "runtime": runtime
        }))
        .ok()?;
        (body.len() <= 16 * 1024).then(|| body.into_boxed_slice())
    }
}

impl ResearchPreparation {
    pub(super) fn into_verified(self) -> Option<VerifiedAssignment> {
        let startup = self.startup_identity()?;
        Some(VerifiedAssignment {
            member: self.member,
            startup,
        })
    }

    // Compare the original member as well as every projected launch key.
    // Reconstructing these keys from history cannot authorize a new start.
    pub(super) fn matches_startup(&self, observed: &VerifiedAssignment) -> bool {
        self.member == observed.member
            && self.startup_identity().as_ref() == Some(&observed.startup)
    }

    fn startup_identity(&self) -> Option<StartupIdentity> {
        let assignment = &self.frozen;
        let plan = &self.approved.plan;
        let parent = &plan["parentPlanBinding"];
        let runtime = &self.authorization["body"]["intent"]["authority"]["parentRuntime"];
        let approval = &self.approved.approval["body"];
        // matches_authorization has already joined this parent to the frozen child.
        if runtime["sidecarGeneration"] != approval["sidecarGeneration"] {
            return None;
        }
        Some(StartupIdentity {
            run: key(&assignment["runId"])?,
            workspace: key(&assignment["workspaceId"])?,
            sidecar: reference(&runtime["sidecarGeneration"])?,
            repository: reference(&parent["repositoryBindingDigest"])?,
            source_tree: reference(&parent["sourceWorktreeBindingDigest"])?,
            parent: key(&assignment["parentSessionId"])?,
            parent_generation: reference(&runtime["launchGeneration"])?,
            definition: reference(&plan["planDefinitionDigest"])?,
            revision: assignment["planRevision"].as_u64()?.try_into().ok()?,
            input: reference(&parent["inputDigest"])?,
            configuration: reference(&assignment["configurationDigest"])?,
            task: key(&assignment["taskId"])?,
            // The review pins the group before the allocator creates the worktree.
            destination: decode(&raw(&plan["task"]["group"]).ok()?)?,
            approval: reference(&self.reservation["approval"]["approvalDigest"])?,
            context: reference(&approval["reviewContextId"])?,
            reservation: reference(&self.reservation["reservationDigest"])?,
            child: key(&assignment["childSessionId"])?,
            frozen_task: assignment["taskVersion"].as_u64()?.try_into().ok()?,
            allocation: reference(&self.allocation["allocationDigest"])?,
            attachment: decode(&raw(&self.member).ok()?)?,
        })
    }
}

#[cfg(test)]
#[test]
fn startup_keys_match_the_original_source_and_complete_ordinary_member() {
    let row = super::tests::fixture();
    let source = row.source.clone();
    // The test ledger rebuilds the proof and changes the preparation commit.
    // Reconstruct the expected member from the source and that actual commit.
    let member = serde_json::json!({
        "schemaVersion": 1,
        "assignmentIdentity": source["assignmentIdentity"],
        "attachmentId": source["attachmentId"],
        "assignmentSourceDigest": super::domain("orkworks.research-assignment-source.v1", &source).unwrap(),
        "preparationCommit": row.commit,
    });
    let verified = row.into_verified().unwrap();
    let k = &verified.startup;
    assert_eq!(k.frozen_task, 2);
    assert_eq!(k.revision, 1);
    assert_eq!(k.child, <Key>::from(Sha256::digest(b"prefix-child")));
    assert_eq!(k.parent, <Key>::from(Sha256::digest(b"parent-1")));
    for (actual, expected) in [
        (k.definition, &source["plan"]["planDefinitionDigest"]),
        (
            k.configuration,
            &source["configuration"]["configurationDigest"],
        ),
        (k.approval, &source["approval"]["approvalDigest"]),
        (k.reservation, &source["reservation"]["reservationDigest"]),
        (k.allocation, &source["allocation"]["allocationDigest"]),
    ] {
        assert_eq!(hex::encode(actual), expected.as_str().unwrap());
    }
    // Independently hashed canonical group in the checked-in prefix fixture.
    assert_eq!(
        hex::encode(k.destination),
        "8dca800bf8c849f2b859b66467ebca272cce74650d98a9a0645a933fffda5dd0"
    );
    assert_eq!(verified.member, member);
    assert_eq!(hex::encode(k.attachment), raw(&member).unwrap());
}
