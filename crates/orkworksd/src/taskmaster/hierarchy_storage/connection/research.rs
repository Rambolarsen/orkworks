//! Join the original research preparation to an admission. Only the future
//! qualified connection may construct these rows, after proving complete
//! manifest membership, unique keys (including tombstones), source codecs,
//! and original reservation ownership. There is no production constructor.
use crate::taskmaster::child_sources::wire::{commit, domain, identity};
use crate::taskmaster::root_bootstrap::wire::{exact, id, sealed};
use crate::workspace_runtime::{WorkspaceIdentity, WorkspaceLease};
use serde_json::Value;
use std::sync::Weak;

#[cfg(test)]
pub(crate) use tests::test_preparation;

/// The immutable ordinary member, including its full assignment and commit.
pub(crate) struct VerifiedAssignment(Value);

pub(crate) struct ResearchPreparation {
    adoption: Weak<WorkspaceIdentity>,
    lease: Weak<WorkspaceLease>,
    workspace_id: String,
    command: String,
    commit: Value,
    frozen: Value,
    authorization: Value,
    attachment: Value,
    attachment_commit: Value,
    source: Value,
    source_commit: Value,
    member: Value,
    lineage: Value,
}

impl ResearchPreparation {
    pub(crate) fn verify(
        self,
        adoption: &Weak<WorkspaceIdentity>,
        lease: &Weak<WorkspaceLease>,
        session_id: &str,
        created_at: &str,
    ) -> Option<VerifiedAssignment> {
        if !self.adoption.ptr_eq(adoption)
            || !self.lease.ptr_eq(lease)
            || !self.matches(session_id, created_at)
        {
            return None;
        }
        Some(VerifiedAssignment(self.member))
    }

    fn matches(&self, session_id: &str, created_at: &str) -> bool {
        let p = &self.frozen;
        let intent = &self.authorization["body"]["intent"];
        self.command == "research-source-attach"
            && identity(p).is_ok()
            && p["workspaceId"] == self.workspace_id
            && p["childSessionId"] == session_id
            && (1..=2048).contains(&created_at.len())
            && intent["ordinary"]["createdAt"] == created_at
            && commit(&self.commit).is_ok()
            && self.commit["storageEpoch"] == intent["storageEpoch"]
            && self.authorization["lastCommit"] == self.commit
            && self.attachment_commit == self.commit
            && self.source_commit == self.commit
            && self.matches_authorization(intent)
            && self.matches_sources(intent)
            && self.matches_lineage(created_at)
    }

    fn matches_authorization(&self, intent: &Value) -> bool {
        let body = &self.authorization["body"];
        let parent = &intent["authority"]["parentRuntime"];
        let launch = &intent["controls"]["launch"]["value"]["body"];
        let admission = &launch["admission"];
        body["schemaVersion"] == 1
            && domain("orkworks.research-preparation-authorization.v1", body)
                .is_ok_and(|digest| self.authorization["digest"] == digest)
            && intent["assignmentIdentity"] == self.frozen
            && intent["workspaceId"] == self.workspace_id
            && intent["authority"]["kind"] == "original-parent-research-source"
            && parent["kind"] == "parent"
            && parent["sessionId"] == self.frozen["parentSessionId"]
            && parent["runId"] == self.frozen["runId"]
            && parent["workspaceId"] == self.workspace_id
            && parent == &admission["parentRuntime"]
            && admission["assignmentTaskVersion"] == self.frozen["taskVersion"]
            && launch["phase"] == "allocated"
            && admission["approval"] == self.source["approval"]
            && launch["task"] == self.source["reservation"]["task"]
            && launch["reservation"] == self.source["reservation"]
            && launch["allocation"] == self.source["allocation"]
    }

    fn matches_sources(&self, intent: &Value) -> bool {
        let attachment = &self.attachment;
        let source = &self.source;
        let reference = &intent["producerSource"];
        let intended = &intent["attachment"];
        let reservation = &source["reservation"];
        let p = &self.frozen;
        attachment["schemaVersion"] == 1
            && id(&attachment["attachmentId"]).is_ok()
            && attachment["assignmentIdentity"] == *p
            && intended["childSessionId"] == p["childSessionId"]
            && intended["attachmentId"] == attachment["attachmentId"]
            && intended["attachmentDigest"] == attachment["attachmentDigest"]
            && sealed(
                attachment,
                "attachmentDigest",
                "orkworks.research-source-attachment.v1",
            )
            .is_ok()
            && source["schemaVersion"] == 1
            && source["assignmentIdentity"] == *p
            && source["attachmentId"] == attachment["attachmentId"]
            && source["approval"]["plan"] == source["plan"]
            && source["allocation"]["reservation"] == *reservation
            && source["configuration"]["task"] == reservation["task"]
            && source["scope"]["task"] == reservation["task"]
            && source["allocation"] == attachment["allocation"]
            && *reservation == attachment["reservation"]
            && reservation["reservationId"] == p["reservationId"]
            && ["workspaceId", "runId", "planId", "planRevision", "taskId"]
                .iter()
                .all(|&field| reservation["task"][field] == p[field])
            && ["workspaceId", "runId", "planId", "planRevision"]
                .iter()
                .all(|&field| source["plan"][field] == p[field])
            && source["configuration"]["configurationId"] == p["configurationId"]
            && source["configuration"]["configurationDigest"] == p["configurationDigest"]
            && reference["key"]["kind"] == "research-assignment-source"
            && reference["key"]["identity"] == *p
            && domain("orkworks.research-assignment-source.v1", source)
                .is_ok_and(|digest| reference["digest"] == digest)
    }

