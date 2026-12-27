//! Version-2 `#744` assignment result candidates, finalized manifests, rotation superseding,
//! v1 backward compatibility, and `#745` descriptive-only `continuationCount`.

use super::{
    domain_digest, validate_digest, validate_id, validate_root_relative_path, ContinuationFence,
    ContinuationProducerProvenance, ProvenanceError, MAX_CANDIDATE_SUBMISSIONS, MAX_CONTINUATIONS,
    MAX_DECLARED_OUTPUTS, MAX_RESULT_REVISIONS,
};
use crate::taskmaster::coordinator::canonical_json_bytes;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const RESULT_CANDIDATE_V2_DOMAIN: &str = "orkworks.assignment-result-candidate.v2";
pub(crate) const RESULT_CANDIDATE_V1_DOMAIN: &str = "orkworks.assignment-result-candidate.v1";
pub(crate) const ASSIGNMENT_RESULT_V2_DOMAIN: &str = "orkworks.assignment-result.v2";
pub(crate) const ASSIGNMENT_RESULT_V1_DOMAIN: &str = "orkworks.assignment-result.v1";

const MAX_PLAN_REVISION: u64 = 64;
const MAX_TASK_VERSION: u64 = 2_147_483_647;
const MAX_TIME_COST_RECORDS: usize = 32;
const MAX_TIME_COST_RECORD_BYTES: usize = 512;
const MAX_ASSIGNMENT_RESULT_BYTES: usize = 524_288;
const MAX_ELAPSED_MS: u64 = 604_800_000;
const MAX_COST_MICRO_USD: u64 = 1_000_000_000_000;

/// Unchanged `#744` child `AssignmentIdentity`, anchored to one logical reservation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ChildAssignmentIdentity {
    pub kind: String,
    pub workspace_id: String,
    pub run_id: String,
    pub plan_id: String,
    pub plan_revision: u64,
    pub task_id: String,
    pub task_version: u64,
    pub reservation_id: String,
    pub parent_session_id: String,
    pub child_session_id: String,
    pub configuration_id: String,
    pub configuration_digest: String,
}

