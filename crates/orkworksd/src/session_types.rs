use crate::harness;
use crate::metadata;
use serde::{Deserialize, Serialize};

/// The creation-time placeholder label for a session, before anything has
/// seeded a real topic (ADR 0029). Single source of truth for both the
/// construction site (`create_session`) and the seed-once guard
/// (`terminal_runtime::is_placeholder_label`).
pub(crate) fn placeholder_label(id: &str) -> String {
    format!("Session {}", &id[..id.len().min(8)])
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PeonSchedulerState {
    Idle,
    Candidate,
    InFlight,
    Completed,
    Failed,
    Blocked,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PeonDiagnostics {
    pub(crate) scheduler_state: PeonSchedulerState,
    pub(crate) reason: Option<String>,
    pub(crate) last_attempt_at: Option<String>,
    pub(crate) last_successful_inference_at: Option<String>,
    pub(crate) provider_id: Option<String>,
    pub(crate) provider_model: Option<String>,
    pub(crate) attempt_count: Option<usize>,
    pub(crate) error_summary: Option<String>,
    pub(crate) observation_count: Option<usize>,
}

impl PeonDiagnostics {
    /// Clears the failure context left by a `Failed` attempt (these fields
    /// are also populated on `Completed`, but only cleared here) so it
    /// doesn't linger once the scheduler moves the session on to `Idle` or
    /// `Candidate`. Call only when leaving `Failed`.
    pub(crate) fn clear_failure_context(&mut self) {
        self.error_summary = None;
        self.provider_id = None;
        self.provider_model = None;
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AttentionReason {
    Approval,
    Question,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AutoArchiveWarning {
    pub(crate) warned_at: String,
    pub(crate) scheduled_at: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct SessionInfo {
    #[serde(flatten)]
    pub(crate) organization: crate::session_archive::OrganizationProjection,
    #[serde(rename = "autoArchiveWarning", skip_serializing_if = "Option::is_none")]
    pub(crate) auto_archive_warning: Option<AutoArchiveWarning>,
    #[serde(flatten)]
    pub(crate) provenance: metadata::MetadataProvenance,
    pub(crate) id: String,
    pub(crate) label: String,
    #[serde(rename = "harnessId", skip_serializing_if = "Option::is_none")]
    pub(crate) harness_id: Option<String>,
    #[serde(rename = "modelProviderId", skip_serializing_if = "Option::is_none")]
    pub(crate) model_provider_id: Option<String>,
    #[serde(rename = "modelId", skip_serializing_if = "Option::is_none")]
    pub(crate) model_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) harness: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) model: Option<String>,
    #[serde(rename = "workPhase")]
    pub(crate) work_phase: String,
    #[serde(rename = "lifecyclePhase")]
    pub(crate) lifecycle_phase: String,
    pub(crate) lifecycle: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) attention: Option<String>,
    #[serde(rename = "attentionReason", skip_serializing_if = "Option::is_none")]
    pub(crate) attention_reason: Option<AttentionReason>,
    pub(crate) status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) connectivity: Option<String>,
    #[serde(rename = "terminalOutcome", skip_serializing_if = "Option::is_none")]
    pub(crate) terminal_outcome: Option<String>,
    #[serde(rename = "startupFailure", skip_serializing_if = "Option::is_none")]
    pub(crate) startup_failure: Option<crate::startup_failure::StartupFailure>,
    pub(crate) cwd: String,
    #[serde(rename = "worktreeBinding", skip_serializing_if = "Option::is_none")]
    pub(crate) worktree_binding: Option<crate::session_location::WorktreeBinding>,
    #[serde(rename = "gitContextSource", skip_serializing_if = "Option::is_none")]
    pub(crate) git_context_source: Option<crate::session_location::GitLocationSource>,
    pub(crate) created_at: String,
    #[serde(rename = "lastActivityAt", skip_serializing_if = "Option::is_none")]
    pub(crate) last_activity_at: Option<String>,
    #[serde(rename = "lastOutputAt", skip_serializing_if = "Option::is_none")]
    pub(crate) last_output_at: Option<String>,
    #[serde(rename = "finalObservedStatus")]
    pub(crate) final_observed_status: Option<String>,
    #[serde(rename = "observedStatus")]
    pub(crate) observed_status: Option<String>,
    pub(crate) summary: Option<String>,
    #[serde(rename = "nextAction")]
    pub(crate) next_action: Option<String>,
    #[serde(rename = "needsUserInput")]
    pub(crate) needs_user_input: Option<bool>,
    #[serde(rename = "detectedQuestion")]
    pub(crate) detected_question: Option<String>,
    #[serde(rename = "suggestedOptions")]
    pub(crate) suggested_options: Option<Vec<String>>,
    #[serde(rename = "blockerDescription")]
    pub(crate) blocker_description: Option<String>,
    #[serde(rename = "failedCommand")]
    pub(crate) failed_command: Option<String>,
    #[serde(rename = "failedTest")]
    pub(crate) failed_test: Option<String>,
    #[serde(rename = "capacityHints")]
    pub(crate) capacity_hints: Option<Vec<String>>,
    #[serde(rename = "atUsageLimit", skip_serializing_if = "Option::is_none")]
    pub(crate) at_usage_limit: Option<bool>,
    #[serde(
        rename = "capacityCheckPending",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) capacity_check_pending: Option<bool>,
    #[serde(
        rename = "usageLimitResetHint",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) usage_limit_reset_hint: Option<String>,
    /// Some(true) only when the projected Capped state comes from the
    /// harness-wide capacity aggregation (a sibling session of the same
    /// harness detected the limit) instead of this session's own scan or
    /// provider evidence. Absent means the displayed capacity state, if any,
    /// is this session's own evidence. Projection-only; never persisted.
    #[serde(
        rename = "usageLimitInherited",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) usage_limit_inherited: Option<bool>,
    /// RFC3339 time of this session's own most recent usage-limit detection,
    /// projected only while the session's own `at_usage_limit` is true.
    /// Powers the aged "Capped · detected <time> ago" display so a stale
    /// latch is not presented as a current fact (issue #1082).
    #[serde(
        rename = "usageLimitLatchedAt",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) usage_limit_latched_at: Option<String>,
    /// Read-only provenance for this session's own usage-limit latch
    /// (issue #465): matched pattern, bounded ANSI-stripped row, scan source,
    /// and output timestamp. Projection-only; absent for inherited peer
    /// sessions and debug-injected capped states.
    #[serde(rename = "usageLimitEvidence", skip_serializing_if = "Option::is_none")]
    pub(crate) usage_limit_evidence: Option<UsageLimitEvidence>,
    #[serde(rename = "metadataSource")]
    pub(crate) metadata_source: Option<String>,
    #[serde(rename = "metadataConfidence")]
    pub(crate) metadata_confidence: Option<f64>,
    #[serde(rename = "repoRoot")]
    pub(crate) repo_root: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) dirty: Option<bool>,
    #[serde(rename = "changedFiles")]
    pub(crate) changed_files: Option<usize>,
    #[serde(rename = "lineChanges", skip_serializing_if = "Option::is_none")]
    pub(crate) line_changes: Option<crate::git::LineChanges>,
    #[serde(rename = "isWorktree")]
    pub(crate) is_worktree: Option<bool>,
    #[serde(rename = "conflictWarning")]
    pub(crate) conflict_warning: Option<String>,
    pub(crate) recommendation: Option<String>,
    #[serde(rename = "peonLastInference")]
    pub(crate) peon_last_inference: Option<String>,
    #[serde(rename = "peonDiagnostics", skip_serializing_if = "Option::is_none")]
    pub(crate) peon_diagnostics: Option<PeonDiagnostics>,
    #[serde(rename = "nextPromptEnabled", skip_serializing_if = "Option::is_none")]
    pub(crate) next_prompt_enabled: Option<bool>,
    #[serde(rename = "promptSuggestion", skip_serializing_if = "Option::is_none")]
    pub(crate) prompt_suggestion: Option<crate::next_prompt::Suggestion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) provider: Option<String>,
    #[serde(rename = "providerModel", skip_serializing_if = "Option::is_none")]
    pub(crate) provider_model: Option<String>,
    #[serde(rename = "providerState", skip_serializing_if = "Option::is_none")]
    pub(crate) provider_state: Option<String>,
    #[serde(rename = "memoryState")]
    pub(crate) memory_state: MemoryState,
    #[serde(rename = "resumeStrategy")]
    pub(crate) resume_strategy: harness::ResumeStrategy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) resume: Option<harness::ResumeMemory>,
    #[serde(
        rename = "resumeOptions",
        skip_serializing_if = "Vec::is_empty",
        default
    )]
    pub(crate) resume_options: Vec<metadata::ResumeOption>,
    #[serde(rename = "resumedFrom", skip_serializing_if = "Option::is_none")]
    pub(crate) resumed_from: Option<String>,
    #[serde(
        rename = "continuationLineage",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) continuation_lineage: Option<metadata::ContinuationLineage>,
    #[serde(rename = "hasOpenablePlan", skip_serializing_if = "Option::is_none")]
    pub(crate) has_openable_plan: Option<bool>,
    #[serde(rename = "planDocuments", skip_serializing_if = "Option::is_none")]
    pub(crate) plan_documents: Option<crate::branch_documents::Projection>,
}

