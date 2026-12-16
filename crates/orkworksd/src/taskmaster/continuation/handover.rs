use super::{
    ContinuationError, DEFAULT_MAX_CONTINUATIONS, HANDOVER_DIGEST_DOMAIN, HANDOVER_SCHEMA_VERSION,
    HARD_MAX_CONTINUATIONS, MAX_ARTIFACT_REFERENCES, MAX_HANDOVER_CANONICAL_BYTES,
    MAX_HANDOVER_ENVELOPE_BYTES,
};
use crate::taskmaster::coordinator::{canonical_json_bytes, sha256_hex};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

const MAX_ID_BYTES: usize = 128;
const MAX_BRANCH_BYTES: usize = 256;
const MAX_ARTIFACT_REF_BYTES: usize = 256;
const MAX_SLOT_TEXT_BYTES: usize = 4096;
const MAX_SLOT_LIST_ITEMS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HandoverSourceKind {
    OrchestratedChild,
    OrdinarySession,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CheckpointReason {
    NaturalCheckpoint,
    UserRequested,
    AdvisoryContextPressure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum HandoverAuthor {
    Child,
    User,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ContinuationMode {
    #[default]
    ManualOnly,
    AutoOnTerminalCheckpoint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ContinuationPolicy {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub mode: ContinuationMode,
    #[serde(default)]
    pub max_continuations: u8,
}

impl Default for ContinuationPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: ContinuationMode::ManualOnly,
            max_continuations: DEFAULT_MAX_CONTINUATIONS,
        }
    }
}

impl ContinuationPolicy {
    pub(crate) fn validate(&self) -> Result<(), ContinuationError> {
        if self.max_continuations > HARD_MAX_CONTINUATIONS {
            return Err(ContinuationError::Invalid(
                "maxContinuations exceeds hard cap of 4",
            ));
        }
        if !self.enabled && self.max_continuations > 0 {
            return Err(ContinuationError::Invalid(
                "maxContinuations must be 0 when continuationPolicy is disabled",
            ));
        }
        if !self.enabled && self.mode == ContinuationMode::AutoOnTerminalCheckpoint {
            return Err(ContinuationError::Invalid(
                "auto_on_terminal_checkpoint requires enabled continuationPolicy",
            ));
        }
        Ok(())
    }

    /// Resolves the effective continuation ceiling where the lowest ceiling among
    /// plan policy, role cap, verified adapter cap, and hard server ceiling (4) wins.
    pub(crate) fn effective_max_continuations(
        &self,
        role_cap: Option<u8>,
        adapter_cap: Option<u8>,
    ) -> u8 {
        if !self.enabled {
            return 0;
        }
        let mut cap = self.max_continuations.min(HARD_MAX_CONTINUATIONS);
        if let Some(role) = role_cap {
            cap = cap.min(role);
        }
        if let Some(adapter) = adapter_cap {
            cap = cap.min(adapter);
        }
        cap
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OrchestratedSourceRef {
    pub run_id: String,
    pub plan_id: String,
    pub plan_revision: u32,
    pub task_id: String,
    pub reservation_id: String,
    pub configuration_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HandoverSourceBinding {
    pub workspace_id: String,
    pub predecessor_session_id: String,
    pub predecessor_continuation_index: u8,
    pub predecessor_launch_generation: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orchestrated: Option<OrchestratedSourceRef>,
    pub repository_binding_digest: String,
    pub source_worktree_binding_digest: String,
    pub branch: String,
    pub head_commit: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AdvisoryContextEvidence {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_fill_percent: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compaction_count: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HandoverSlots {
    pub objective_and_criteria: String,
    #[serde(default)]
    pub completed_verified: Vec<String>,
    #[serde(default)]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub tried_and_failed: Vec<String>,
    #[serde(default)]
    pub verification_evidence: Vec<String>,
    #[serde(default)]
    pub blockers_remaining: Vec<String>,
    pub next_safe_action: String,
    #[serde(default)]
    pub artifact_references: Vec<String>,
}

/// Caller-supplied handover payload inside a bounded `<= 16 KiB` submission envelope.
/// Deliberately omits `author` and `contentDigest`: both are strictly sidecar-derived.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HandoverSubmission {
    pub schema_version: u8,
    pub handover_id: String,
    pub source_kind: HandoverSourceKind,
    pub source_binding: HandoverSourceBinding,
    pub checkpoint_reason: CheckpointReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advisory_context_evidence: Option<AdvisoryContextEvidence>,
    pub slots: HandoverSlots,
}

/// Canonical, digest-bound `ContinuationHandoverV1` record (untrusted data).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ContinuationHandoverV1 {
    pub schema_version: u8,
    pub handover_id: String,
    pub source_kind: HandoverSourceKind,
    pub source_binding: HandoverSourceBinding,
    pub checkpoint_reason: CheckpointReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advisory_context_evidence: Option<AdvisoryContextEvidence>,
    pub slots: HandoverSlots,
    pub author: HandoverAuthor,
    pub content_digest: String,
}

impl ContinuationHandoverV1 {
    /// Parses a bounded (`<= 16 KiB`) caller submission envelope, binds the
    /// sidecar-derived `author`, validates all fields and the `<= 8 KiB` canonical
    /// JSON ceiling, and seals `content_digest` over `orkworks.continuation-handover.v1\n`.
    pub(crate) fn seal_from_envelope(
        envelope_bytes: &[u8],
        derived_author: HandoverAuthor,
    ) -> Result<Self, ContinuationError> {
        if envelope_bytes.len() > MAX_HANDOVER_ENVELOPE_BYTES {
            return Err(ContinuationError::PayloadTooLarge(
                "handover submission envelope exceeds 16 KiB",
            ));
        }
        let submission: HandoverSubmission = serde_json::from_slice(envelope_bytes)
            .map_err(|_| ContinuationError::Invalid("malformed handover submission envelope"))?;
        Self::seal_submission(submission, derived_author)
    }

    pub(crate) fn seal_submission(
        submission: HandoverSubmission,
        derived_author: HandoverAuthor,
    ) -> Result<Self, ContinuationError> {
        let mut record = Self {
            schema_version: submission.schema_version,
            handover_id: submission.handover_id,
            source_kind: submission.source_kind,
            source_binding: submission.source_binding,
            checkpoint_reason: submission.checkpoint_reason,
            advisory_context_evidence: submission.advisory_context_evidence,
            slots: submission.slots,
            author: derived_author,
            content_digest: String::new(),
        };
        record.validate_fields()?;
        record.content_digest = record.compute_content_digest()?;
        let canonical = record.canonical_bytes()?;
        if canonical.len() > MAX_HANDOVER_CANONICAL_BYTES {
            return Err(ContinuationError::PayloadTooLarge(
                "canonical ContinuationHandoverV1 JSON exceeds 8 KiB",
            ));
        }
        Ok(record)
    }

    /// Re-validates every schema invariant, size bound, and the domain-separated
    /// SHA-256 `content_digest`.
    pub(crate) fn verify(&self) -> Result<(), ContinuationError> {
        self.validate_fields()?;
        validate_digest_hex(&self.content_digest, "contentDigest")?;
        let canonical = self.canonical_bytes()?;
        if canonical.len() > MAX_HANDOVER_CANONICAL_BYTES {
            return Err(ContinuationError::PayloadTooLarge(
                "canonical ContinuationHandoverV1 JSON exceeds 8 KiB",
            ));
        }
        let expected = self.compute_content_digest()?;
        if self.content_digest != expected {
            return Err(ContinuationError::Invalid("contentDigest mismatch"));
        }
        Ok(())
    }

    pub(crate) fn canonical_bytes(&self) -> Result<Vec<u8>, ContinuationError> {
        let value = serde_json::to_value(self)
            .map_err(|_| ContinuationError::Invalid("handover serialization failed"))?;
        canonical_json_bytes(&value)
            .map_err(|_| ContinuationError::Invalid("handover canonicalization failed"))
    }

    pub(crate) fn compute_content_digest(&self) -> Result<String, ContinuationError> {
        let mut value = serde_json::to_value(self)
            .map_err(|_| ContinuationError::Invalid("handover serialization failed"))?;
        let map = value
            .as_object_mut()
            .ok_or(ContinuationError::Invalid("handover must be a JSON object"))?;
        map.remove("contentDigest");
        let canonical_without_digest = canonical_json_bytes(&Value::Object(map.clone()))
            .map_err(|_| ContinuationError::Invalid("handover canonicalization failed"))?;
        if canonical_without_digest.len() > MAX_HANDOVER_CANONICAL_BYTES {
            return Err(ContinuationError::PayloadTooLarge(
                "canonical ContinuationHandoverV1 JSON exceeds 8 KiB",
            ));
        }
        let mut preimage =
            Vec::with_capacity(HANDOVER_DIGEST_DOMAIN.len() + 1 + canonical_without_digest.len());
        preimage.extend_from_slice(HANDOVER_DIGEST_DOMAIN.as_bytes());
        preimage.push(b'\n');
        preimage.extend_from_slice(&canonical_without_digest);
        Ok(sha256_hex(&preimage))
    }

    fn validate_fields(&self) -> Result<(), ContinuationError> {
        if self.schema_version != HANDOVER_SCHEMA_VERSION {
            return Err(ContinuationError::Invalid("schemaVersion must be 1"));
        }
        validate_id(&self.handover_id, "handoverId")?;
        validate_source_binding(self.source_kind, &self.source_binding)?;
        if let Some(evidence) = &self.advisory_context_evidence {
            if let Some(fill) = evidence.context_fill_percent {
                if fill > 100 {
                    return Err(ContinuationError::Invalid(
                        "advisoryContextEvidence.contextFillPercent exceeds 100",
                    ));
                }
            }
        }
        validate_slots(&self.slots)?;
        Ok(())
    }
}

/// Optional bounded lineage metadata for ordinary (non-orchestrated) sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OrdinaryContinuationLineage {
    pub lineage_id: String,
    pub predecessor_session_id: String,
    pub continuation_index: u8,
    pub handover_digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logical_reservation_id: Option<String>,
}

/// Result of the manual ordinary-session "Continue in fresh session" Start flow.
/// Carries no orchestration run, no execution grant, and no Taskmaster recommendation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OrdinaryFreshContinuationStart {
    pub new_session_id: String,
    pub workspace_id: String,
    pub handover: ContinuationHandoverV1,
    pub lineage: OrdinaryContinuationLineage,
}

pub(crate) fn start_ordinary_fresh_continuation(
    new_session_id: &str,
    lineage_id: &str,
    envelope_bytes: &[u8],
) -> Result<OrdinaryFreshContinuationStart, ContinuationError> {
    validate_id(new_session_id, "newSessionId")?;
    validate_id(lineage_id, "lineageId")?;
    let handover =
        ContinuationHandoverV1::seal_from_envelope(envelope_bytes, HandoverAuthor::User)?;
    if handover.source_kind != HandoverSourceKind::OrdinarySession {
        return Err(ContinuationError::Conflict(
            "ordinary continuation requires ordinary_session sourceKind",
        ));
    }
    let next_index = handover
        .source_binding
        .predecessor_continuation_index
        .checked_add(1)
        .ok_or(ContinuationError::Invalid("continuationIndex overflow"))?;
    let lineage = OrdinaryContinuationLineage {
        lineage_id: lineage_id.to_owned(),
        predecessor_session_id: handover.source_binding.predecessor_session_id.clone(),
        continuation_index: next_index,
        handover_digest: handover.content_digest.clone(),
        logical_reservation_id: None,
    };
    Ok(OrdinaryFreshContinuationStart {
        new_session_id: new_session_id.to_owned(),
        workspace_id: handover.source_binding.workspace_id.clone(),
        handover,
        lineage,
    })
}

fn validate_source_binding(
    source_kind: HandoverSourceKind,
    binding: &HandoverSourceBinding,
) -> Result<(), ContinuationError> {
    validate_id(&binding.workspace_id, "sourceBinding.workspaceId")?;
    validate_id(
        &binding.predecessor_session_id,
        "sourceBinding.predecessorSessionId",
    )?;
    if binding.predecessor_launch_generation == 0 {
        return Err(ContinuationError::Invalid(
            "sourceBinding.predecessorLaunchGeneration must be >= 1",
        ));
    }
    validate_digest_hex(
        &binding.repository_binding_digest,
        "sourceBinding.repositoryBindingDigest",
    )?;
    validate_digest_hex(
        &binding.source_worktree_binding_digest,
        "sourceBinding.sourceWorktreeBindingDigest",
    )?;
    validate_branch(&binding.branch)?;
    validate_head_commit(&binding.head_commit)?;
    match (source_kind, &binding.orchestrated) {
        (HandoverSourceKind::OrchestratedChild, Some(orch)) => {
            if binding.predecessor_continuation_index > HARD_MAX_CONTINUATIONS {
                return Err(ContinuationError::Invalid(
                    "predecessorContinuationIndex exceeds hard cap",
                ));
            }
            validate_id(&orch.run_id, "sourceBinding.orchestrated.runId")?;
            validate_id(&orch.plan_id, "sourceBinding.orchestrated.planId")?;
            if orch.plan_revision == 0 {
                return Err(ContinuationError::Invalid(
                    "sourceBinding.orchestrated.planRevision must be >= 1",
                ));
            }
            validate_id(&orch.task_id, "sourceBinding.orchestrated.taskId")?;
            validate_id(
                &orch.reservation_id,
                "sourceBinding.orchestrated.reservationId",
            )?;
            validate_digest_hex(
                &orch.configuration_digest,
                "sourceBinding.orchestrated.configurationDigest",
            )?;
        }
        (HandoverSourceKind::OrchestratedChild, None) => {
            return Err(ContinuationError::Invalid(
                "orchestrated_child handover requires orchestrated binding",
            ));
        }
        (HandoverSourceKind::OrdinarySession, Some(_)) => {
            return Err(ContinuationError::Invalid(
                "ordinary_session handover must not carry orchestrated binding",
            ));
        }
        (HandoverSourceKind::OrdinarySession, None) => {}
    }
    Ok(())
}

fn validate_slots(slots: &HandoverSlots) -> Result<(), ContinuationError> {
    validate_prose(&slots.objective_and_criteria, "slots.objectiveAndCriteria")?;
    validate_prose(&slots.next_safe_action, "slots.nextSafeAction")?;
    validate_prose_list(&slots.completed_verified, "slots.completedVerified")?;
    validate_prose_list(&slots.decisions, "slots.decisions")?;
    validate_prose_list(&slots.tried_and_failed, "slots.triedAndFailed")?;
    validate_prose_list(&slots.verification_evidence, "slots.verificationEvidence")?;
    validate_prose_list(&slots.blockers_remaining, "slots.blockersRemaining")?;
    if slots.artifact_references.len() > MAX_ARTIFACT_REFERENCES {
        return Err(ContinuationError::Invalid(
            "slots.artifactReferences exceeds 32 items",
        ));
    }
    let mut seen = BTreeSet::new();
    for reference in &slots.artifact_references {
        validate_artifact_reference(reference)?;
        if !seen.insert(reference.as_str()) {
            return Err(ContinuationError::Invalid(
                "slots.artifactReferences contains duplicate entry",
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_id(value: &str, field: &'static str) -> Result<(), ContinuationError> {
    if value.is_empty()
        || value.len() > MAX_ID_BYTES
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(ContinuationError::Invalid(field));
    }
    Ok(())
}

fn validate_digest_hex(value: &str, field: &'static str) -> Result<(), ContinuationError> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(ContinuationError::Invalid(field));
    }
    Ok(())
}

fn validate_branch(value: &str) -> Result<(), ContinuationError> {
    if value == "unknown" {
        return Ok(());
    }
    if value.is_empty()
        || value.len() > MAX_BRANCH_BYTES
        || value.starts_with('-')
        || value.contains("..")
        || value.contains("@{")
        || value
            .bytes()
            .any(|b| b <= 32 || b == 127 || b"~^:?*[\\".contains(&b))
    {
        return Err(ContinuationError::Invalid("sourceBinding.branch"));
    }
    Ok(())
}

fn validate_head_commit(value: &str) -> Result<(), ContinuationError> {
    if value == "unknown" {
        return Ok(());
    }
    if ![40, 64].contains(&value.len())
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(ContinuationError::Invalid("sourceBinding.headCommit"));
    }
    Ok(())
}

fn validate_prose(value: &str, field: &'static str) -> Result<(), ContinuationError> {
    if value.trim().is_empty()
        || value.len() > MAX_SLOT_TEXT_BYTES
        || value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(ContinuationError::Invalid(field));
    }
    Ok(())
}

fn validate_prose_list(values: &[String], field: &'static str) -> Result<(), ContinuationError> {
    if values.len() > MAX_SLOT_LIST_ITEMS {
        return Err(ContinuationError::Invalid(field));
    }
    for value in values {
        validate_prose(value, field)?;
    }
    Ok(())
}

fn validate_artifact_reference(value: &str) -> Result<(), ContinuationError> {
    if value.is_empty()
        || value.len() > MAX_ARTIFACT_REF_BYTES
        || value.chars().any(char::is_control)
        || value.starts_with('/')
        || value.starts_with('\\')
        || value.contains('\\')
        || (value.len() >= 2
            && value.as_bytes()[0].is_ascii_alphabetic()
            && value.as_bytes()[1] == b':')
        || value.split('/').any(|seg| seg == "..")
    {
        return Err(ContinuationError::Invalid("slots.artifactReferences"));
    }
    Ok(())
}
