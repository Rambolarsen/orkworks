//! Version-2 `#742` research report streams with continuation provenance and v1 compatibility.

use super::{
    domain_digest, validate_digest, validate_id, validate_root_relative_path, validate_text,
    ContinuationFence, ContinuationProducerProvenance, ProvenanceError, MAX_CONTINUATIONS,
    MAX_REPORT_BYTES, MAX_REPORT_VERSIONS,
};
use crate::taskmaster::coordinator::canonical_json_bytes;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const STREAM_KEY_V2_DOMAIN: &str = "orkworks.research-report-stream-key.v2";
pub(crate) const RESEARCH_REPORT_V2_DOMAIN: &str = "orkworks.research-report.v2";
pub(crate) const RESEARCH_REPORT_V1_DOMAIN: &str = "orkworks.research-report.v1";
pub(crate) const EVIDENCE_SOURCE_V2_DOMAIN: &str = "orkworks.assignment-evidence-source.v2";
pub(crate) const EVIDENCE_SOURCE_V1_DOMAIN: &str = "orkworks.assignment-evidence-source.v1";

const MAX_PLAN_REVISION: u64 = 64;
const MAX_QUESTIONS: usize = 32;
const MAX_FINDINGS: usize = 32;
const MAX_EVIDENCE_REFS: usize = 64;
const MAX_AGGREGATE_TEXT_ITEMS: usize = 16;
const MAX_TEXT_BYTES: usize = 2048;
const MAX_REFERENCE_BYTES: usize = 1024;
const MAX_FINDING_BYTES: usize = 2048;

/// Version-2 logical report stream key anchored to one logical reservation (no `childSessionId`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ResearchReportStreamKeyV2 {
    pub workspace_id: String,
    pub run_id: String,
    pub plan_id: String,
    pub plan_revision: u64,
    pub task_id: String,
    pub reservation_id: String,
    pub configuration_digest: String,
}

impl ResearchReportStreamKeyV2 {
    pub(crate) fn validate(&self) -> Result<(), ProvenanceError> {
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
        validate_id(&self.reservation_id, "reservationId")?;
        validate_digest(&self.configuration_digest, "configurationDigest")?;
        Ok(())
    }