impl SessionInfo {
    /// Attention authority is independent of descriptive work metadata. The
    /// fallback covers records produced before split provenance was stored.
    pub(crate) fn attention_source(&self) -> Option<&str> {
        self.provenance
            .attention_source
            .as_deref()
            .or(self.metadata_source.as_deref())
            .map(|source| {
                if source == "codex_hook" {
                    "agent"
                } else {
                    source
                }
            })
    }

    pub(crate) fn attention_confidence(&self) -> Option<f64> {
        if self.provenance.attention_source.is_some() {
            self.provenance.attention_confidence
        } else {
            self.metadata_confidence
        }
    }

    pub(crate) fn attention_origin(&self) -> Option<&str> {
        self.provenance
            .attention_origin
            .as_deref()
            .or_else(|| self.attention_source().map(|_| "legacy_unknown"))
    }

    /// Builds the placeholder `SessionInfo` a remembered (no live handle)
    /// session projects from, for `session_view::project_session_info`.
    ///
    /// Only `id`, `status`, `cwd`, and `created_at` carry real values here —
    /// `project_session_info` reads those four straight from `info` with no
    /// `meta` fallback, so they must mirror `meta`. Every other field is
    /// `None`/inert filler: `project_session_info` either overwrites it
    /// unconditionally from `meta` (`meta` is always `Some` for a remembered
    /// session) or falls back to it only when `meta` lacks the value, which a
    /// remembered session's `meta` — the single source of truth here, with no
    /// second live source to prefer over it — must not have either. Keeping
    /// every fallback field `None` reproduces the old `remembered_session_info`
    /// constructor's behavior, which had no fallback at all (issue #399).
    pub(crate) fn baseline_from_metadata(meta: &metadata::SessionMetadata) -> SessionInfo {
        SessionInfo {
            organization: Default::default(),
            auto_archive_warning: None,
            provenance: Default::default(),
            id: meta.id.clone(),
            label: meta.label.clone(),
            harness_id: None,
            model_provider_id: None,
            model_id: None,
            harness: None,
            model: None,
            work_phase: String::new(),
            lifecycle_phase: String::new(),
            lifecycle: String::new(),
            attention: None,
            attention_reason: None,
            status: meta.status.clone(),
            connectivity: None,
            terminal_outcome: None,
            startup_failure: meta.startup_failure.clone(),
            worktree_binding: meta.worktree_binding.clone(),
            git_context_source: None,
            cwd: meta.cwd.clone(),
            created_at: meta.created_at.clone(),
            last_activity_at: None,
            last_output_at: None,
            final_observed_status: None,
            observed_status: None,
            summary: None,
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            at_usage_limit: None,
            capacity_check_pending: None,
            usage_limit_reset_hint: None,
            usage_limit_inherited: None,
            usage_limit_latched_at: None,
            usage_limit_evidence: None,
            metadata_source: None,
            metadata_confidence: None,
            repo_root: None,
            branch: None,
            dirty: None,
            changed_files: None,
            line_changes: None,
            is_worktree: None,
            conflict_warning: None,
            recommendation: None,
            peon_last_inference: None,
            prompt_suggestion: None,
            peon_diagnostics: None,
            next_prompt_enabled: None,
            provider: None,
            provider_model: None,
            provider_state: None,
            memory_state: MemoryState::Remembered,
            resume_strategy: harness::ResumeStrategy::None,
            resume: None,
            resume_options: vec![],
            resumed_from: None,
            continuation_lineage: None,
            has_openable_plan: None,
            plan_documents: None,
        }
    }