    fn matches_lineage(&self, created_at: &str) -> bool {
        let member = &self.member;
        exact(member, "schemaVersion assignmentIdentity attachmentId assignmentSourceDigest preparationCommit").is_ok()
            && member["schemaVersion"] == 1
            && member["assignmentIdentity"] == self.frozen
            && member["attachmentId"] == self.attachment["attachmentId"]
            && member["assignmentSourceDigest"] == self.authorization["body"]["intent"]["producerSource"]["digest"]
            && member["preparationCommit"] == self.commit
            && exact(&self.lineage, "createdAt linkage").is_ok()
            && self.lineage["createdAt"] == created_at
            && self.lineage["linkage"] == *member
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> ResearchPreparation {
        let packet: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/validation/research-authorization-components.json"
        )))
        .unwrap();
        let r = &packet["resolution"];
        let commit = &r["originalCommand"]["commit"];
        ResearchPreparation {
            adoption: Weak::new(),
            lease: Weak::new(),
            workspace_id: "workspace-1".into(),
            command: r["originalCommand"]["commandKind"].as_str().unwrap().into(),
            commit: commit.clone(),
            frozen: packet["authorizationKey"].clone(),
            authorization: packet["authorization"].clone(),
            attachment: r["attachment"].clone(),
            attachment_commit: commit.clone(),
            source: r["assignment"].clone(),
            source_commit: commit.clone(),
            member: packet["ordinaryMember"].clone(),
            lineage: r["lineage"].clone(),
        }
    }

    #[test]
    fn research_bridge_joins_original_outcome_not_live_task_version() {
        let row = fixture();
        assert_eq!(row.frozen["taskVersion"], 2);
        assert_eq!(
            row.authorization["body"]["intent"]["controls"]["task"]["value"]["body"]["taskVersion"],
            4
        );
        assert!(row.matches("prefix-child", row.lineage["createdAt"].as_str().unwrap()));
    }

    #[test]
    fn research_bridge_rejects_substitution_at_each_join() {
        let creation = fixture().lineage["createdAt"].as_str().unwrap().to_owned();
        assert!(!fixture().matches("other", &creation));
        assert!(!fixture().matches("prefix-child", "later"));
        let changes: &[fn(&mut ResearchPreparation)] = &[
            |r| r.workspace_id.push('x'),
            |r| r.command = "child-source-attach".into(),
            |r| r.frozen["taskVersion"] = json!(4),
            |r| r.frozen["configurationId"] = json!("replacement"),
            |r| r.commit["commitSequence"] = json!("5"),
            |r| r.attachment_commit["changeDigest"] = json!("0".repeat(64)),
            |r| r.source_commit["storageEpoch"] = json!("0".repeat(64)),
            |r| r.authorization["lastCommit"] = Value::Null,
            |r| r.authorization["body"]["intent"]["authority"]["kind"] = json!("other"),
            |r| r.attachment["attachmentId"] = json!("other"),
            |r| r.source["rubric"] = Value::Null,
            |r| r.member["assignmentSourceDigest"] = json!("0".repeat(64)),
            |r| r.lineage["linkage"]["attachmentId"] = json!("other"),
            |r| r.lineage["createdAt"] = json!("other"),
        ];
        for (index, change) in changes.iter().enumerate() {
            let mut row = fixture();
            change(&mut row);
            assert!(!row.matches("prefix-child", &creation), "mutation {index}");
        }
    }
    #[test]
    fn research_bridge_rejects_resealed_approval_from_another_launch() {
        let mut row = fixture();
        let body = &mut row.authorization["body"];
        body["intent"]["controls"]["launch"]["value"]["body"]["admission"]["approval"]
            ["approvalId"] = json!("different");
        let digest = domain("orkworks.research-preparation-authorization.v1", body).unwrap();
        row.authorization["digest"] = json!(digest);
        assert!(!row.matches("prefix-child", row.lineage["createdAt"].as_str().unwrap()));
    }

    // Re-key only the component fixture for the real session admitted in the
    // bridge tests. This is never a store constructor or a persisted outcome.
    pub(crate) fn test_preparation(
        id: &str,
        created: &str,
        adoption: Weak<WorkspaceIdentity>,
        lease: Weak<WorkspaceLease>,
    ) -> ResearchPreparation {
        let mut row = fixture();
        row.adoption = adoption;
        row.lease = lease;
        row.frozen["childSessionId"] = json!(id);
        for item in [&mut row.attachment, &mut row.source, &mut row.member] {
            item["assignmentIdentity"] = row.frozen.clone();
        }
        row.attachment
            .as_object_mut()
            .unwrap()
            .remove("attachmentDigest");
        row.attachment["attachmentDigest"] =
            json!(domain("orkworks.research-source-attachment.v1", &row.attachment).unwrap());
        let digest = domain("orkworks.research-assignment-source.v1", &row.source).unwrap();
        row.member["assignmentSourceDigest"] = json!(digest);
        row.lineage = json!({"createdAt":created, "linkage":row.member});
        let intent = &mut row.authorization["body"]["intent"];
        intent["ordinary"]["createdAt"] = json!(created);
        intent["assignmentIdentity"] = row.frozen.clone();
        intent["producerSource"]["key"]["identity"] = row.frozen.clone();
        intent["producerSource"]["digest"] = json!(digest);
        intent["attachment"]["childSessionId"] = json!(id);
        intent["attachment"]["attachmentDigest"] = row.attachment["attachmentDigest"].clone();
        row.authorization["digest"] = json!(domain(
            "orkworks.research-preparation-authorization.v1",
            &row.authorization["body"]
        )
        .unwrap());
        row
    }
}
