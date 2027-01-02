//! Join the original research preparation to an admission. Only the future
//! qualified connection may construct these rows, after proving complete
//! manifest membership, unique keys (including tombstones), source codecs,
//! and original reservation ownership. There is no production constructor.
mod accounting;
mod approval;
mod command;
mod discovery;
mod first_report_codec;
mod ledger;
#[cfg(test)]
mod ledger_tests;
mod prepared;
mod proof;
#[cfg(test)]
mod proof_tests;
mod recount;
#[cfg(test)]
mod recount_tests;
mod report_consumers;
mod report_coverage;
mod retained;
#[cfg(test)]
mod retained_tests;
mod startup;

use crate::held_dir::Stamp;
use crate::taskmaster::child_sources::wire::{commit, domain, identity, reservation_ref};
use crate::taskmaster::root_bootstrap::source;
use crate::taskmaster::root_bootstrap::wire::{digest, exact, id, number, sealed};
use crate::workspace_runtime::{WorkspaceIdentity, WorkspaceLease};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use std::sync::{Arc, Weak};

#[cfg(test)]
pub(crate) use command::tests::{
    catalog as test_catalog, install as install_program, program as test_program, PROGRAM_BYTES,
};
#[cfg(test)]
pub(crate) use tests::{test_reservation, TestReservation};

/// The immutable ordinary member, including its full assignment and commit.
pub(crate) struct VerifiedAssignment {
    member: Value,
    pub(in crate::taskmaster) startup: startup::StartupIdentity,
}

pub(crate) use command::ReviewedHarness;
pub(in crate::taskmaster) use prepared::initial_material;

/// Keep the allocation alongside the reviewed harness through binding.
/// The preparation records and prompt do not survive the admission.
pub(crate) struct ResearchDirectory {
    parent: Weak<WorkspaceIdentity>,
    child: Arc<WorkspaceIdentity>,
    allocated: Stamp,
}

impl ResearchDirectory {
    pub(crate) fn is_current(&self) -> bool {
        self.parent.upgrade().is_some_and(|parent| {
            parent != self.child
                && parent.revalidate().is_ok()
                && self.child.revalidate().is_ok()
                // A rename and restoration can leave the same object at the
                // same path. Reject observed changes on the retained handle
                // too. A matching stamp cannot establish Git ownership.
                && self.child.directory_stamp().is_ok_and(|now| now == self.allocated)
        })
    }
}

/// The original successful reservation, moved into admission exactly once.
/// Only the qualified owner can pair its sidecar-generated UUID with the
/// committed row. Neither ordinary creation nor recovery can mint one.
pub(crate) struct ResearchReservation {
    directory: ResearchDirectory,
    lease: Weak<WorkspaceLease>,
    child_id: uuid::Uuid,
    row: Value,
    commit: Value,
    plan: Value,
    inputs: Arc<command::CommandInputs>,
    allocation: Value,
    allocation_commit: Value,
}

impl ResearchReservation {
    pub(crate) fn directory_is_current(&self) -> bool {
        self.directory.is_current()
    }

    pub(crate) fn into_directory(self) -> ResearchDirectory {
        self.directory
    }

    pub(crate) fn branch(&self) -> Option<&str> {
        self.allocation["group"]["branchName"]
            .as_str()
            .filter(|b| !b.is_empty())
    }

    /// Use only the directory held by the original allocator. The canonical
    /// name alone cannot distinguish two directories at the same location.
    pub(crate) fn launch_directory(&self) -> Option<String> {
        sealed(
            &self.plan,
            "planDefinitionDigest",
            "orkworks.research-source-plan.v1",
        )
        .ok()?;
        if self.plan["planDefinitionDigest"] != self.row["approval"]["plan"]["planDefinitionDigest"]
            || self.commit["storageEpoch"] != self.allocation_commit["storageEpoch"]
            || ledger::sequence(&self.commit)? >= ledger::sequence(&self.allocation_commit)?
            || !matches_allocation_body(
                &self.allocation,
                &reservation_ref(&self.row["task"], &self.row),
                &self.plan,
            )
            || !self.directory.is_current()
        {
            return None;
        }
        let cwd = crate::session_location::normalize_windows_path(
            self.directory.child.canonical_path().to_str()?,
        );
        matches_native_path(&self.allocation["allocatedWorktree"]["canonicalRoot"], &cwd)
            .then_some(cwd)
    }