    pub(crate) fn digest(&self) -> Result<String, ProvenanceError> {
        self.validate()?;
        let (digest, _) = domain_digest(STREAM_KEY_V2_DOMAIN, self)?;
        Ok(digest)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ReportAuthorKind {
    Child,
    User,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReportAuthor {
    pub kind: ReportAuthorKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum FindingClassification {
    Established,
    Inferred,
    Unverified,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReportFinding {
    pub question_ids: Vec<String>,
    pub answer: String,
    pub evidence_reference_ids: Vec<String>,
    pub classification: FindingClassification,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum ReportEvidenceReference {
    File {
        id: String,
        path: String,
        revision: String,
        location: String,
        #[serde(rename = "excerptDigest")]
        excerpt_digest: String,
    },
    Url {
        id: String,
        url: String,
        #[serde(rename = "retrievedAt")]
        retrieved_at: String,
        #[serde(rename = "excerptDigest")]
        excerpt_digest: String,
    },
}

impl ReportEvidenceReference {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::File { id, .. } | Self::Url { id, .. } => id,
        }
    }

    fn validate(&self) -> Result<(), ProvenanceError> {
        match self {
            Self::File {
                id,
                path,
                revision,
                location,
                excerpt_digest,
            } => {
                validate_id(id, "evidenceReference.id")?;
                validate_root_relative_path(path, "evidenceReference.path")?;
                validate_text(revision, 1, MAX_TEXT_BYTES, "evidenceReference.revision")?;
                validate_text(location, 1, MAX_TEXT_BYTES, "evidenceReference.location")?;
                validate_digest(excerpt_digest, "evidenceReference.excerptDigest")?;
            }
            Self::Url {
                id,
                url,
                retrieved_at,
                excerpt_digest,
            } => {
                validate_id(id, "evidenceReference.id")?;
                crate::taskmaster::child_sources::reports::validate_uri_str(url).map_err(
                    |err| {
                        ProvenanceError::InvalidInput(format!("evidenceReference.url: {}", err.0))
                    },
                )?;
                crate::taskmaster::child_sources::reports::validate_utc_time_str(retrieved_at)
                    .map_err(|err| {
                        ProvenanceError::InvalidInput(format!(
                            "evidenceReference.retrievedAt: {}",
                            err.0
                        ))
                    })?;
                validate_digest(excerpt_digest, "evidenceReference.excerptDigest")?;
            }
        }
        let bytes = canonical_json_bytes(self).map_err(|err| {
            ProvenanceError::InvalidInput(format!("canonical JSON error: {err:?}"))
        })?;
        if bytes.len() > MAX_REFERENCE_BYTES {
            return Err(ProvenanceError::Oversize {
                actual: bytes.len(),
                limit: MAX_REFERENCE_BYTES,
            });
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ResearchReportHead {
    pub report_id: String,
    pub report_version: u32,
    pub content_digest: String,
}

/// Caller-supplied report body fields before sidecar provenance/digest sealing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ResearchReportV2Draft {
    pub report_id: String,
    pub report_version: u32,
    pub question_ids: Vec<String>,
    pub findings: Vec<ReportFinding>,
    pub uncertainties: Vec<String>,
    pub blockers: Vec<String>,
    pub evidence_references: Vec<ReportEvidenceReference>,
    pub recommendations: Vec<String>,
    pub limitations: Vec<String>,
}

/// Unsigned canonical body used to compute `ResearchReportV2::content_digest`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResearchReportV2DigestBody<'a> {
    schema_version: u32,
    report_id: &'a str,
    report_version: u32,
    run_id: &'a str,
    plan_id: &'a str,
    plan_revision: u64,
    task_id: &'a str,
    reservation_id: &'a str,
    continuation_index: u32,
    child_session_id: &'a str,
    configuration_digest: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    producer_configuration_digest: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failover_grant_id: Option<&'a str>,
    sidecar_generation: &'a str,
    launch_generation: &'a str,
    question_ids: &'a [String],
    findings: &'a [ReportFinding],
    uncertainties: &'a [String],
    blockers: &'a [String],
    evidence_references: &'a [ReportEvidenceReference],
    recommendations: &'a [String],
    limitations: &'a [String],
    author: &'a ReportAuthor,
}

/// Sealed immutable version-2 `#742` research report with continuation producer provenance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ResearchReportV2 {
    pub schema_version: u32,
    pub report_id: String,
    pub report_version: u32,
    pub run_id: String,
    pub plan_id: String,
    pub plan_revision: u64,
    pub task_id: String,
    pub reservation_id: String,
    pub continuation_index: u32,
    pub child_session_id: String,
    pub configuration_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub producer_configuration_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failover_grant_id: Option<String>,
    pub sidecar_generation: String,
    pub launch_generation: String,
    pub question_ids: Vec<String>,
    pub findings: Vec<ReportFinding>,
    pub uncertainties: Vec<String>,
    pub blockers: Vec<String>,
    pub evidence_references: Vec<ReportEvidenceReference>,
    pub recommendations: Vec<String>,
    pub limitations: Vec<String>,
    pub author: ReportAuthor,
    pub content_digest: String,
}

impl ResearchReportV2 {
    pub(crate) fn producer_provenance(&self) -> ContinuationProducerProvenance {
        ContinuationProducerProvenance {
            continuation_index: self.continuation_index,
            child_session_id: self.child_session_id.clone(),
            launch_generation: self.launch_generation.clone(),
            producer_configuration_digest: self.producer_configuration_digest.clone(),
            failover_grant_id: self.failover_grant_id.clone(),
        }
    }

    pub(crate) fn head(&self) -> ResearchReportHead {
        ResearchReportHead {
            report_id: self.report_id.clone(),
            report_version: self.report_version,
            content_digest: self.content_digest.clone(),
        }
    }

    fn compute_content_digest(&self) -> Result<String, ProvenanceError> {
        let body = ResearchReportV2DigestBody {
            schema_version: self.schema_version,
            report_id: &self.report_id,
            report_version: self.report_version,
            run_id: &self.run_id,
            plan_id: &self.plan_id,
            plan_revision: self.plan_revision,
            task_id: &self.task_id,
            reservation_id: &self.reservation_id,
            continuation_index: self.continuation_index,
            child_session_id: &self.child_session_id,
            configuration_digest: &self.configuration_digest,
            producer_configuration_digest: self.producer_configuration_digest.as_deref(),
            failover_grant_id: self.failover_grant_id.as_deref(),
            sidecar_generation: &self.sidecar_generation,
            launch_generation: &self.launch_generation,
            question_ids: &self.question_ids,
            findings: &self.findings,
            uncertainties: &self.uncertainties,
            blockers: &self.blockers,
            evidence_references: &self.evidence_references,
            recommendations: &self.recommendations,
            limitations: &self.limitations,
            author: &self.author,
        };
        let (digest, _) = domain_digest(RESEARCH_REPORT_V2_DOMAIN, &body)?;
        Ok(digest)
    }

    pub(crate) fn validate_digest(&self) -> Result<usize, ProvenanceError> {
        if self.schema_version != 2 {
            return Err(ProvenanceError::InvalidInput(
                "ResearchReportV2 requires schemaVersion 2".into(),
            ));
        }
        validate_id(&self.report_id, "reportId")?;
        self.producer_provenance().validate()?;
        validate_digest(&self.sidecar_generation, "sidecarGeneration")?;
        if !(1..=MAX_REPORT_VERSIONS).contains(&self.report_version) {
            return Err(ProvenanceError::InvalidInput(format!(
                "reportVersion {} outside 1..={MAX_REPORT_VERSIONS}",
                self.report_version
            )));
        }
        validate_report_body(ReportBodyView {
            question_ids: &self.question_ids,
            expected_question_ids: None,
            evidence_references: &self.evidence_references,
            findings: &self.findings,
            uncertainties: &self.uncertainties,
            blockers: &self.blockers,
            recommendations: &self.recommendations,
            limitations: &self.limitations,
        })?;
        validate_digest(&self.content_digest, "contentDigest")?;
        let expected = self.compute_content_digest()?;
        if self.content_digest != expected {
            return Err(ProvenanceError::InvalidInput(
                "ResearchReportV2 contentDigest mismatch".into(),
            ));
        }
        let bytes = canonical_json_bytes(self).map_err(|err| {
            ProvenanceError::InvalidInput(format!("canonical JSON error: {err:?}"))
        })?;
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(ProvenanceError::Oversize {
                actual: bytes.len(),
                limit: MAX_REPORT_BYTES,
            });
        }
        Ok(bytes.len())
    }
}

/// Authorized cross-tool failover configuration transition anchored to a continuation slot
/// (ADR 0160). Subsequent same-tool continuations `m > continuation_index` inherit the latest
/// transition with `t.continuation_index <= m` until another failover transition occurs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AuthorizedFailoverTransition {
    pub continuation_index: u32,
    pub producer_configuration_digest: String,
    pub failover_grant_id: String,
}

impl AuthorizedFailoverTransition {
    pub(crate) fn validate(&self) -> Result<(), ProvenanceError> {
        if self.continuation_index == 0 || self.continuation_index > MAX_CONTINUATIONS {
            return Err(ProvenanceError::InvalidInput(format!(
                "failover transition continuationIndex {} outside 1..={MAX_CONTINUATIONS}",
                self.continuation_index
            )));
        }
        validate_digest(
            &self.producer_configuration_digest,
            "producerConfigurationDigest",
        )?;
        validate_id(&self.failover_grant_id, "failoverGrantId")?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReportIdentityV2 {
    pub workspace_id: String,
    pub run_id: String,
    pub plan_id: String,
    pub plan_revision: u64,
    pub task_id: String,
    pub reservation_id: String,
    pub continuation_index: u32,
    pub child_session_id: String,
    pub configuration_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub producer_configuration_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failover_grant_id: Option<String>,
    pub sidecar_generation: String,
    pub launch_generation: String,
    pub report_id: String,
    pub report_version: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReportEvidenceSourceV2 {
    pub schema_version: u32,
    pub source_kind: String,
    pub report_identity: ReportIdentityV2,
    pub size_bytes: usize,
    pub content_digest: String,
}

impl ReportEvidenceSourceV2 {
    pub(crate) fn from_report(
        stream_key: &ResearchReportStreamKeyV2,
        report: &ResearchReportV2,
    ) -> Result<(Self, String), ProvenanceError> {
        Self::from_report_with_transitions(stream_key, report, &[])
    }

    pub(crate) fn from_report_with_transitions(
        stream_key: &ResearchReportStreamKeyV2,
        report: &ResearchReportV2,
        failover_transitions: &[AuthorizedFailoverTransition],
    ) -> Result<(Self, String), ProvenanceError> {
        stream_key.validate()?;
        let size_bytes = report.validate_digest()?;
        if report.run_id != stream_key.run_id
            || report.plan_id != stream_key.plan_id
            || report.plan_revision != stream_key.plan_revision
            || report.task_id != stream_key.task_id
            || report.reservation_id != stream_key.reservation_id
            || report.configuration_digest != stream_key.configuration_digest
        {
            return Err(ProvenanceError::Conflict(
                "report does not match logical stream key".into(),
            ));
        }
        let expected_transition = failover_transitions
            .iter()
            .filter(|t| t.continuation_index <= report.continuation_index)
            .max_by_key(|t| t.continuation_index);
        match (
            expected_transition,
            report.producer_configuration_digest.as_deref(),
            report.failover_grant_id.as_deref(),
        ) {
            (None, None, None) => {}
            (Some(transition), Some(digest), Some(grant_id))
                if digest == transition.producer_configuration_digest
                    && grant_id == transition.failover_grant_id => {}
            _ => {
                return Err(ProvenanceError::Conflict(
                    "report producerConfigurationDigest/failoverGrantId does not match authorized failover transitions"
                        .into(),
                ));
            }
        }
        let source = Self {
            schema_version: 2,
            source_kind: "research-report".into(),
            report_identity: ReportIdentityV2 {
                workspace_id: stream_key.workspace_id.clone(),
                run_id: report.run_id.clone(),
                plan_id: report.plan_id.clone(),
                plan_revision: report.plan_revision,
                task_id: report.task_id.clone(),
                reservation_id: report.reservation_id.clone(),
                continuation_index: report.continuation_index,
                child_session_id: report.child_session_id.clone(),
                configuration_digest: report.configuration_digest.clone(),
                producer_configuration_digest: report.producer_configuration_digest.clone(),
                failover_grant_id: report.failover_grant_id.clone(),
                sidecar_generation: report.sidecar_generation.clone(),
                launch_generation: report.launch_generation.clone(),
                report_id: report.report_id.clone(),
                report_version: report.report_version,
            },
            size_bytes,
            content_digest: report.content_digest.clone(),
        };
        let (key, _) = domain_digest(EVIDENCE_SOURCE_V2_DOMAIN, &source)?;
        Ok((source, key))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReportSubmissionReceipt {
    pub report: ResearchReportV2,
    pub head: ResearchReportHead,
    pub evidence_source: ReportEvidenceSourceV2,
    pub evidence_source_key: String,
    pub idempotent_replay: bool,
}

#[derive(Clone, Debug)]
struct StoredReportIdempotency {
    request_digest: String,
    receipt: ReportSubmissionReceipt,
}

/// Logical version-2 `#742` report stream state shared across continuations `0..=4`.
#[derive(Clone, Debug)]
pub(crate) struct ReportStreamV2State {
    pub stream_key: ResearchReportStreamKeyV2,
    pub assigned_question_ids: Vec<String>,
    pub versions: Vec<ResearchReportV2>,
    pub failover_transitions: Vec<AuthorizedFailoverTransition>,
    idempotency: BTreeMap<(u32, String, String, String), StoredReportIdempotency>,
}

impl ReportStreamV2State {
    pub(crate) fn new(
        stream_key: ResearchReportStreamKeyV2,
        assigned_question_ids: Vec<String>,
    ) -> Result<Self, ProvenanceError> {
        stream_key.validate()?;
        validate_sorted_unique_ids(&assigned_question_ids, 1, MAX_QUESTIONS, "questionIds")?;
        Ok(Self {
            stream_key,
            assigned_question_ids,
            versions: Vec::new(),
            failover_transitions: Vec::new(),
            idempotency: BTreeMap::new(),
        })
    }

    /// Registers an authorized ADR 0160 cross-tool failover configuration transition on this
    /// logical `#742` stream without rotating `stream_key.configuration_digest`.
    pub(crate) fn register_failover_transition(
        &mut self,
        transition: AuthorizedFailoverTransition,
    ) -> Result<(), ProvenanceError> {
        transition.validate()?;
        if let Some(last) = self.failover_transitions.last() {
            if transition.continuation_index <= last.continuation_index {
                return Err(ProvenanceError::Conflict(format!(
                    "failover transition continuationIndex {} must be strictly greater than {}",
                    transition.continuation_index, last.continuation_index
                )));
            }
        }
        self.failover_transitions.push(transition);
        Ok(())
    }

    pub(crate) fn head(&self) -> Option<ResearchReportHead> {
        self.versions.last().map(ResearchReportV2::head)
    }

    pub(crate) fn version_count(&self) -> usize {
        self.versions.len()
    }

    pub(crate) fn submit_child_report(
        &mut self,
        fence: &ContinuationFence,
        caller_provenance: &ContinuationProducerProvenance,
        caller_sidecar_generation: &str,
        idempotency_key: &str,
        expected_head: Option<&ResearchReportHead>,
        draft: &ResearchReportV2Draft,
    ) -> Result<ReportSubmissionReceipt, ProvenanceError> {
        // Authenticate active producer and fence stale predecessors BEFORE idempotency or CAS.
        fence.verify_active_producer(caller_provenance, caller_sidecar_generation)?;
        validate_id(idempotency_key, "idempotencyKey")?;
        self.validate_draft(draft)?;

        // Check shared 8-version cap before sealing version-bounded descriptor.
        if draft.report_version == 0 {
            return Err(ProvenanceError::InvalidInput(
                "reportVersion must be >= 1".into(),
            ));
        }

        let mut sealed_report = ResearchReportV2 {
            schema_version: 2,
            report_id: draft.report_id.clone(),
            report_version: draft.report_version,
            run_id: self.stream_key.run_id.clone(),
            plan_id: self.stream_key.plan_id.clone(),
            plan_revision: self.stream_key.plan_revision,
            task_id: self.stream_key.task_id.clone(),
            reservation_id: self.stream_key.reservation_id.clone(),
            continuation_index: caller_provenance.continuation_index,
            child_session_id: caller_provenance.child_session_id.clone(),
            configuration_digest: self.stream_key.configuration_digest.clone(),
            producer_configuration_digest: caller_provenance.producer_configuration_digest.clone(),
            failover_grant_id: caller_provenance.failover_grant_id.clone(),
            sidecar_generation: caller_sidecar_generation.to_string(),
            launch_generation: caller_provenance.launch_generation.clone(),
            question_ids: draft.question_ids.clone(),
            findings: draft.findings.clone(),
            uncertainties: draft.uncertainties.clone(),
            blockers: draft.blockers.clone(),
            evidence_references: draft.evidence_references.clone(),
            recommendations: draft.recommendations.clone(),
            limitations: draft.limitations.clone(),
            author: ReportAuthor {
                kind: ReportAuthorKind::Child,
            },
            content_digest: String::new(),
        };
        sealed_report.content_digest = sealed_report.compute_content_digest()?;
        let canonical_size = canonical_json_bytes(&sealed_report)
            .map_err(|err| ProvenanceError::InvalidInput(format!("canonical JSON error: {err:?}")))?
            .len();
        if canonical_size > MAX_REPORT_BYTES {
            return Err(ProvenanceError::Oversize {
                actual: canonical_size,
                limit: MAX_REPORT_BYTES,
            });
        }

        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct IdempotencyFingerprint<'a> {
            expected_head: Option<&'a ResearchReportHead>,
            content_digest: &'a str,
        }
        let (request_digest, _) = domain_digest(
            "orkworks.research-report-request.v2",
            &IdempotencyFingerprint {
                expected_head,
                content_digest: &sealed_report.content_digest,
            },
        )?;
        let idem_key = (
            caller_provenance.continuation_index,
            caller_provenance.child_session_id.clone(),
            caller_provenance.launch_generation.clone(),
            idempotency_key.to_string(),
        );
        if let Some(stored) = self.idempotency.get(&idem_key) {
            if stored.request_digest == request_digest {
                let mut replay = stored.receipt.clone();
                replay.idempotent_replay = true;
                return Ok(replay);
            }
            return Err(ProvenanceError::Conflict(
                "idempotencyKey reused with different report payload".into(),
            ));
        }

        if self.versions.len() >= MAX_REPORT_VERSIONS as usize
            || draft.report_version > MAX_REPORT_VERSIONS
        {
            return Err(ProvenanceError::LimitExhausted(format!(
                "shared report stream cap of {MAX_REPORT_VERSIONS} versions exhausted"
            )));
        }

        match self.head() {
            None => {
                if expected_head.is_some() {
                    return Err(ProvenanceError::Conflict(
                        "initial report submission requires expectedReportHead = null".into(),
                    ));
                }
                if draft.report_version != 1 {
                    return Err(ProvenanceError::Conflict(
                        "initial report submission requires reportVersion = 1".into(),
                    ));
                }
            }
            Some(current_head) => {
                if expected_head != Some(&current_head) {
                    return Err(ProvenanceError::Conflict(
                        "expectedReportHead does not match current stream head".into(),
                    ));
                }
                if draft.report_id != current_head.report_id {
                    return Err(ProvenanceError::Conflict(
                        "reportId must remain invariant across stream versions".into(),
                    ));
                }
                let expected_version = current_head.report_version.saturating_add(1);
                if draft.report_version != expected_version {
                    return Err(ProvenanceError::Conflict(format!(
                        "expected reportVersion {expected_version}, got {}",
                        draft.report_version
                    )));
                }
            }
        }

        let (evidence_source, evidence_source_key) =
            ReportEvidenceSourceV2::from_report_with_transitions(
                &self.stream_key,
                &sealed_report,
                &self.failover_transitions,
            )?;
        let head = sealed_report.head();
        let receipt = ReportSubmissionReceipt {
            report: sealed_report.clone(),
            head,
            evidence_source,
            evidence_source_key,
            idempotent_replay: false,
        };
        self.versions.push(sealed_report);
        self.idempotency.insert(
            idem_key,
            StoredReportIdempotency {
                request_digest,
                receipt: receipt.clone(),
            },
        );
        Ok(receipt)
    }

    fn validate_draft(&self, draft: &ResearchReportV2Draft) -> Result<(), ProvenanceError> {
        validate_id(&draft.report_id, "reportId")?;
        validate_report_body(ReportBodyView {
            question_ids: &draft.question_ids,
            expected_question_ids: Some(&self.assigned_question_ids),
            evidence_references: &draft.evidence_references,
            findings: &draft.findings,
            uncertainties: &draft.uncertainties,
            blockers: &draft.blockers,
            recommendations: &draft.recommendations,
            limitations: &draft.limitations,
        })
    }
}

struct ReportBodyView<'a> {
    question_ids: &'a [String],
    expected_question_ids: Option<&'a [String]>,
    evidence_references: &'a [ReportEvidenceReference],
    findings: &'a [ReportFinding],
    uncertainties: &'a [String],
    blockers: &'a [String],
    recommendations: &'a [String],
    limitations: &'a [String],
}

fn validate_report_body(body: ReportBodyView<'_>) -> Result<(), ProvenanceError> {
    validate_sorted_unique_ids(body.question_ids, 1, MAX_QUESTIONS, "questionIds")?;
    if let Some(assigned) = body.expected_question_ids {
        if body.question_ids != assigned {
            return Err(ProvenanceError::InvalidInput(
                "report questionIds must match assigned task questions".into(),
            ));
        }
    }

    if body.evidence_references.len() > MAX_EVIDENCE_REFS {
        return Err(ProvenanceError::InvalidInput(format!(
            "evidenceReferences exceeds {MAX_EVIDENCE_REFS}"
        )));
    }
    let mut ref_ids = BTreeSet::new();
    let mut prev_ref_id: Option<&str> = None;
    for reference in body.evidence_references {
        reference.validate()?;
        let id = reference.id();
        if prev_ref_id.is_some_and(|prev| prev >= id) || !ref_ids.insert(id) {
            return Err(ProvenanceError::InvalidInput(
                "evidenceReferences must be sorted and unique by id".into(),
            ));
        }
        prev_ref_id = Some(id);
    }

    if body.findings.len() > MAX_FINDINGS {
        return Err(ProvenanceError::InvalidInput(format!(
            "findings exceeds {MAX_FINDINGS}"
        )));
    }
    let question_set: BTreeSet<&str> = body.question_ids.iter().map(String::as_str).collect();
    for finding in body.findings {
        validate_sorted_unique_ids(
            &finding.question_ids,
            1,
            MAX_QUESTIONS,
            "finding.questionIds",
        )?;
        if !finding
            .question_ids
            .iter()
            .all(|q| question_set.contains(q.as_str()))
        {
            return Err(ProvenanceError::InvalidInput(
                "finding references unassigned questionId".into(),
            ));
        }
        validate_text(&finding.answer, 1, MAX_TEXT_BYTES, "finding.answer")?;
        validate_sorted_unique_ids(
            &finding.evidence_reference_ids,
            0,
            MAX_EVIDENCE_REFS,
            "finding.evidenceReferenceIds",
        )?;
        if !finding
            .evidence_reference_ids
            .iter()
            .all(|r| ref_ids.contains(r.as_str()))
        {
            return Err(ProvenanceError::InvalidInput(
                "finding references undeclared evidenceReferenceId".into(),
            ));
        }
        if finding.classification == FindingClassification::Established
            && finding.evidence_reference_ids.is_empty()
        {
            return Err(ProvenanceError::InvalidInput(
                "established finding requires at least one evidence reference".into(),
            ));
        }
        let finding_bytes = canonical_json_bytes(finding).map_err(|err| {
            ProvenanceError::InvalidInput(format!("canonical JSON error: {err:?}"))
        })?;
        if finding_bytes.len() > MAX_FINDING_BYTES {
            return Err(ProvenanceError::Oversize {
                actual: finding_bytes.len(),
                limit: MAX_FINDING_BYTES,
            });
        }
    }

    for (field, items) in [
        ("uncertainties", body.uncertainties),
        ("blockers", body.blockers),
        ("recommendations", body.recommendations),
        ("limitations", body.limitations),
    ] {
        if items.len() > MAX_AGGREGATE_TEXT_ITEMS {
            return Err(ProvenanceError::InvalidInput(format!(
                "{field} exceeds {MAX_AGGREGATE_TEXT_ITEMS}"
            )));
        }
        for item in items {
            validate_text(item, 1, MAX_TEXT_BYTES, field)?;
        }
    }
    if body.uncertainties.len() + body.blockers.len() > MAX_AGGREGATE_TEXT_ITEMS
        || body.recommendations.len() + body.limitations.len() > MAX_AGGREGATE_TEXT_ITEMS
    {
        return Err(ProvenanceError::InvalidInput(
            "report aggregate text count exceeds 16".into(),
        ));
    }

    Ok(())
}

fn validate_sorted_unique_ids(
    ids: &[String],
    min: usize,
    max: usize,
    field: &str,
) -> Result<(), ProvenanceError> {
    if ids.len() < min || ids.len() > max {
        return Err(ProvenanceError::InvalidInput(format!(
            "{field} length {} outside {min}..={max}",
            ids.len()
        )));
    }
    let mut prev: Option<&str> = None;
    for id in ids {
        validate_id(id, field)?;
        if prev.is_some_and(|p| p >= id.as_str()) {
            return Err(ProvenanceError::InvalidInput(format!(
                "{field} must be strictly sorted and unique"
            )));
        }
        prev = Some(id.as_str());
    }
    Ok(())
}

/// Backward-compatible projection of a legacy v1 `#742` report with zero historical rehashing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LegacyReportV1Projection {
    pub logical_stream_key: ResearchReportStreamKeyV2,
    pub producer_provenance: ContinuationProducerProvenance,
    pub report_id: String,
    pub report_version: u32,
    pub original_v1_content_digest: String,
    pub rehashed: bool,
}

pub(crate) fn project_legacy_v1_report(
    workspace_id: &str,
    v1_report: &Value,
) -> Result<LegacyReportV1Projection, ProvenanceError> {
    validate_id(workspace_id, "workspaceId")?;
    let obj = v1_report
        .as_object()
        .ok_or_else(|| ProvenanceError::InvalidInput("v1 report must be a JSON object".into()))?;
    if obj.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err(ProvenanceError::InvalidInput(
            "legacy report projection requires schemaVersion 1".into(),
        ));
    }
    if obj.contains_key("continuationIndex") {
        return Err(ProvenanceError::InvalidInput(
            "v1 report must not contain v2 continuationIndex field".into(),
        ));
    }

    let req_str = |key: &'static str| -> Result<String, ProvenanceError> {
        obj.get(key)
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| ProvenanceError::InvalidInput(format!("missing string field {key}")))
    };

    let report_id = req_str("reportId")?;
    validate_id(&report_id, "reportId")?;
    let report_version_u64 = obj
        .get("reportVersion")
        .and_then(Value::as_u64)
        .ok_or_else(|| ProvenanceError::InvalidInput("missing reportVersion".into()))?;
    let report_version = u32::try_from(report_version_u64)
        .ok()
        .filter(|v| (1..=MAX_REPORT_VERSIONS).contains(v))
        .ok_or_else(|| ProvenanceError::InvalidInput("reportVersion outside 1..=8".into()))?;

    let plan_revision = obj
        .get("planRevision")
        .and_then(Value::as_u64)
        .ok_or_else(|| ProvenanceError::InvalidInput("missing planRevision".into()))?;

    let logical_stream_key = ResearchReportStreamKeyV2 {
        workspace_id: workspace_id.to_string(),
        run_id: req_str("runId")?,
        plan_id: req_str("planId")?,
        plan_revision,
        task_id: req_str("taskId")?,
        reservation_id: req_str("reservationId")?,
        configuration_digest: req_str("configurationDigest")?,
    };
    logical_stream_key.validate()?;

    let producer_provenance = ContinuationProducerProvenance {
        continuation_index: 0,
        child_session_id: req_str("childSessionId")?,
        launch_generation: req_str("launchGeneration")?,
        producer_configuration_digest: None,
        failover_grant_id: None,
    };
    producer_provenance.validate()?;

    let original_v1_content_digest = req_str("contentDigest")?;
    validate_digest(&original_v1_content_digest, "contentDigest")?;

    // Verify original v1 digest in place without rewriting or rehashing under v2.
    let mut body = obj.clone();
    body.remove("contentDigest");
    let (verified_v1_digest, _) = domain_digest(RESEARCH_REPORT_V1_DOMAIN, &Value::Object(body))?;
    if verified_v1_digest != original_v1_content_digest {
        return Err(ProvenanceError::InvalidInput(
            "v1 report contentDigest does not match orkworks.research-report.v1".into(),
        ));
    }

    Ok(LegacyReportV1Projection {
        logical_stream_key,
        producer_provenance,
        report_id,
        report_version,
        original_v1_content_digest,
        rehashed: false,
    })
}