impl ChildAssignmentIdentity {
    pub(crate) fn validate(&self) -> Result<(), ProvenanceError> {
        if self.kind != "child" {
            return Err(ProvenanceError::InvalidInput(
                "ChildAssignmentIdentity kind must be \"child\"".into(),
            ));
        }
        validate_id(&self.workspace_id, "workspaceId")?;
        validate_id(&self.run_id, "runId")?;
        validate_id(&self.plan_id, "planId")?;
        if !(1..=MAX_PLAN_REVISION).contains(&self.plan_revision) {
            return Err(ProvenanceError::InvalidInput(format!(
                "planRevision {} outside 1..={MAX_PLAN_REVISION}",
                self.plan_revision
            )));
        }
        validate_id(&self.task_id, "taskId")?;
        if !(1..=MAX_TASK_VERSION).contains(&self.task_version) {
            return Err(ProvenanceError::InvalidInput(format!(
                "taskVersion {} outside 1..={MAX_TASK_VERSION}",
                self.task_version
            )));
        }
        validate_id(&self.reservation_id, "reservationId")?;
        validate_id(&self.parent_session_id, "parentSessionId")?;
        validate_id(&self.child_session_id, "childSessionId")?;
        validate_id(&self.configuration_id, "configurationId")?;
        validate_digest(&self.configuration_digest, "configurationDigest")?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AuthorityGeneration {
    pub kind: String,
    pub sidecar_generation: String,
    pub generation: String,
}

impl AuthorityGeneration {
    pub(crate) fn validate_child(&self) -> Result<(), ProvenanceError> {
        if self.kind != "child-launch" {
            return Err(ProvenanceError::InvalidInput(
                "child AuthorityGeneration kind must be \"child-launch\"".into(),
            ));
        }
        validate_digest(&self.sidecar_generation, "sidecarGeneration")?;
        validate_digest(&self.generation, "generation")?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum ResultPredecessor {
    NoHead,
    Revision {
        #[serde(rename = "resultRevision")]
        result_revision: u32,
        #[serde(rename = "resultDigest")]
        result_digest: String,
    },
}

impl ResultPredecessor {
    fn validate(&self) -> Result<(), ProvenanceError> {
        if let Self::Revision {
            result_revision,
            result_digest,
        } = self
        {
            if !(1..MAX_RESULT_REVISIONS).contains(result_revision) {
                return Err(ProvenanceError::InvalidInput(format!(
                    "predecessor resultRevision {result_revision} outside 1..{}",
                    MAX_RESULT_REVISIONS
                )));
            }
            validate_digest(result_digest, "resultDigest")?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum OutputSourceVariant {
    WorkspacePath {
        path: String,
    },
    ServerArtifact {
        #[serde(rename = "artifactId")]
        artifact_id: String,
        version: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum OutputEntry {
    Missing {
        #[serde(rename = "declarationId")]
        declaration_id: String,
        #[serde(rename = "declarationKind")]
        declaration_kind: String,
    },
    Present {
        #[serde(rename = "declarationId")]
        declaration_id: String,
        #[serde(rename = "declarationKind")]
        declaration_kind: String,
        source: OutputSourceVariant,
        #[serde(rename = "sizeBytes")]
        size_bytes: u64,
        #[serde(rename = "contentDigest")]
        content_digest: String,
    },
}

impl OutputEntry {
    pub(crate) fn declaration_id(&self) -> &str {
        match self {
            Self::Missing { declaration_id, .. } | Self::Present { declaration_id, .. } => {
                declaration_id
            }
        }
    }

    pub(crate) fn declaration_kind(&self) -> &str {
        match self {
            Self::Missing {
                declaration_kind, ..
            }
            | Self::Present {
                declaration_kind, ..
            } => declaration_kind,
        }
    }

    pub(crate) fn is_workspace_path(&self) -> bool {
        matches!(
            self,
            Self::Present {
                source: OutputSourceVariant::WorkspacePath { .. },
                ..
            }
        )
    }

    fn validate(&self) -> Result<(), ProvenanceError> {
        match self {
            Self::Missing {
                declaration_id,
                declaration_kind,
            } => {
                validate_id(declaration_id, "output.declarationId")?;
                validate_id(declaration_kind, "output.declarationKind")?;
            }
            Self::Present {
                declaration_id,
                declaration_kind,
                source,
                size_bytes: _,
                content_digest,
            } => {
                validate_id(declaration_id, "output.declarationId")?;
                validate_id(declaration_kind, "output.declarationKind")?;
                match source {
                    OutputSourceVariant::WorkspacePath { path } => {
                        validate_root_relative_path(path, "output.source.path")?;
                    }
                    OutputSourceVariant::ServerArtifact {
                        artifact_id,
                        version,
                    } => {
                        validate_id(artifact_id, "output.source.artifactId")?;
                        if *version == 0 {
                            return Err(ProvenanceError::InvalidInput(
                                "output.source.version must be >= 1".into(),
                            ));
                        }
                    }
                }
                validate_digest(content_digest, "output.contentDigest")?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum TimeCostEvidence {
    Elapsed {
        #[serde(rename = "elapsedMilliseconds")]
        elapsed_milliseconds: u64,
        #[serde(rename = "authorityGeneration")]
        authority_generation: AuthorityGeneration,
    },
    Cost {
        #[serde(rename = "costMicroUsd")]
        cost_micro_usd: u64,
        #[serde(rename = "providerId")]
        provider_id: String,
        #[serde(rename = "modelId")]
        model_id: String,
        #[serde(rename = "pricingSnapshotId")]
        pricing_snapshot_id: String,
        #[serde(rename = "usageRecordId")]
        usage_record_id: String,
        #[serde(rename = "usageDigest")]
        usage_digest: String,
    },
}

fn validate_time_cost_evidence(
    items: &[TimeCostEvidence],
    expected_authority: &AuthorityGeneration,
) -> Result<(), ProvenanceError> {
    if items.len() > MAX_TIME_COST_RECORDS {
        return Err(ProvenanceError::InvalidInput(format!(
            "timeCostEvidence exceeds {MAX_TIME_COST_RECORDS}"
        )));
    }
    let mut prev_key: Option<(u8, &str)> = None;
    for item in items {
        let sort_key = match item {
            TimeCostEvidence::Cost {
                cost_micro_usd,
                provider_id,
                model_id,
                pricing_snapshot_id,
                usage_record_id,
                usage_digest,
            } => {
                if *cost_micro_usd > MAX_COST_MICRO_USD {
                    return Err(ProvenanceError::InvalidInput(
                        "costMicroUsd exceeds bound".into(),
                    ));
                }
                validate_id(provider_id, "providerId")?;
                validate_id(model_id, "modelId")?;
                validate_id(pricing_snapshot_id, "pricingSnapshotId")?;
                validate_id(usage_record_id, "usageRecordId")?;
                validate_digest(usage_digest, "usageDigest")?;
                // "cost" sorts before "elapsed" in UTF-8 order.
                (0u8, usage_record_id.as_str())
            }
            TimeCostEvidence::Elapsed {
                elapsed_milliseconds,
                authority_generation,
            } => {
                if *elapsed_milliseconds > MAX_ELAPSED_MS {
                    return Err(ProvenanceError::InvalidInput(
                        "elapsedMilliseconds exceeds bound".into(),
                    ));
                }
                if authority_generation != expected_authority {
                    return Err(ProvenanceError::InvalidInput(
                        "elapsed authorityGeneration must match result authorityGeneration".into(),
                    ));
                }
                (1u8, "")
            }
        };
        if prev_key.is_some_and(|prev| prev >= sort_key) {
            return Err(ProvenanceError::InvalidInput(
                "timeCostEvidence must be strictly sorted and unique".into(),
            ));
        }
        let record_bytes = canonical_json_bytes(item)
            .map_err(|err| ProvenanceError::InvalidInput(format!("canonical JSON error: {err:?}")))?
            .len();
        if record_bytes > MAX_TIME_COST_RECORD_BYTES {
            return Err(ProvenanceError::Oversize {
                actual: record_bytes,
                limit: MAX_TIME_COST_RECORD_BYTES,
            });
        }
        prev_key = Some(sort_key);
    }
    Ok(())
}

fn validate_outputs_slice(outputs: &[OutputEntry]) -> Result<(), ProvenanceError> {
    if outputs.len() > MAX_DECLARED_OUTPUTS {
        return Err(ProvenanceError::InvalidInput(format!(
            "outputs exceeds {MAX_DECLARED_OUTPUTS}"
        )));
    }
    let mut prev: Option<&str> = None;
    for output in outputs {
        output.validate()?;
        let decl_id = output.declaration_id();
        if prev.is_some_and(|p| p >= decl_id) {
            return Err(ProvenanceError::InvalidInput(
                "outputs must be strictly sorted and unique by declarationId".into(),
            ));
        }
        prev = Some(decl_id);
    }
    Ok(())
}

/// Version-2 `#744` `AssignmentResultCandidate` recording producing continuation provenance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AssignmentResultCandidateV2 {
    pub schema_version: u32,
    pub assignment_identity: ChildAssignmentIdentity,
    pub predecessor: ResultPredecessor,
    pub authority_generation: AuthorityGeneration,
    pub producer_provenance: ContinuationProducerProvenance,
    pub outputs: Vec<OutputEntry>,
}

impl AssignmentResultCandidateV2 {
    pub(crate) fn is_path_backed(&self) -> bool {
        self.outputs.iter().any(OutputEntry::is_workspace_path)
    }

    pub(crate) fn validate(&self) -> Result<(), ProvenanceError> {
        if self.schema_version != 2 {
            return Err(ProvenanceError::InvalidInput(
                "AssignmentResultCandidateV2 requires schemaVersion 2".into(),
            ));
        }
        self.assignment_identity.validate()?;
        self.predecessor.validate()?;
        self.authority_generation.validate_child()?;
        self.producer_provenance.validate()?;
        if self.producer_provenance.launch_generation != self.authority_generation.generation {
            return Err(ProvenanceError::InvalidInput(
                "producerProvenance.launchGeneration must match authorityGeneration.generation"
                    .into(),
            ));
        }
        validate_outputs_slice(&self.outputs)?;
        Ok(())
    }

    pub(crate) fn digest(&self) -> Result<String, ProvenanceError> {
        self.validate()?;
        let (digest, _) = domain_digest(RESULT_CANDIDATE_V2_DOMAIN, self)?;
        Ok(digest)
    }
}

/// Version-2 finalized `#744` `AssignmentResult` manifest recording producing continuation provenance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AssignmentResultV2 {
    pub schema_version: u32,
    pub assignment_identity: ChildAssignmentIdentity,
    pub predecessor: ResultPredecessor,
    pub authority_generation: AuthorityGeneration,
    pub producer_provenance: ContinuationProducerProvenance,
    pub outputs: Vec<OutputEntry>,
    pub result_revision: u32,
    pub candidate_digest: String,
    pub time_cost_evidence: Vec<TimeCostEvidence>,
}

impl AssignmentResultV2 {
    pub(crate) fn validate(&self) -> Result<(), ProvenanceError> {
        if self.schema_version != 2 {
            return Err(ProvenanceError::InvalidInput(
                "AssignmentResultV2 requires schemaVersion 2".into(),
            ));
        }
        self.assignment_identity.validate()?;
        self.predecessor.validate()?;
        self.authority_generation.validate_child()?;
        self.producer_provenance.validate()?;
        if self.producer_provenance.launch_generation != self.authority_generation.generation {
            return Err(ProvenanceError::InvalidInput(
                "producerProvenance.launchGeneration must match authorityGeneration.generation"
                    .into(),
            ));
        }
        if !(1..=MAX_RESULT_REVISIONS).contains(&self.result_revision) {
            return Err(ProvenanceError::InvalidInput(format!(
                "resultRevision {} outside 1..={MAX_RESULT_REVISIONS}",
                self.result_revision
            )));
        }
        match &self.predecessor {
            ResultPredecessor::NoHead => {
                if self.result_revision != 1 {
                    return Err(ProvenanceError::InvalidInput(
                        "no-head predecessor requires resultRevision 1".into(),
                    ));
                }
            }
            ResultPredecessor::Revision {
                result_revision, ..
            } => {
                if *result_revision + 1 != self.result_revision {
                    return Err(ProvenanceError::InvalidInput(
                        "resultRevision must equal predecessor resultRevision + 1".into(),
                    ));
                }
            }
        }
        validate_digest(&self.candidate_digest, "candidateDigest")?;
        validate_outputs_slice(&self.outputs)?;
        validate_time_cost_evidence(&self.time_cost_evidence, &self.authority_generation)?;
        let total_bytes = canonical_json_bytes(self)
            .map_err(|err| ProvenanceError::InvalidInput(format!("canonical JSON error: {err:?}")))?
            .len();
        if total_bytes > MAX_ASSIGNMENT_RESULT_BYTES {
            return Err(ProvenanceError::Oversize {
                actual: total_bytes,
                limit: MAX_ASSIGNMENT_RESULT_BYTES,
            });
        }
        Ok(())
    }

    pub(crate) fn digest(&self) -> Result<String, ProvenanceError> {
        self.validate()?;
        let (digest, _) = domain_digest(ASSIGNMENT_RESULT_V2_DOMAIN, self)?;
        Ok(digest)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CandidateStatus {
    Pending,
    Finalized {
        result_revision: u32,
        result_digest: String,
    },
    Rejected {
        reason: String,
    },
    SupersededOnRotation {
        superseded_by_continuation_index: u32,
    },
    SupersededOnResume {
        superseded_by_launch_generation: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StoredCandidate {
    pub candidate: AssignmentResultCandidateV2,
    pub candidate_digest: String,
    pub status: CandidateStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FinalizedResultEntry {
    pub result: AssignmentResultV2,
    pub result_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CandidateSubmissionReceipt {
    pub candidate: AssignmentResultCandidateV2,
    pub candidate_digest: String,
    pub candidate_number: u32,
    pub idempotent_replay: bool,
}

#[derive(Clone, Debug)]
struct StoredCandidateIdempotency {
    request_digest: String,
    receipt: CandidateSubmissionReceipt,
}

/// Declared output slot metadata (to identify path-backed vs server-artifact declarations).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutputDeclarationSpec {
    pub id: String,
    pub kind: String,
    pub is_workspace_path: bool,
}

/// Logical `#744` evaluation provenance state anchored to one logical reservation.
#[derive(Clone, Debug)]
pub(crate) struct EvaluationProvenanceState {
    pub assignment_identity: ChildAssignmentIdentity,
    pub declarations: Vec<OutputDeclarationSpec>,
    pub candidates: Vec<StoredCandidate>,
    pub finalized_results: Vec<FinalizedResultEntry>,
    idempotency: BTreeMap<(u32, String, String, String), StoredCandidateIdempotency>,
}

impl EvaluationProvenanceState {
    pub(crate) fn new(
        assignment_identity: ChildAssignmentIdentity,
        declarations: Vec<OutputDeclarationSpec>,
    ) -> Result<Self, ProvenanceError> {
        assignment_identity.validate()?;
        if declarations.len() > MAX_DECLARED_OUTPUTS {
            return Err(ProvenanceError::InvalidInput(format!(
                "declarations exceeds {MAX_DECLARED_OUTPUTS}"
            )));
        }
        let mut prev_id: Option<&str> = None;
        for decl in &declarations {
            validate_id(&decl.id, "declaration.id")?;
            validate_id(&decl.kind, "declaration.kind")?;
            if prev_id.is_some_and(|p| p >= decl.id.as_str()) {
                return Err(ProvenanceError::InvalidInput(
                    "declarations must be strictly sorted and unique by id".into(),
                ));
            }
            prev_id = Some(decl.id.as_str());
        }
        Ok(Self {
            assignment_identity,
            declarations,
            candidates: Vec::new(),
            finalized_results: Vec::new(),
            idempotency: BTreeMap::new(),
        })
    }

    pub(crate) fn accepted_candidate_count(&self) -> u32 {
        self.candidates.len() as u32
    }

    pub(crate) fn current_result_head(&self) -> ResultPredecessor {
        match self.finalized_results.last() {
            Some(entry) => ResultPredecessor::Revision {
                result_revision: entry.result.result_revision,
                result_digest: entry.result_digest.clone(),
            },
            None => ResultPredecessor::NoHead,
        }
    }

    fn candidate_declares_path_output(&self, candidate: &AssignmentResultCandidateV2) -> bool {
        candidate.is_path_backed()
            || candidate.outputs.iter().any(|entry| {
                self.declarations
                    .iter()
                    .any(|decl| decl.id == entry.declaration_id() && decl.is_workspace_path)
            })
    }

    fn validate_outputs_against_declarations(
        &self,
        outputs: &[OutputEntry],
    ) -> Result<(), ProvenanceError> {
        validate_outputs_slice(outputs)?;
        if outputs.len() != self.declarations.len() {
            return Err(ProvenanceError::InvalidInput(
                "candidate outputs must cover every approved output declaration exactly once"
                    .into(),
            ));
        }
        for (output, decl) in outputs.iter().zip(&self.declarations) {
            if output.declaration_id() != decl.id || output.declaration_kind() != decl.kind {
                return Err(ProvenanceError::InvalidInput(format!(
                    "output declaration mismatch for {}",
                    decl.id
                )));
            }
            if let OutputEntry::Present { source, .. } = output {
                let source_is_path = matches!(source, OutputSourceVariant::WorkspacePath { .. });
                if source_is_path != decl.is_workspace_path {
                    return Err(ProvenanceError::InvalidInput(format!(
                        "output source kind mismatch for {}",
                        decl.id
                    )));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn submit_candidate(
        &mut self,
        fence: &ContinuationFence,
        caller_provenance: &ContinuationProducerProvenance,
        caller_sidecar_generation: &str,
        idempotency_key: &str,
        expected_predecessor: &ResultPredecessor,
        outputs: Vec<OutputEntry>,
    ) -> Result<CandidateSubmissionReceipt, ProvenanceError> {
        // Authenticate active producer and fence stale predecessors BEFORE idempotency or CAS.
        fence.verify_active_producer(caller_provenance, caller_sidecar_generation)?;
        validate_id(idempotency_key, "idempotencyKey")?;
        self.validate_outputs_against_declarations(&outputs)?;

        let candidate = AssignmentResultCandidateV2 {
            schema_version: 2,
            assignment_identity: self.assignment_identity.clone(),
            predecessor: expected_predecessor.clone(),
            authority_generation: AuthorityGeneration {
                kind: "child-launch".into(),
                sidecar_generation: caller_sidecar_generation.to_string(),
                generation: caller_provenance.launch_generation.clone(),
            },
            producer_provenance: caller_provenance.clone(),
            outputs,
        };

        let idem_key = (
            caller_provenance.continuation_index,
            caller_provenance.child_session_id.clone(),
            caller_provenance.launch_generation.clone(),
            idempotency_key.to_string(),
        );
        if let Some(stored) = self.idempotency.get(&idem_key) {
            let candidate_digest = candidate.digest()?;
            if stored.request_digest == candidate_digest {
                let mut replay = stored.receipt.clone();
                replay.idempotent_replay = true;
                return Ok(replay);
            }
            return Err(ProvenanceError::Conflict(
                "idempotencyKey reused with different candidate payload".into(),
            ));
        }

        // Enforce shared 32-candidate and 32-result-revision limits across all continuations
        // before rejecting a revision-32 predecessor as out of range.
        if self.candidates.len() >= MAX_CANDIDATE_SUBMISSIONS as usize {
            return Err(ProvenanceError::LimitExhausted(format!(
                "shared candidate limit of {MAX_CANDIDATE_SUBMISSIONS} exhausted"
            )));
        }
        if self.finalized_results.len() >= MAX_RESULT_REVISIONS as usize {
            return Err(ProvenanceError::LimitExhausted(format!(
                "shared result revision limit of {MAX_RESULT_REVISIONS} exhausted"
            )));
        }

        expected_predecessor.validate()?;
        let candidate_digest = candidate.digest()?;

        // Enforce #744's one-candidate-per-authority-generation rule.
        if self
            .candidates
            .iter()
            .any(|existing| existing.candidate.producer_provenance == *caller_provenance)
        {
            return Err(ProvenanceError::Conflict(
                "a candidate was already accepted for this authority generation".into(),
            ));
        }

        if expected_predecessor != &self.current_result_head() {
            return Err(ProvenanceError::Conflict(
                "expected predecessor does not match current accepted result head".into(),
            ));
        }

        let candidate_number = (self.candidates.len() as u32) + 1;
        let receipt = CandidateSubmissionReceipt {
            candidate: candidate.clone(),
            candidate_digest: candidate_digest.clone(),
            candidate_number,
            idempotent_replay: false,
        };
        self.candidates.push(StoredCandidate {
            candidate,
            candidate_digest: candidate_digest.clone(),
            status: CandidateStatus::Pending,
        });
        self.idempotency.insert(
            idem_key,
            StoredCandidateIdempotency {
                request_digest: candidate_digest,
                receipt: receipt.clone(),
            },
        );
        Ok(receipt)
    }

    /// Supersedes unfinalized path-backed candidates from predecessor continuations upon rotation.
    pub(crate) fn on_rotation(&mut self, next_continuation_index: u32) -> Vec<String> {
        let mut superseded = Vec::new();
        let path_flags: Vec<bool> = self
            .candidates
            .iter()
            .map(|entry| self.candidate_declares_path_output(&entry.candidate))
            .collect();
        for (entry, is_path_backed) in self.candidates.iter_mut().zip(path_flags) {
            if entry.status == CandidateStatus::Pending
                && entry.candidate.producer_provenance.continuation_index < next_continuation_index
                && is_path_backed
            {
                entry.status = CandidateStatus::SupersededOnRotation {
                    superseded_by_continuation_index: next_continuation_index,
                };
                superseded.push(entry.candidate_digest.clone());
            }
        }
        superseded
    }

    /// Supersedes any pending old-generation candidate (path-backed or artifact-only) on exact resume,
    /// preserving `#744`'s exact-resume semantics unchanged.
    pub(crate) fn on_exact_resume(&mut self, new_launch_generation: &str) -> Vec<String> {
        let mut superseded = Vec::new();
        for entry in &mut self.candidates {
            if entry.status == CandidateStatus::Pending
                && entry.candidate.producer_provenance.launch_generation != new_launch_generation
            {
                entry.status = CandidateStatus::SupersededOnResume {
                    superseded_by_launch_generation: new_launch_generation.to_string(),
                };
                superseded.push(entry.candidate_digest.clone());
            }
        }
        superseded
    }

    /// Finalizes a pending candidate by digest, publishing the next immutable `AssignmentResultV2`.
    pub(crate) fn finalize_candidate(
        &mut self,
        candidate_digest: &str,
        confirmed_missing_declarations: &[&str],
        time_cost_evidence: Vec<TimeCostEvidence>,
    ) -> Result<FinalizedResultEntry, ProvenanceError> {
        let Some(idx) = self
            .candidates
            .iter()
            .position(|entry| entry.candidate_digest == candidate_digest)
        else {
            return Err(ProvenanceError::InvalidInput(
                "unknown candidateDigest".into(),
            ));
        };

        match &self.candidates[idx].status {
            CandidateStatus::Finalized {
                result_revision, ..
            } => {
                let rev = *result_revision;
                let existing = self
                    .finalized_results
                    .iter()
                    .find(|entry| entry.result.result_revision == rev)
                    .cloned()
                    .ok_or_else(|| {
                        ProvenanceError::Conflict("finalized result record missing".into())
                    })?;
                return Ok(existing);
            }
            CandidateStatus::Pending => {}
            CandidateStatus::SupersededOnRotation {
                superseded_by_continuation_index,
            } => {
                return Err(ProvenanceError::Conflict(format!(
                    "candidate was superseded on rotation to continuation {superseded_by_continuation_index}"
                )));
            }
            CandidateStatus::SupersededOnResume { .. } => {
                return Err(ProvenanceError::Conflict(
                    "candidate was superseded on exact resume".into(),
                ));
            }
            CandidateStatus::Rejected { reason } => {
                return Err(ProvenanceError::Conflict(format!(
                    "candidate was already rejected: {reason}"
                )));
            }
        }

        if self.finalized_results.len() >= MAX_RESULT_REVISIONS as usize {
            return Err(ProvenanceError::LimitExhausted(format!(
                "shared result revision limit of {MAX_RESULT_REVISIONS} exhausted"
            )));
        }

        let current_head = self.current_result_head();
        let candidate = self.candidates[idx].candidate.clone();
        if candidate.predecessor != current_head {
            return Err(ProvenanceError::Conflict(
                "candidate predecessor is stale relative to current accepted result head".into(),
            ));
        }

        let missing_set: BTreeSet<&str> = confirmed_missing_declarations.iter().copied().collect();
        let declared_ids: BTreeSet<&str> = self
            .declarations
            .iter()
            .map(|decl| decl.id.as_str())
            .collect();
        if !missing_set.iter().all(|id| declared_ids.contains(id)) {
            return Err(ProvenanceError::InvalidInput(
                "confirmed_missing_declarations contains undeclared output id".into(),
            ));
        }

        let finalized_outputs: Vec<OutputEntry> = candidate
            .outputs
            .iter()
            .map(|entry| {
                if missing_set.contains(entry.declaration_id()) {
                    OutputEntry::Missing {
                        declaration_id: entry.declaration_id().to_string(),
                        declaration_kind: entry.declaration_kind().to_string(),
                    }
                } else {
                    entry.clone()
                }
            })
            .collect();

        let result_revision = (self.finalized_results.len() as u32) + 1;
        let result = AssignmentResultV2 {
            schema_version: 2,
            assignment_identity: candidate.assignment_identity,
            predecessor: candidate.predecessor,
            authority_generation: candidate.authority_generation,
            producer_provenance: candidate.producer_provenance,
            outputs: finalized_outputs,
            result_revision,
            candidate_digest: candidate_digest.to_string(),
            time_cost_evidence,
        };
        let result_digest = result.digest()?;
        let entry = FinalizedResultEntry {
            result,
            result_digest: result_digest.clone(),
        };

        self.candidates[idx].status = CandidateStatus::Finalized {
            result_revision,
            result_digest,
        };
        self.finalized_results.push(entry.clone());
        Ok(entry)
    }

    /// Records a durable finalization rejection (consumes the candidate slot without mutating result head).
    pub(crate) fn reject_candidate(
        &mut self,
        candidate_digest: &str,
        reason: impl Into<String>,
    ) -> Result<(), ProvenanceError> {
        let Some(entry) = self
            .candidates
            .iter_mut()
            .find(|entry| entry.candidate_digest == candidate_digest)
        else {
            return Err(ProvenanceError::InvalidInput(
                "unknown candidateDigest".into(),
            ));
        };
        if entry.status != CandidateStatus::Pending {
            return Err(ProvenanceError::Conflict(
                "only pending candidates can be rejected".into(),
            ));
        }
        entry.status = CandidateStatus::Rejected {
            reason: reason.into(),
        };
        Ok(())
    }
}

/// Backward-compatible projection of a legacy v1 `#744` candidate without rehashing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LegacyCandidateV1Projection {
    pub assignment_identity: ChildAssignmentIdentity,
    pub producer_provenance: ContinuationProducerProvenance,
    pub original_v1_candidate_digest: String,
    pub rehashed: bool,
}

/// Backward-compatible projection of a legacy v1 `#744` finalized result without rehashing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LegacyResultV1Projection {
    pub assignment_identity: ChildAssignmentIdentity,
    pub producer_provenance: ContinuationProducerProvenance,
    pub result_revision: u32,
    pub original_v1_candidate_digest: String,
    pub original_v1_result_digest: String,
    pub rehashed: bool,
}

fn parse_legacy_v1_identity_and_authority(
    obj: &serde_json::Map<String, Value>,
) -> Result<(ChildAssignmentIdentity, AuthorityGeneration), ProvenanceError> {
    if obj.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err(ProvenanceError::InvalidInput(
            "legacy v1 projection requires schemaVersion 1".into(),
        ));
    }
    if obj.contains_key("producerProvenance") {
        return Err(ProvenanceError::InvalidInput(
            "v1 record must not contain v2 producerProvenance field".into(),
        ));
    }
    let identity_val = obj
        .get("assignmentIdentity")
        .ok_or_else(|| ProvenanceError::InvalidInput("missing assignmentIdentity".into()))?;
    let assignment_identity: ChildAssignmentIdentity = serde_json::from_value(identity_val.clone())
        .map_err(|err| {
            ProvenanceError::InvalidInput(format!("invalid v1 assignmentIdentity: {err}"))
        })?;
    assignment_identity.validate()?;

    let auth_val = obj
        .get("authorityGeneration")
        .ok_or_else(|| ProvenanceError::InvalidInput("missing authorityGeneration".into()))?;
    let authority: AuthorityGeneration =
        serde_json::from_value(auth_val.clone()).map_err(|err| {
            ProvenanceError::InvalidInput(format!("invalid v1 authorityGeneration: {err}"))
        })?;
    authority.validate_child()?;
    Ok((assignment_identity, authority))
}

pub(crate) fn project_legacy_v1_candidate(
    v1_candidate: &Value,
) -> Result<LegacyCandidateV1Projection, ProvenanceError> {
    let obj = v1_candidate.as_object().ok_or_else(|| {
        ProvenanceError::InvalidInput("v1 candidate must be a JSON object".into())
    })?;
    let (assignment_identity, authority) = parse_legacy_v1_identity_and_authority(obj)?;

    // Compute exact v1 digest directly on original v1 JSON with zero field rewriting.
    let (original_v1_candidate_digest, _) =
        domain_digest(RESULT_CANDIDATE_V1_DOMAIN, v1_candidate)?;
    let producer_provenance = ContinuationProducerProvenance {
        continuation_index: 0,
        child_session_id: assignment_identity.child_session_id.clone(),
        launch_generation: authority.generation,
        producer_configuration_digest: None,
        failover_grant_id: None,
    };
    producer_provenance.validate()?;

    Ok(LegacyCandidateV1Projection {
        assignment_identity,
        producer_provenance,
        original_v1_candidate_digest,
        rehashed: false,
    })
}

pub(crate) fn project_legacy_v1_result(
    v1_result: &Value,
) -> Result<LegacyResultV1Projection, ProvenanceError> {
    let obj = v1_result
        .as_object()
        .ok_or_else(|| ProvenanceError::InvalidInput("v1 result must be a JSON object".into()))?;
    let (assignment_identity, authority) = parse_legacy_v1_identity_and_authority(obj)?;

    let result_revision_u64 = obj
        .get("resultRevision")
        .and_then(Value::as_u64)
        .ok_or_else(|| ProvenanceError::InvalidInput("missing resultRevision".into()))?;
    let result_revision = u32::try_from(result_revision_u64)
        .ok()
        .filter(|rev| (1..=MAX_RESULT_REVISIONS).contains(rev))
        .ok_or_else(|| ProvenanceError::InvalidInput("resultRevision outside 1..=32".into()))?;

    let original_v1_candidate_digest = obj
        .get("candidateDigest")
        .and_then(Value::as_str)
        .ok_or_else(|| ProvenanceError::InvalidInput("missing candidateDigest".into()))?
        .to_string();
    validate_digest(&original_v1_candidate_digest, "candidateDigest")?;

    // Compute exact v1 result digest directly on original v1 JSON with zero field rewriting.
    let (original_v1_result_digest, _) = domain_digest(ASSIGNMENT_RESULT_V1_DOMAIN, v1_result)?;
    let producer_provenance = ContinuationProducerProvenance {
        continuation_index: 0,
        child_session_id: assignment_identity.child_session_id.clone(),
        launch_generation: authority.generation,
        producer_configuration_digest: None,
        failover_grant_id: None,
    };
    producer_provenance.validate()?;

    Ok(LegacyResultV1Projection {
        assignment_identity,
        producer_provenance,
        result_revision,
        original_v1_candidate_digest,
        original_v1_result_digest,
        rehashed: false,
    })
}

/// Existing `#744` overall verdict vocabulary (unchanged by `#3532`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum OverallResult {
    MeetsRequirements,
    NeedsRework,
    Unassessed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CriterionVerdict {
    Satisfied,
    Unsatisfied,
    Unassessed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct EvaluatedCriterion {
    pub criterion_id: String,
    pub required: bool,
    pub verdict: CriterionVerdict,
}

/// Descriptive-only `#745` learning metadata for one logical assignment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LearningDescriptiveMetadata {
    pub continuation_count: u32,
    pub elapsed_milliseconds: Option<u64>,
    pub cost_micro_usd: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mixed_tool_failover: bool,
}

/// Pure `#744` / `#745` evaluation scoring output (strictly invariant to `continuationCount`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct EvaluationScoringSummary {
    pub overall_result: OverallResult,
    pub completeness_percent: Option<u8>,
    pub quality_rating: Option<u8>,
    pub eligible_for_learning: bool,
}

/// Complete `#745` observation projection separating scoring outputs from descriptive metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LearningObservationProjection {
    pub assignment_identity: ChildAssignmentIdentity,
    pub result_revision: u32,
    pub scoring: EvaluationScoringSummary,
    pub descriptive_metadata: LearningDescriptiveMetadata,
}

pub(crate) fn project_learning_observation(
    assignment_identity: ChildAssignmentIdentity,
    result_revision: u32,
    criteria: &[EvaluatedCriterion],
    quality_rating: Option<u8>,
    descriptive_metadata: LearningDescriptiveMetadata,
) -> Result<LearningObservationProjection, ProvenanceError> {
    assignment_identity.validate()?;
    if !(1..=MAX_RESULT_REVISIONS).contains(&result_revision) {
        return Err(ProvenanceError::InvalidInput(format!(
            "resultRevision {result_revision} outside 1..={MAX_RESULT_REVISIONS}"
        )));
    }
    if descriptive_metadata.continuation_count > MAX_CONTINUATIONS {
        return Err(ProvenanceError::InvalidInput(format!(
            "continuationCount {} exceeds hard cap {MAX_CONTINUATIONS}",
            descriptive_metadata.continuation_count
        )));
    }
    if let Some(rating) = quality_rating {
        if rating > 3 {
            return Err(ProvenanceError::InvalidInput(
                "qualityRating must be in 0..=3".into(),
            ));
        }
    }

    let mut seen_ids = BTreeSet::new();
    let mut required_total: usize = 0;
    let mut required_satisfied: usize = 0;
    let mut required_unsatisfied: usize = 0;
    let mut required_unassessed: usize = 0;

    for criterion in criteria {
        validate_id(&criterion.criterion_id, "criterionId")?;
        if !seen_ids.insert(criterion.criterion_id.as_str()) {
            return Err(ProvenanceError::InvalidInput(format!(
                "duplicate criterionId {}",
                criterion.criterion_id
            )));
        }
        if criterion.required {
            required_total += 1;
            match criterion.verdict {
                CriterionVerdict::Satisfied => required_satisfied += 1,
                CriterionVerdict::Unsatisfied => required_unsatisfied += 1,
                CriterionVerdict::Unassessed => required_unassessed += 1,
            }
        }
    }
    if required_total == 0 {
        return Err(ProvenanceError::InvalidInput(
            "at least one required criterion is required".into(),
        ));
    }

    // Exact #744 scoring rules: strictly independent of descriptive_metadata.continuation_count.
    // Below-3 quality establishes NeedsRework; unassessed quality (None) blocks MeetsRequirements
    // when no failure is established.
    let quality_failed = quality_rating.is_some_and(|rating| rating < 3);
    let quality_unassessed = quality_rating.is_none();
    let overall_result = if required_unsatisfied > 0 || quality_failed {
        OverallResult::NeedsRework
    } else if required_unassessed > 0 || quality_unassessed {
        OverallResult::Unassessed
    } else {
        OverallResult::MeetsRequirements
    };
    let completeness_percent = if required_unassessed == 0 {
        Some(((required_satisfied * 100) / required_total) as u8)
    } else {
        None
    };

    let scoring = EvaluationScoringSummary {
        overall_result,
        completeness_percent,
        quality_rating,
        eligible_for_learning: overall_result != OverallResult::Unassessed
            && !descriptive_metadata.mixed_tool_failover,
    };

    Ok(LearningObservationProjection {
        assignment_identity,
        result_revision,
        scoring,
        descriptive_metadata,
    })
}