    pub(crate) fn has_live_runtime(&self) -> bool {
        matches!(
            self.lifecycle.as_str(),
            "creating" | "alive" | "stopping" | "ending"
        ) && matches!(
            self.lifecycle_phase.as_str(),
            "creating" | "active" | "ending"
        )
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UsageLimitEvidenceSource {
    LineSnapshot,
    RawScanBuffer,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UsageLimitEvidence {
    pub(crate) pattern: String,
    pub(crate) matched_row: String,
    pub(crate) source: UsageLimitEvidenceSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) observed_at: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MemoryState {
    Live,
    Remembered,
    Resumable,
    Unsupported,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attention_accessors_use_split_provenance_and_normalize_legacy_hook_source() {
        let mut info = test_session_info("id", "Label", "/tmp", "running", "now");
        info.metadata_source = Some("codex_hook".into());
        info.metadata_confidence = Some(0.6);
        assert_eq!(info.attention_source(), Some("agent"));
        assert_eq!(info.attention_confidence(), Some(0.6));
        assert_eq!(info.attention_origin(), Some("legacy_unknown"));

        info.provenance.attention_source = Some("peon".into());
        info.provenance.attention_confidence = Some(0.9);
        info.provenance.attention_origin = Some("peon".into());
        assert_eq!(info.attention_source(), Some("peon"));
        assert_eq!(info.attention_confidence(), Some(0.9));
        assert_eq!(info.attention_origin(), Some("peon"));

        info.provenance.attention_confidence = None;
        assert_eq!(info.attention_confidence(), None);
    }

    fn test_session_info(
        id: impl Into<String>,
        label: impl Into<String>,
        cwd: impl Into<String>,
        status: impl Into<String>,
        created_at: impl Into<String>,
    ) -> SessionInfo {
        let created_at = created_at.into();
        SessionInfo {
            worktree_binding: None,
            git_context_source: None,
            organization: Default::default(),
            auto_archive_warning: None,
            provenance: Default::default(),
            id: id.into(),
            label: label.into(),
            harness_id: None,
            model_provider_id: None,
            model_id: None,
            harness: None,
            model: None,
            work_phase: "unknown".into(),
            lifecycle_phase: "active".into(),
            lifecycle: "alive".into(),
            attention: None,
            attention_reason: None,
            status: status.into(),
            connectivity: None,
            terminal_outcome: None,
            startup_failure: None,
            cwd: cwd.into(),
            created_at: created_at.clone(),
            last_activity_at: Some(created_at),
            last_output_at: None,
            final_observed_status: None,
            observed_status: None,
            summary: None,
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            at_usage_limit: None,
            capacity_check_pending: None,
            usage_limit_reset_hint: None,
            usage_limit_inherited: None,
            usage_limit_latched_at: None,
            usage_limit_evidence: None,
            metadata_source: None,
            metadata_confidence: None,
            repo_root: None,
            branch: None,
            dirty: None,
            changed_files: None,
            line_changes: None,
            is_worktree: None,
            conflict_warning: None,
            recommendation: None,
            peon_last_inference: None,
            prompt_suggestion: None,
            peon_diagnostics: None,
            next_prompt_enabled: None,
            provider: None,
            provider_model: None,
            provider_state: None,
            memory_state: MemoryState::Live,
            resume_strategy: harness::ResumeStrategy::None,
            resume: None,
            resume_options: vec![],
            resumed_from: None,
            continuation_lineage: None,
            has_openable_plan: None,
            plan_documents: None,
        }
    }

    #[test]
    fn live_runtime_excludes_terminal_lifecycle_states() {
        let mut info = test_session_info("target", "Target", "/tmp", "running", "now");
        assert!(info.has_live_runtime());

        info.lifecycle = "creating".into();
        info.lifecycle_phase = "creating".into();
        assert!(info.has_live_runtime());

        info.lifecycle = "dead".into();
        assert!(!info.has_live_runtime());

        info.lifecycle = "stopping".into();
        info.lifecycle_phase = "ending".into();
        assert!(info.has_live_runtime());

        info.lifecycle = "dead".into();
        info.lifecycle_phase = "ended".into();
        assert!(!info.has_live_runtime());
    }

    #[test]
    fn session_info_serializes_provider_fields() {
        let info = SessionInfo {
            harness_id: Some("codex".into()),
            model_provider_id: Some("openrouter".into()),
            model_id: Some("gpt-5".into()),
            observed_status: Some("waiting_for_input".into()),
            summary: Some("Needs approval".into()),
            next_action: Some("Choose an option".into()),
            needs_user_input: Some(true),
            detected_question: Some("Proceed?".into()),
            suggested_options: Some(vec!["yes".into(), "no".into()]),
            metadata_source: Some("process".into()),
            metadata_confidence: Some(1.0),
            provider: Some("Claude Code".into()),
            provider_model: Some("sonnet".into()),
            provider_state: Some("healthy".into()),
            ..test_session_info("test", "Test", "/tmp", "running", "now")
        };

        let json = serde_json::to_string(&info).unwrap();
        assert!(json.contains("\"harnessId\":\"codex\""));
        assert!(json.contains("\"modelProviderId\":\"openrouter\""));
        assert!(json.contains("\"modelId\":\"gpt-5\""));
        assert!(json.contains("\"provider\":\"Claude Code\""));
        assert!(json.contains("\"providerModel\":\"sonnet\""));
        assert!(json.contains("\"providerState\":\"healthy\""));
    }

    #[test]
    fn session_info_serializes_peon_diagnostics_contract() {
        let info = SessionInfo {
            peon_diagnostics: Some(PeonDiagnostics {
                scheduler_state: PeonSchedulerState::InFlight,
                reason: Some("inference_completed".into()),
                last_attempt_at: Some("2026-08-27T10:00:00Z".into()),
                last_successful_inference_at: Some("2026-08-27T10:00:01Z".into()),
                provider_id: Some("ollama".into()),
                provider_model: Some("llama3.2".into()),
                attempt_count: Some(2),
                error_summary: Some("previous provider timed out".into()),
                observation_count: Some(3),
            }),
            ..test_session_info("test", "Test", "/tmp", "running", "now")
        };

        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(
            json["peonDiagnostics"],
            serde_json::json!({
                "schedulerState": "in_flight",
                "reason": "inference_completed",
                "lastAttemptAt": "2026-08-27T10:00:00Z",
                "lastSuccessfulInferenceAt": "2026-08-27T10:00:01Z",
                "providerId": "ollama",
                "providerModel": "llama3.2",
                "attemptCount": 2,
                "errorSummary": "previous provider timed out",
                "observationCount": 3,
            })
        );
    }

    #[test]
    fn session_info_omits_absent_peon_diagnostics() {
        let info = test_session_info("test", "Test", "/tmp", "running", "now");
        let json = serde_json::to_value(&info).unwrap();

        assert!(json.get("peonDiagnostics").is_none(), "unexpected {json}");
    }

    #[test]
    fn session_info_includes_metadata_fields() {
        let info = SessionInfo {
            observed_status: Some("waiting_for_input".into()),
            summary: Some("Needs approval".into()),
            next_action: Some("Choose an option".into()),
            needs_user_input: Some(true),
            detected_question: Some("Proceed?".into()),
            suggested_options: Some(vec!["yes".into(), "no".into()]),
            metadata_source: Some("process".into()),
            metadata_confidence: Some(1.0),
            ..test_session_info("test", "Test", "/tmp", "running", "now")
        };
        let json = serde_json::to_string(&info).unwrap();
        assert!(json.contains("\"metadataSource\":\"process\""));
        assert!(json.contains("\"metadataConfidence\":1.0"));
        assert!(json.contains("\"observedStatus\":\"waiting_for_input\""));
        assert!(json.contains("\"needsUserInput\":true"));
    }

    #[test]
    fn session_info_serializes_capacity_check_pending() {
        let info = SessionInfo {
            capacity_check_pending: Some(true),
            ..test_session_info("test", "Test", "/tmp", "running", "now")
        };

        let json = serde_json::to_string(&info).unwrap();
        assert!(json.contains("\"capacityCheckPending\":true"));
    }

    #[test]
    fn session_info_serializes_last_output_at() {
        let info = SessionInfo {
            last_output_at: Some("2026-07-29T10:00:00Z".into()),
            ..test_session_info("test", "Test", "/tmp", "running", "now")
        };

        let json = serde_json::to_string(&info).unwrap();
        assert!(json.contains("\"lastOutputAt\":\"2026-07-29T10:00:00Z\""));
    }

    #[test]
    fn session_info_without_metadata_is_valid() {
        let info = test_session_info("test", "Test", "/tmp", "creating", "now");
        let json = serde_json::to_string(&info).unwrap();
        assert!(json.contains("\"metadataSource\":null"));
        assert!(json.contains("\"metadataConfidence\":null"));
    }

    #[test]
    fn session_info_json_pins_public_key_shape_without_snapshot_and_terminal_bookkeeping_keys() {
        // Pins SessionInfo's static serde shape only (issue #394): the public
        // finalObservedStatus key exists and the internal snapshot/terminal
        // bookkeeping keys on SessionMetadata are not part of this struct's
        // output. The snapshot->value extraction behavior is pinned separately
        // by session_view's merge_live_session_info_extracts_only_the_snapshot_value.
        let info = test_session_info("s7", "Label", "/tmp", "ended", "now");
        let json = serde_json::to_string(&info).unwrap();
        assert!(json.contains("\"finalObservedStatus\":null"));
        assert!(!json.contains("finalObservedStatusSnapshot"));
        assert!(!json.contains("pendingTerminalStatus"));
        assert!(!json.contains("endingObservedStatusSnapshot"));
    }
}