    pub(crate) fn child_id(
        &self,
        adoption: &Weak<WorkspaceIdentity>,
        lease: &Weak<WorkspaceLease>,
    ) -> Option<String> {
        let id = self.child_id.to_string();
        if !self.directory.parent.ptr_eq(adoption)
            || !self.lease.ptr_eq(lease)
            || self.directory.parent.upgrade().is_none()
            || self.lease.upgrade().is_none()
            || self.row["childSessionId"] != id
            || commit(&self.commit).is_err()
            || sealed(
                &self.row,
                "reservationDigest",
                "orkworks.research-source-reservation.v1",
            )
            .is_err()
        {
            return None;
        }
        Some(id)
    }
}

pub(crate) struct ResearchPreparation {
    adoption: Weak<WorkspaceIdentity>,
    lease: Weak<WorkspaceLease>,
    workspace_id: String,
    command: String,
    manifest: Vec<u8>,
    retained_usage: Option<accounting::RetainedUsage>,
    history: ledger::SharedHistory,
    summary_usage: prepared::SummaryUsage,
    inventory: Option<discovery::Inventory>,
    commit: Value,
    frozen: Value,
    // The two immutable keys and bodies have separate earlier commits.
    // Capture each outer lastCommit from its original source row.
    approved: approval::ApprovedPlan,
    reservation_key: Value,
    reservation: Value,
    reservation_commit: Value,
    allocation_key: Value,
    allocation: Value,
    allocation_commit: Value,
    authorization: Value,
    attachment: Value,
    attachment_commit: Value,
    source: Value,
    source_commit: Value,
    member: Value,
    lineage: Value,
}

fn matches_allocation_body(row: &Value, reservation: &Value, plan: &Value) -> bool {
    let worktree = &row["allocatedWorktree"];
    let repository = &worktree["repositoryBinding"];
    let parent = &plan["parentPlanBinding"];
    exact(
        row,
        "schemaVersion reservation allocationId group allocatedWorktree allocationDigest",
    )
    .is_ok()
        && row["schemaVersion"] == 1
        && row["reservation"] == *reservation
        && row["group"] == plan["task"]["group"]
        && id(&row["allocationId"]).is_ok()
        // Join the recorded destination to the original approval. The
        // allocator still has to prove native ownership and non-aliasing.
        && source::repository(repository).is_ok()
        && repository["bindingDigest"] == parent["repositoryBindingDigest"]
        && source::worktree(worktree, repository).is_ok()
        && worktree["kind"] == "linked"
        && worktree["canonicalRoot"] == plan["task"]["group"]["absolutePath"]
        && digest(&parent["sourceWorktreeBindingDigest"]).is_ok()
        && worktree["worktreeBindingDigest"] != parent["sourceWorktreeBindingDigest"]
        && sealed(
            row,
            "allocationDigest",
            "orkworks.research-source-allocation.v1",
        )
        .is_ok()
}

fn matches_native_path(root: &Value, cwd: &str) -> bool {
    let Some(bytes) = root["base64"]
        .as_str()
        .and_then(|s| STANDARD.decode(s).ok())
    else {
        return false;
    };
    match root["encoding"].as_str() {
        Some("unix-bytes") if cfg!(unix) => bytes == cwd.as_bytes(),
        Some("windows-utf16le") if cfg!(windows) => {
            cwd.encode_utf16().flat_map(u16::to_le_bytes).eq(bytes)
        }
        _ => false,
    }
}

impl ResearchPreparation {
    pub(crate) fn verify(
        self,
        original: &ResearchReservation,
        session_id: &str,
        created_at: &str,
        launch_cwd: &str,
    ) -> Option<VerifiedAssignment> {
        if !self.adoption.ptr_eq(&original.directory.parent)
            || !self.lease.ptr_eq(&original.lease)
            || self.reservation != original.row
            || self.reservation_commit != original.commit
            || self.approved.plan != original.plan
            || self.allocation != original.allocation
            || self.allocation_commit != original.allocation_commit
            || !self.matches(session_id, created_at)
            || !self.matches_launch_directory(launch_cwd)
        {
            return None;
        }
        self.into_verified()
    }

    // matches_allocation has already verified this bounded canonical path
    // against the approved group. Compare the exact command bytes without
    // resolving aliases or treating a spelling match as native custody.
    fn matches_launch_directory(&self, cwd: &str) -> bool {
        matches_native_path(&self.allocation["allocatedWorktree"]["canonicalRoot"], cwd)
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
            && self.matches_reservation(intent)
            && self.matches_allocation()
            && self.matches_sources(intent)
            && self.matches_lineage(created_at)
            && self.matches_proof()
            && self.check_history().is_some()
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

    // A consistent set of later assignment copies is insufficient. Start at
    // the reserved task and the original parent, never the live task counter.
    fn matches_reservation(&self, intent: &Value) -> bool {
        let row = &self.reservation;
        let task = &self.reservation_key;
        let controls = &intent["controls"];
        let launch = &controls["launch"]["value"]["body"];
        let admission = &launch["admission"];
        let Ok(expected) = number(&row["expectedTaskVersion"], 1, i32::MAX as u64) else {
            return false;
        };
        if exact(row, "schemaVersion task scope reservationId childSessionId configurationId configurationDigest approval expectedTaskVersion assignmentTaskVersion reservationDigest").is_err()
            || exact(task, "workspaceId runId planId planRevision taskId").is_err()
            || row["schemaVersion"] != 1
            || row["task"] != *task
            || row["assignmentTaskVersion"].as_u64() != expected.checked_add(1)
            || admission["expectedTaskVersion"] != expected
            || row["approval"] != self.source["approval"]
            || row["scope"] != self.source["scope"]
            || sealed(row, "reservationDigest", "orkworks.research-source-reservation.v1").is_err()
        {
            return false;
        }

        let mut assignment = task.clone();
        assignment["kind"] = "child".into();
        assignment["parentSessionId"] = controls["run"]["value"]["body"]["parentSessionId"].clone();
        assignment["taskVersion"] = row["assignmentTaskVersion"].clone();
        for field in [
            "reservationId",
            "childSessionId",
            "configurationId",
            "configurationDigest",
        ] {
            assignment[field] = row[field].clone();
        }
        let reference = reservation_ref(task, row);
        assignment == self.frozen
            && reference == self.allocation_key
            && reference == self.source["reservation"]
            && reference == controls["task"]["value"]["body"]["reservation"]
    }

    fn matches_allocation(&self) -> bool {
        let row = &self.allocation;
        let reference = &self.source["allocation"];
        matches_allocation_body(row, &self.allocation_key, &self.approved.plan)
            && exact(reference, "reservation allocationId allocationDigest").is_ok()
            && reference["reservation"] == self.allocation_key
            && reference["allocationId"] == row["allocationId"]
            && reference["allocationDigest"] == row["allocationDigest"]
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
            && source["configuration"]["task"] == reservation["task"]
            && source["scope"]["task"] == reservation["task"]
            && source["allocation"] == attachment["allocation"]
            && *reservation == attachment["reservation"]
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

    use super::proof_tests::attach_proof;

    pub(super) fn fixture() -> ResearchPreparation {
        let packet: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/validation/research-authorization-components.json"
        )))
        .unwrap();
        let prefix: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/validation/research-prefix-components.json"
        )))
        .unwrap();
        let rows = prefix["chain"]["metadata"].as_array().unwrap();
        let find = |table: &str| rows.iter().find(|row| row["table"] == table).unwrap();
        let reservation = find("research_reservations");
        let allocation = find("research_allocations");
        let r = &packet["resolution"];
        let commit = &r["originalCommand"]["commit"];
        let mut row = ResearchPreparation {
            manifest: Vec::new(),
            retained_usage: None,
            history: Default::default(),
            summary_usage: prepared::SummaryUsage {
                predecessor: packet["authorization"]["body"]["intent"]["expectedCommit"].clone(),
                count: 4096,
                row_bytes: 8 * 1024 * 1024,
                lineage_bytes: 4 * 1024 * 1024,
            },
            inventory: None,
            adoption: Weak::new(),
            lease: Weak::new(),
            workspace_id: "workspace-1".into(),
            command: r["originalCommand"]["commandKind"].as_str().unwrap().into(),
            commit: commit.clone(),
            frozen: packet["authorizationKey"].clone(),
            reservation_commit: reservation["value"]["lastCommit"].clone(),
            approved: approval::ApprovedPlan {
                plan: prefix["chain"]["plan"].clone(),
                plan_commit: Value::Null,
                key: find("research_plan_approvals")["key"].clone(),
                approval: find("research_plan_approvals")["value"].clone(),
                activated: packet["authorization"]["body"]["intent"]["controls"]["plan"]["value"]
                    ["body"]
                    .clone(),
            },
            reservation_key: reservation["key"].clone(),
            reservation: reservation["value"]["body"].clone(),
            allocation_commit: allocation["value"]["lastCommit"].clone(),
            allocation_key: allocation["key"].clone(),
            allocation: allocation["value"]["body"].clone(),
            authorization: packet["authorization"].clone(),
            attachment: r["attachment"].clone(),
            attachment_commit: commit.clone(),
            source: r["assignment"].clone(),
            source_commit: commit.clone(),
            member: packet["ordinaryMember"].clone(),
            lineage: r["lineage"].clone(),
        };
        super::ledger_tests::attach_history(&mut row);
        row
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
    fn research_directory_requires_the_original_approved_group_and_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let parent = Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap());
        let child = crate::session_location::canonical_git_path(dir.path())
            .unwrap()
            .join("child");
        std::fs::create_dir(&child).unwrap();
        let cwd = child.to_str().unwrap();
        let reserved = test_reservation(
            uuid::Uuid::new_v4(),
            cwd,
            &install_program(dir.path()),
            Arc::downgrade(&parent),
            Weak::new(),
        );
        assert_eq!(reserved.issue().launch_directory().as_deref(), Some(cwd));
        for change in 0..4 {
            let mut original = reserved.issue();
            match change {
                0 => original.allocation["group"]["branchName"] = json!("other"),
                1 => {
                    original.allocation["allocatedWorktree"]["worktreeBindingDigest"] =
                        json!("0".repeat(64))
                }
                2 => original.allocation_commit = original.commit.clone(),
                _ => {
                    // A new plan can agree with the new group without
                    // being the revision approved for this reservation.
                    original.allocation["group"]["branchName"] = json!("other");
                    original.plan["task"]["group"] = original.allocation["group"].clone();
                    reseal(
                        &mut original.plan,
                        "planDefinitionDigest",
                        "orkworks.research-source-plan.v1",
                    );
                }
            }
            reseal(
                &mut original.allocation,
                "allocationDigest",
                "orkworks.research-source-allocation.v1",
            );
            assert!(original.launch_directory().is_none(), "change {change}");
        }
    }

    #[test]
    fn research_binding_requires_the_original_prompt_and_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().to_str().unwrap();
        let child = uuid::Uuid::new_v4();
        let created = "2026-12-01T00:00:00Z";
        let program = install_program(dir.path());
        for field in ["initialPrompt", "configuration"] {
            let reserved = test_reservation(child, cwd, &program, Weak::new(), Weak::new());
            let mut original = reserved.issue();
            if field == "initialPrompt" {
                original.plan["task"][field] = json!("a different question");
            } else {
                original.plan["task"][field]["configurationDigest"] = json!("1".repeat(64));
            }
            reseal(
                &mut original.plan,
                "planDefinitionDigest",
                "orkworks.research-source-plan.v1",
            );
            assert!(
                reserved
                    .attach(created)
                    .verify(&original, &child.to_string(), created, cwd)
                    .is_none(),
                "{field}"
            );
        }
    }

    #[test]
    fn research_preparation_must_use_the_same_allocation_and_commit() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().to_str().unwrap();
        let child = uuid::Uuid::new_v4();
        let created = "2026-12-01T00:00:00Z";
        let program = install_program(dir.path());
        for replace_commit in [true, false] {
            let reserved = test_reservation(child, cwd, &program, Weak::new(), Weak::new());
            let mut original = reserved.issue();
            if replace_commit {
                original.allocation_commit["changeDigest"] = json!("0".repeat(64));
                assert!(commit(&original.allocation_commit).is_ok());
            } else {
                original.allocation["allocationId"] = json!("another-allocation");
                reseal(
                    &mut original.allocation,
                    "allocationDigest",
                    "orkworks.research-source-allocation.v1",
                );
            }
            let proof = reserved.attach(created);
            assert!(proof
                .verify(&original, &child.to_string(), created, cwd)
                .is_none());
        }
    }

    #[test]
    fn research_bridge_requires_the_original_child_and_reservation_commit() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().to_str().unwrap();
        let child = uuid::Uuid::new_v4();
        let owner = std::sync::Arc::new(WorkspaceIdentity::resolve(dir.path()).unwrap());
        let lease =
            std::sync::Arc::new(WorkspaceLease::acquire(&dir.path().join(".lease")).unwrap());
        let reserved = test_reservation(
            child,
            cwd,
            &install_program(dir.path()),
            std::sync::Arc::downgrade(&owner),
            std::sync::Arc::downgrade(&lease),
        );
        let mut original = reserved.issue();
        let id = child.to_string();
        let supplied = |r: &ResearchReservation| r.child_id(&r.directory.parent, &r.lease);
        assert_eq!(supplied(&original).as_ref(), Some(&id));
        original.child_id = uuid::Uuid::new_v4();
        assert!(supplied(&original).is_none());

        let mut changed = reserved.issue();
        changed.commit["changeDigest"] = json!("0".repeat(64));
        assert!(commit(&changed.commit).is_ok());
        let created = "2026-12-01T00:00:00Z";
        let proof = reserved.attach(created);
        assert!(proof.verify(&changed, &id, created, cwd).is_none());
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
            |r| r.commit["commitSequence"] = json!("8"),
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
        attach_proof(&mut row);
        assert!(!row.matches("prefix-child", row.lineage["createdAt"].as_str().unwrap()));
    }

    #[test]
    fn research_bridge_requires_original_source_keys_and_sealed_bodies() {
        let changes: &[fn(&mut ResearchPreparation)] = &[
            |r| r.reservation_key["taskId"] = json!("other"),
            |r| r.allocation_key["reservationId"] = json!("other"),
            |r| r.reservation["childSessionId"] = json!("other"),
            |r| r.reservation["assignmentTaskVersion"] = json!(4),
            |r| r.reservation["scope"] = Value::Null,
            |r| r.reservation["reservationDigest"] = json!("0".repeat(64)),
            |r| r.allocation["allocatedWorktree"] = Value::Null,
            |r| r.allocation["allocationDigest"] = json!("0".repeat(64)),
            |r| r.allocation["reservation"]["reservationId"] = json!("other"),
        ];
        for (index, change) in changes.iter().enumerate() {
            let mut row = fixture();
            change(&mut row);
            assert!(
                !row.matches("prefix-child", row.lineage["createdAt"].as_str().unwrap()),
                "mutation {index}"
            );
        }
    }

    #[test]
    fn research_bridge_rejects_resealed_expected_version_drift() {
        let mut row = fixture();
        let body = &mut row.authorization["body"];
        body["intent"]["controls"]["launch"]["value"]["body"]["admission"]["expectedTaskVersion"] =
            json!(2);
        row.authorization["digest"] =
            json!(domain("orkworks.research-preparation-authorization.v1", body).unwrap());
        attach_proof(&mut row);
        assert!(!row.matches("prefix-child", row.lineage["createdAt"].as_str().unwrap()));
    }

    #[test]
    fn research_bridge_requires_exact_native_launch_bytes() {
        let mut row = fixture();
        // Independent vectors include a surrogate pair in the Windows path
        // and an unrepresentable byte in the final Unix path.
        for (encoding, encoded, cwd, supported) in [
            (
                "unix-bytes",
                "L2ZpeHR1cmUvw6Xwn5SN",
                "/fixture/å🔍",
                cfg!(unix),
            ),
            (
                "windows-utf16le",
                "QwA6AFwA5QA92A3d",
                r"C:\å🔍",
                cfg!(windows),
            ),
            ("unix-bytes", "L2ZpeHR1cmUv/w==", "/fixture/\u{fffd}", false),
        ] {
            let root = json!({"encoding":encoding,"base64":encoded});
            source::native_path(&root, 4096).unwrap();
            row.allocation["allocatedWorktree"]["canonicalRoot"] = root;
            assert_eq!(row.matches_launch_directory(cwd), supported);
            assert!(!row.matches_launch_directory(&format!("{cwd}/.")));
            assert!(!row.matches_launch_directory(&cwd.to_uppercase()));
        }
    }

    // The fixture fixes the child and reservation before ordinary creation.
    // Only the resulting createdAt is supplied at attachment.
    pub(crate) struct TestReservation {
        id: uuid::Uuid,
        row: ResearchPreparation,
        inputs: Arc<command::CommandInputs>,
        directory: Arc<WorkspaceIdentity>,
        allocated: Stamp,
    }

    impl TestReservation {
        // Tests can replay the same reservation to exercise duplicate refusal.
        pub(crate) fn issue(&self) -> ResearchReservation {
            ResearchReservation {
                directory: ResearchDirectory {
                    parent: self.row.adoption.clone(),
                    child: Arc::clone(&self.directory),
                    allocated: self.allocated,
                },
                lease: self.row.lease.clone(),
                child_id: self.id,
                row: self.row.reservation.clone(),
                commit: self.row.reservation_commit.clone(),
                plan: self.row.approved.plan.clone(),
                inputs: Arc::clone(&self.inputs),
                allocation: self.row.allocation.clone(),
                allocation_commit: self.row.allocation_commit.clone(),
            }
        }

        pub(crate) fn attach(mut self, created: &str) -> ResearchPreparation {
            self.row.authorization["body"]["intent"]["ordinary"]["createdAt"] = json!(created);
            refresh_links(&mut self.row);
            super::ledger_tests::bind_controls(&mut self.row);
            assert!(self.row.matches(&self.id.to_string(), created));
            self.row
        }
    }

    pub(crate) fn test_reservation(
        child_id: uuid::Uuid,
        directory: &str,
        program: &str,
        adoption: Weak<WorkspaceIdentity>,
        lease: Weak<WorkspaceLease>,
    ) -> TestReservation {
        let id = child_id.to_string();
        let mut row = fixture();
        let inputs = Arc::new(command::tests::inputs(program));
        let digest = &inputs.config["configurationDigest"];
        row.approved.plan["task"]["configuration"]["configurationDigest"] = digest.clone();
        row.reservation["configurationDigest"] = digest.clone();
        row.source["configuration"]["configurationDigest"] = digest.clone();
        row.frozen["configurationDigest"] = digest.clone();
        set_approved_directory(&mut row, directory);
        row.adoption = adoption;
        row.lease = lease;
        row.frozen["childSessionId"] = json!(id);
        for item in [&mut row.attachment, &mut row.source, &mut row.member] {
            item["assignmentIdentity"] = row.frozen.clone();
        }
        row.reservation["childSessionId"] = json!(id);
        row.authorization["body"]["intent"]["assignmentIdentity"] = row.frozen.clone();
        row.authorization["body"]["intent"]["producerSource"]["key"]["identity"] =
            row.frozen.clone();
        row.authorization["body"]["intent"]["attachment"]["childSessionId"] = json!(id);
        refresh_links(&mut row);
        super::ledger_tests::bind_controls(&mut row);
        let directory = Arc::new(WorkspaceIdentity::resolve(directory.as_ref()).unwrap());
        TestReservation {
            id: child_id,
            row,
            inputs,
            allocated: directory.directory_stamp().unwrap(),
            directory,
        }
    }

    pub(super) fn reseal(value: &mut Value, field: &str, label: &str) {
        value.as_object_mut().unwrap().remove(field);
        value[field] = json!(domain(label, value).unwrap());
    }

    pub(super) fn native_path(directory: &str) -> Value {
        if cfg!(windows) {
            let wide: Vec<_> = directory
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            json!({"encoding":"windows-utf16le","base64":STANDARD.encode(wide)})
        } else {
            json!({"encoding":"unix-bytes","base64":STANDARD.encode(directory)})
        }
    }

    // Keep the real admission's cwd intact. Change the synthetic plan and
    // rebuild its approval, receipt and allocation before linking the child.
    fn set_approved_directory(row: &mut ResearchPreparation, directory: &str) {
        let path = native_path(directory);
        let tree = &mut row.allocation["allocatedWorktree"];
        tree["canonicalRoot"] = path.clone();
        reseal(
            tree,
            "worktreeBindingDigest",
            "orkworks.worktree-binding.v1",
        );
        row.allocation["group"]["absolutePath"] = path.clone();
        row.allocation["group"]["branchName"] = json!("research-child");
        row.authorization["body"]["intent"]["controls"]["launch"]["value"]["body"]
            ["observedDirectories"][1]["path"] = path;
        row.approved.plan["task"]["group"] = row.allocation["group"].clone();
        reseal_approval(row);
    }

    pub(super) fn reseal_approval(row: &mut ResearchPreparation) {
        let approved = &mut row.approved;
        reseal(
            &mut approved.plan,
            "planDefinitionDigest",
            "orkworks.research-source-plan.v1",
        );
        let plan = &mut row.source["plan"];
        plan["planDefinitionDigest"] = approved.plan["planDefinitionDigest"].clone();
        approved.key["plan"] = plan.clone();

        let value = &mut approved.approval;
        let body = &mut value["body"];
        body["plan"] = plan.clone();
        let request = json!({"schemaVersion":1,"action":"orkworks.research-source-plan.approve.v1",
            "plan":plan,"approvalId":body["approvalId"],"reviewContextId":body["reviewContextId"]});
        let request_digest = domain("orkworks.research-source-plan-request.v1", &request).unwrap();
        body["requestDigest"] = json!(request_digest);
        let digest = domain("orkworks.research-source-plan-approval.v1", body).unwrap();
        value["digest"] = json!(digest);
        value["receipt"]["plan"] = plan.clone();
        value["receipt"]["requestDigest"] = json!(request_digest);
        value["receipt"]["approvalDigest"] = json!(digest);

        let approval =
            json!({"plan":plan,"approvalId":approved.key["approvalId"],"approvalDigest":digest});
        let controls = &mut row.authorization["body"]["intent"]["controls"];
        controls["run"]["value"]["body"]["currentPlan"] = plan.clone();
        controls["run"]["value"]["body"]["planReferences"][0] = plan.clone();
        controls["plan"]["key"] = plan.clone();
        approved.activated["plan"] = plan.clone();
        approved.activated["latestApproval"] = approval.clone();
        controls["plan"]["value"]["body"] = approved.activated.clone();
        let launch = &mut controls["launch"]["value"]["body"];
        launch["admission"]["approval"] = approval.clone();
        row.reservation["approval"] = approval.clone();
        row.source["approval"] = approval;
    }

    pub(super) fn refresh_links(row: &mut ResearchPreparation) {
        row.reservation
            .as_object_mut()
            .unwrap()
            .remove("reservationDigest");
        let digest = domain("orkworks.research-source-reservation.v1", &row.reservation).unwrap();
        row.reservation["reservationDigest"] = json!(digest);
        row.allocation_key["reservationDigest"] = json!(digest);
        row.allocation["reservation"] = row.allocation_key.clone();
        row.allocation
            .as_object_mut()
            .unwrap()
            .remove("allocationDigest");
        let digest = domain("orkworks.research-source-allocation.v1", &row.allocation).unwrap();
        row.allocation["allocationDigest"] = json!(digest);
        for item in [&mut row.source, &mut row.attachment] {
            item["reservation"] = row.allocation_key.clone();
            item["allocation"]["reservation"] = row.allocation_key.clone();
            item["allocation"]["allocationDigest"] = json!(digest);
        }
        row.attachment
            .as_object_mut()
            .unwrap()
            .remove("attachmentDigest");
        row.attachment["attachmentDigest"] =
            json!(domain("orkworks.research-source-attachment.v1", &row.attachment).unwrap());
        let digest = domain("orkworks.research-assignment-source.v1", &row.source).unwrap();
        row.member["assignmentSourceDigest"] = json!(digest);
        let intent = &mut row.authorization["body"]["intent"];
        row.lineage = json!({"createdAt":intent["ordinary"]["createdAt"], "linkage":row.member});
        let launch = &mut intent["controls"]["launch"]["value"]["body"];
        launch["reservation"] = row.allocation_key.clone();
        launch["allocation"] = row.source["allocation"].clone();
        launch["admission"]["expectedTaskVersion"] = row.reservation["expectedTaskVersion"].clone();
        intent["controls"]["task"]["value"]["body"]["reservation"] = row.allocation_key.clone();
        intent["producerSource"]["digest"] = json!(digest);
        intent["attachment"]["attachmentDigest"] = row.attachment["attachmentDigest"].clone();
        row.authorization["digest"] = json!(domain(
            "orkworks.research-preparation-authorization.v1",
            &row.authorization["body"]
        )
        .unwrap());
    }

    #[test]
    fn research_bridge_requires_approved_worktree_despite_consistent_observations() {
        fn accepted(change: impl FnOnce(&mut Value)) -> bool {
            let mut row = fixture();
            let tree = &mut row.allocation["allocatedWorktree"];
            change(tree);
            reseal(
                tree,
                "worktreeBindingDigest",
                "orkworks.worktree-binding.v1",
            );
            let observed = &mut row.authorization["body"]["intent"]["controls"]["launch"]["value"]
                ["body"]["observedDirectories"];
            observed[0]["path"] = tree["canonicalPrivateGitDirectory"].clone();
            observed[1]["path"] = tree["canonicalRoot"].clone();
            refresh_links(&mut row);
            super::ledger_tests::bind_controls(&mut row);
            row.matches("prefix-child", row.lineage["createdAt"].as_str().unwrap())
        }

        assert!(accepted(|_| {}));
        assert!(!accepted(|tree| {
            tree["canonicalRoot"]["base64"] = json!("L2ZpeHR1cmUvb3RoZXI="); // /fixture/other
        }));
        assert!(!accepted(|tree| tree["kind"] = json!("primary")));
        assert!(!accepted(|tree| {
            let repo = &mut tree["repositoryBinding"];
            repo["repositoryId"] = json!(format!("repo-{}", "2".repeat(32)));
            reseal(repo, "bindingDigest", "orkworks.repository-binding.v1");
        }));
        assert!(!accepted(|tree| {
            tree["repositoryBinding"]["commonDirectoryObject"]["fileId"] = json!("43");
        }));
        assert!(!accepted(|tree| {
            tree["canonicalPrivateGitDirectory"]["base64"] = json!("!");
        }));
    }

    #[test]
    fn research_bridge_rejects_stale_worktree_digest_in_resealed_allocation() {
        let mut row = fixture();
        row.allocation["allocatedWorktree"]["worktreeBindingDigest"] = json!("0".repeat(64));
        refresh_links(&mut row);
        assert!(!row.matches_allocation());
    }

    #[test]
    fn research_bridge_allocation_requires_a_distinct_source_binding() {
        let mut row = fixture();
        assert!(row.matches_allocation());
        for source in [
            row.allocation["allocatedWorktree"]["worktreeBindingDigest"].clone(),
            Value::Null,
            json!("invalid"),
        ] {
            row.approved.plan["parentPlanBinding"]["sourceWorktreeBindingDigest"] = source;
            assert!(!row.matches_allocation());
        }
    }

    #[test]
    fn research_bridge_rejects_resealed_reservation_with_consistent_downstream_links() {
        let changes: &[fn(&mut Value)] = &[
            |r| r["childSessionId"] = json!("substituted-child"),
            |r| r["configurationId"] = json!("other"),
            |r| r["expectedTaskVersion"] = json!(2),
            |r| r["expectedTaskVersion"] = json!(u64::MAX),
            |r| r["assignmentTaskVersion"] = json!(4),
            |r| r["scope"]["scopeDigest"] = json!("0".repeat(64)),
            |r| r["approval"]["approvalId"] = json!("other"),
            |r| r["unexpected"] = json!(true),
        ];
        for (index, change) in changes.iter().enumerate() {
            let mut row = fixture();
            change(&mut row.reservation);
            refresh_links(&mut row);
            super::ledger_tests::bind_controls(&mut row);
            assert!(
                !row.matches("prefix-child", row.lineage["createdAt"].as_str().unwrap()),
                "mutation {index}"
            );
        }
    }
}
