//! Access fences and redaction for persisted recommendation records.
use super::runtime::{ContextLevel, TaskmasterSettings};
use super::store::{RecommendationStore, StoreError};
use super::{Recommendation, RecommendationStatus};

const REDACTED_SUMMARY: &str = "Assessment evidence was redacted after context access changed.";

pub(crate) fn access_narrowed(
    previous: ContextLevel,
    excluded: &[String],
    current: &TaskmasterSettings,
) -> bool {
    fn rank(level: ContextLevel) -> u8 {
        match level {
            ContextLevel::SessionObservations => 0,
            ContextLevel::WorkflowContext => 1,
            ContextLevel::SourceCode => 2,
        }
    }
    rank(current.context_level) < rank(previous)
        || current.excluded_paths.iter().any(|new| {
            !excluded
                .iter()
                .any(|old| super::context::path_is_excluded(new, old))
        })
}

pub(crate) fn redact_recommendation(
    recommendation: &mut Recommendation,
    settings: &TaskmasterSettings,
) {
    let Some(provenance) = &recommendation.assessment else {
        return;
    };
    if !access_narrowed(
        provenance.context_level,
        &provenance.excluded_paths,
        settings,
    ) {
        return;
    }
    recommendation.repository_evidence.retain(|fact| {
        super::context::fact_is_permitted(
            &fact.path,
            settings.context_level,
            &settings.excluded_paths,
        )
    });
    if provenance.improvement_reference.is_some() {
        recommendation.knowledge_evidence.clear();
    }
    recommendation.title = "Assessment evidence access changed".into();
    recommendation.summary = REDACTED_SUMMARY.into();
    recommendation.reason.clear();
    recommendation.evidence.clear();
    recommendation.suggested_prompt = None;
    recommendation
        .workflow_improvement
        .proposed_improvement
        .clear();
    recommendation.workflow_improvement.expected_benefit.clear();
    recommendation.proposed_change = None;
    let provenance = recommendation
        .assessment
        .as_mut()
        .expect("assessment provenance");
    provenance.access_redacted = true;
    provenance.readiness_reference = None;
    if let Some(packet) = recommendation.completion_packet.as_mut() {
        packet.action.prompt = REDACTED_SUMMARY.into();
        packet.action.scope = REDACTED_SUMMARY.into();
        packet.subject.scope = REDACTED_SUMMARY.into();
        packet.subject.changed_paths.retain(|path| {
            super::context::fact_is_permitted(
                path,
                settings.context_level,
                &settings.excluded_paths,
            )
        });
        if let Some(verification) = packet.verification.as_mut() {
            verification.command = REDACTED_SUMMARY.into();
        }
        for issue in packet
            .missing_evidence
            .iter_mut()
            .chain(packet.conflicting_evidence.iter_mut())
        {
            issue.detail = REDACTED_SUMMARY.into();
        }
        // Approval, fingerprints and lineage are immutable audit identities, not
        // authority for the sanitized action. Every mutation rejects the marker.
    }
}

/// Runs `work` on the recommendations kept at `root`, a workspace that is not open
/// here if it uses SQL. `None` when a SQL workspace has no recommendation files.
fn with_recommendations_at<T>(
    root: &std::path::Path,
    work: impl FnOnce(&RecommendationStore) -> Result<T, StoreError>,
) -> Result<Option<T>, StoreError> {
    match RecommendationStore::open(root.into()) {
        Err(StoreError::SqlAuthorityRequired) => {
            if !root.join("recommendations").exists() {
                return Ok(None);
            }
            let (store, _lease) =
                crate::session_application::sql_writes::recommendations_of_closed_workspace(root)?;
            work(&store).map(Some)
        }
        store => work(&store?).map(Some),
    }
}

pub(crate) fn reconcile_metadata(
    root: &std::path::Path,
    settings: &TaskmasterSettings,
) -> Result<(), String> {
    with_recommendations_at(root, |store| Ok(reconcile_store(store, settings)))
        .map_err(|_| "Assessment recommendations are unavailable")?
        .unwrap_or(Ok(()))
}

pub(crate) fn reconcile_store(
    store: &RecommendationStore,
    settings: &TaskmasterSettings,
) -> Result<(), String> {
    for mut recommendation in store
        .list()
        .map_err(|_| "Assessment recommendations are unavailable")?
    {
        let original = recommendation.clone();
        redact_recommendation(&mut recommendation, settings);
        if recommendation != original {
            store
                .put(&recommendation)
                .map_err(|_| "Assessment evidence redaction could not be saved")?;
        }
    }
    Ok(())
}

/// Validates a redacted packet as history without rebinding its old approval.
pub(crate) fn validate_redacted_packet(
    packet: &super::completion::CompletionPacket,
    workspace: &str,
) -> Result<(), String> {
    let fingerprint =
        |value: &str| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit());
    if packet.action.prompt != REDACTED_SUMMARY
        || packet.action.scope != REDACTED_SUMMARY
        || packet.subject.scope != REDACTED_SUMMARY
        || packet
            .verification
            .as_ref()
            .is_some_and(|verification| verification.command != REDACTED_SUMMARY)
        || packet
            .missing_evidence
            .iter()
            .chain(packet.conflicting_evidence.iter())
            .any(|issue| issue.detail != REDACTED_SUMMARY)
        || !fingerprint(&packet.evidence_fingerprint)
        || packet.approval.as_ref().is_some_and(|approval| {
            approval.evidence_fingerprint != packet.evidence_fingerprint
                || !fingerprint(&approval.action_fingerprint)
        })
    {
        return Err("Redacted assessment packet history is invalid".into());
    }
    // The clone verifies remaining structural invariants only. Never persist its
    // synthetic hashes or return it as an approvable/actionable packet.
    let mut structural = packet.clone();
    structural.evidence_fingerprint = structural.computed_evidence_fingerprint();
    let action_fingerprint = structural.action_fingerprint();
    if let Some(approval) = structural.approval.as_mut() {
        approval.evidence_fingerprint = structural.evidence_fingerprint.clone();
        approval.action_fingerprint = action_fingerprint;
    }
    structural.validate(workspace)
}

pub(crate) fn ensure_mutable(
    recommendation: &Recommendation,
) -> Result<(), super::store::StoreError> {
    if recommendation
        .assessment
        .as_ref()
        .is_some_and(|provenance| provenance.access_redacted)
    {
        return Err(super::store::StoreError::InvalidTransition);
    }
    Ok(())
}

pub(crate) fn reconcile_known_workspaces(
    metadata_root: &std::path::Path,
    settings: &TaskmasterSettings,
    active_metadata_root: Option<&std::path::Path>,
) -> Result<(), String> {
    let entries = match std::fs::read_dir(metadata_root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("Known workspace metadata is unavailable".into()),
    };
    for entry in entries {
        let entry = entry.map_err(|_| "Known workspace metadata is unavailable")?;
        if !entry
            .file_type()
            .map_err(|_| "Known workspace metadata is unavailable")?
            .is_dir()
        {
            continue;
        }
        let root = entry.path();
        if active_metadata_root == Some(root.as_path()) {
            // The active workspace is reconciled separately under its lock.
            continue;
        }
        let Some(origin) = crate::workspace_runtime::read_origin_file(&root) else {
            if root.join("recommendations").exists() {
                let has_assessment_or_unreadable =
                    with_recommendations_at(&root, |store| store.list()).map_or(true, |items| {
                        let mut items = items.iter().flatten();
                        items.any(|item| item.assessment.is_some())
                    });
                if has_assessment_or_unreadable {
                    return Err("Assessment workspace identity is unavailable".into());
                }
            }
            continue;
        };
        let key = origin
            .canonical_path
            .to_str()
            .ok_or("Assessment workspace identity is unavailable")?;
        let effective = super::runtime::effective_settings(settings, key);
        reconcile_metadata(&root, &effective)?;
    }
    Ok(())
}

/// Called under the runtime persistence guard before new settings are durable.
pub(crate) fn reconcile_settings(
    state: &std::sync::Arc<crate::AppState>,
    settings: &TaskmasterSettings,
) -> Result<(), String> {
    let workspace = state
        .workspace
        .lock()
        .map_err(|_| "Workspace state is unavailable")?;
    #[cfg(not(test))]
    if let Some(root) = crate::workspace_runtime::orkworks_workspaces_root() {
        let active_root = workspace
            .as_ref()
            .map(|workspace| workspace.metadata.root_path());
        reconcile_known_workspaces(&root, settings, active_root.as_deref())?;
    }
    if let Some(workspace) = workspace.as_ref() {
        let key = workspace
            .path
            .to_str()
            .ok_or("Workspace identity is unavailable")?;
        let effective = super::runtime::effective_settings(settings, key);
        if workspace.metadata.sql_store().is_some() {
            reconcile_store(&workspace.recommendation_store, &effective)?;
        } else {
            reconcile_metadata(&workspace.metadata.root_path(), &effective)?;
        }
    }
    Ok(())
}

pub(crate) fn runtime_for(state: &crate::AppState) -> super::runtime::TaskmasterRuntime {
    #[cfg(test)]
    let root = state
        .workspace
        .lock()
        .expect("workspace lock poisoned")
        .as_ref()
        .map(|workspace| workspace.metadata.root_path().join("taskmaster"))
        .unwrap_or_else(|| std::env::temp_dir().join("orkworks-taskmaster-test"));
    #[cfg(not(test))]
    let root = {
        let _ = state;
        super::runtime::taskmaster_global_dir()
            .unwrap_or_else(|| std::env::temp_dir().join("orkworks-taskmaster"))
    };
    super::runtime::TaskmasterRuntime::open(root)
}

pub(crate) fn with_recommendations<T, E>(
    state: &std::sync::Arc<crate::AppState>,
    mutating: bool,
    store_error: fn(super::store::StoreError) -> E,
    action: impl FnOnce(&crate::WorkspaceState, Vec<Recommendation>) -> Result<T, E>,
) -> Result<Option<T>, E> {
    let (path, instance) = {
        let workspace = state.workspace.lock().expect("workspace lock poisoned");
        let Some(workspace) = workspace.as_ref() else {
            return Ok(None);
        };
        let recommendations = workspace.recommendation_store.list().map_err(store_error)?;
        if recommendations.iter().all(|item| item.assessment.is_none()) {
            return action(workspace, recommendations).map(Some);
        }
        (
            workspace.path.clone(),
            workspace.workflow_observations.instance_id(),
        )
    };
    let runtime = runtime_for(state);
    let mut action = Some(action);
    let guarded = runtime.with_workspace_settings(&path, |settings| {
        let workspace = state.workspace.lock().expect("workspace lock poisoned");
        let Some(workspace) = workspace.as_ref().filter(|workspace| {
            workspace.path == path && workspace.workflow_observations.instance_id() == instance
        }) else {
            return None;
        };
        let projected = (|| {
            let mut visible = Vec::new();
            for mut recommendation in workspace.recommendation_store.list()? {
                let original = recommendation.clone();
                redact_recommendation(&mut recommendation, settings);
                let allowed = match recommendation.assessment.as_ref() {
                    None => true,
                    Some(provenance) if provenance.improvement_reference.is_some() => false,
                    Some(_) => {
                        let active = matches!(
                            recommendation.status,
                            RecommendationStatus::Proposed
                                | RecommendationStatus::Accepted
                                | RecommendationStatus::Executing
                        );
                        if active {
                            if mutating && recommendation.status == RecommendationStatus::Proposed {
                                recommendation.status = RecommendationStatus::Superseded;
                                recommendation.updated_at = chrono::Utc::now().to_rfc3339();
                            }
                            false
                        } else {
                            true
                        }
                    }
                };
                if mutating && recommendation != original {
                    workspace.recommendation_store.put(&recommendation)?;
                }
                if allowed {
                    visible.push(recommendation);
                }
            }
            Ok(visible)
        })();
        Some(projected.map_err(store_error).and_then(|recommendations| {
            action.take().expect("single consumer action")(workspace, recommendations)
        }))
    });
    match guarded {
        Ok(Some(result)) => result.map(Some),
        Ok(None) => Ok(None),
        Err(_) => {
            let workspace = state.workspace.lock().map_err(|_| {
                store_error(super::store::StoreError::Recovery(
                    "Workspace state is unavailable".into(),
                ))
            })?;
            let Some(workspace) = workspace.as_ref().filter(|workspace| {
                workspace.path == path && workspace.workflow_observations.instance_id() == instance
            }) else {
                return Ok(None);
            };
            let ordinary = workspace
                .recommendation_store
                .list()
                .map_err(store_error)?
                .into_iter()
                .filter(|item| item.assessment.is_none())
                .collect();
            action.take().expect("single consumer action")(workspace, ordinary).map(Some)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taskmaster::completion::{
        CompletionApproval, CompletionEvidenceIssue, CompletionEvidenceIssueKind,
    };
    use crate::taskmaster::{
        AssessmentProvenance, ImprovementIntent, ImprovementReference, KnowledgeEvidence,
        RecommendationConfidence, RecommendationType, RepositoryEvidence, TargetSurface,
        WorkflowImprovement,
    };
    use crate::workflow_observations::Impact;

    fn assessment_recommendation_fixture(
        id: &str,
        status: RecommendationStatus,
        context_level: ContextLevel,
    ) -> Recommendation {
        Recommendation {
            assessment: Some(AssessmentProvenance {
                improvement_reference: None,
                sql_sources: None,
                readiness_reference: None,
                access_redacted: false,
                id: format!("assessment-{id}"),
                input_fingerprint: "f".repeat(64),
                context_level,
                excluded_paths: Vec::new(),
            }),
            brain_analysis: None,
            id: id.into(),
            workspace_id: "workspace-1".into(),
            chain_id: format!("chain-{id}"),
            chain_depth: 0,
            recommendation_type: RecommendationType::ImproveWorkflow,
            status,
            priority: Impact::Medium,
            title: "Original assessment title".into(),
            summary: "Original assessment summary".into(),
            reason: vec!["Original assessment reason".into()],
            evidence: Vec::new(),
            repository_evidence: vec![
                RepositoryEvidence {
                    path: "AGENTS.md".into(),
                    sha256: "a".repeat(64),
                    excerpt: "Workflow guide".into(),
                    observed_at: "2026-10-17T10:00:00Z".into(),
                },
                RepositoryEvidence {
                    path: "src/private.rs".into(),
                    sha256: "b".repeat(64),
                    excerpt: "Private source".into(),
                    observed_at: "2026-10-17T10:00:00Z".into(),
                },
            ],
            knowledge_evidence: vec![KnowledgeEvidence {
                page_id: "concepts/verification.md".into(),
                title: "Verification".into(),
                status: "published".into(),
                bundle_version: "v1".into(),
                sha256: "c".repeat(64),
                excerpt: "Verify before completion.".into(),
            }],
            source_session_ids: Vec::new(),
            target_session_id: None,
            suggested_harness_id: None,
            suggested_model: None,
            suggested_working_directory: None,
            suggested_prompt: Some("Original prompt".into()),
            confidence: RecommendationConfidence::Medium,
            requires_approval: false,
            dedupe_key: format!("assessment:v1:documentation:{id}"),
            created_at: "2026-10-17T10:00:00Z".into(),
            updated_at: "2026-10-17T10:00:00Z".into(),
            expires_at: None,
            workflow_improvement: WorkflowImprovement {
                proposed_improvement: "Original improvement".into(),
                target_surface: TargetSurface::Documentation,
                observation_ids: Vec::new(),
                recurrence_count: 1,
                affected_session_ids: Vec::new(),
                impact: Impact::Medium,
                expected_benefit: "Original benefit".into(),
                supersedes_recommendation_id: None,
                dismissal_watermark: None,
            },
            completion_packet: None,
            audit: None,
            rollup_member_ids: Vec::new(),
            rollup_member_dedupe_keys: Vec::new(),
            rollup_generation: None,
            rolled_up_by: None,
            proposed_change: None,
        }
    }

    #[test]
    fn narrowing_detects_levels_and_new_prefixes_without_treating_expansion_as_narrowing() {
        let mut settings = TaskmasterSettings::default();
        assert!(access_narrowed(ContextLevel::SourceCode, &[], &settings));
        assert!(!access_narrowed(
            ContextLevel::SessionObservations,
            &[],
            &settings
        ));
        settings.excluded_paths = vec!["private/docs".into()];
        assert!(access_narrowed(
            ContextLevel::WorkflowContext,
            &[],
            &settings
        ));
        assert!(!access_narrowed(
            ContextLevel::WorkflowContext,
            &["private".into()],
            &settings
        ));
        assert!(access_narrowed(
            ContextLevel::WorkflowContext,
            &["private/docs".into()],
            &TaskmasterSettings {
                excluded_paths: vec!["private".into()],
                ..settings
            }
        ));
    }

    #[test]
    fn redact_recommendation_strips_prose_and_preserves_valid_redacted_packet_and_immutability() {
        let mut recommendation = assessment_recommendation_fixture(
            "rec-redact",
            RecommendationStatus::Completed,
            ContextLevel::SourceCode,
        );
        let mut packet = super::super::completion_tests::test_packet();
        packet.subject.changed_paths = vec!["AGENTS.md".into(), "src/private.rs".into()];
        packet.missing_evidence = vec![CompletionEvidenceIssue {
            kind: CompletionEvidenceIssueKind::Missing,
            detail: "Sensitive missing detail".into(),
        }];
        packet.readiness = packet.derived_readiness();
        packet.evidence_fingerprint = packet.computed_evidence_fingerprint();
        packet.approval = Some(CompletionApproval {
            approver: "user".into(),
            approved_at: "2026-10-17T10:01:00Z".into(),
            revision: packet.revision,
            evidence_fingerprint: packet.evidence_fingerprint.clone(),
            action_fingerprint: packet.action_fingerprint(),
            idempotency_key: "approve-1".into(),
        });
        recommendation.completion_packet = Some(packet);

        assert!(ensure_mutable(&recommendation).is_ok());

        let narrowed = TaskmasterSettings {
            context_level: ContextLevel::WorkflowContext,
            ..TaskmasterSettings::default()
        };
        redact_recommendation(&mut recommendation, &narrowed);

        assert!(recommendation.assessment.as_ref().unwrap().access_redacted);
        assert_eq!(recommendation.summary, REDACTED_SUMMARY);
        assert!(recommendation.reason.is_empty());
        assert!(recommendation.suggested_prompt.is_none());
        assert_eq!(recommendation.repository_evidence.len(), 1);
        assert_eq!(recommendation.repository_evidence[0].path, "AGENTS.md");
        assert!(matches!(
            ensure_mutable(&recommendation),
            Err(super::super::store::StoreError::InvalidTransition)
        ));
        let redacted_packet = recommendation.completion_packet.as_ref().unwrap();
        assert_eq!(redacted_packet.subject.changed_paths, vec!["AGENTS.md"]);
        validate_redacted_packet(redacted_packet, &recommendation.workspace_id).unwrap();
    }

    #[test]
    fn with_recommendations_fails_closed_on_active_legacy_assessments_and_improvement_history() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let workspace_id = dir.path().display().to_string();

        let mut active_proposed = assessment_recommendation_fixture(
            "legacy-proposed",
            RecommendationStatus::Proposed,
            ContextLevel::WorkflowContext,
        );
        active_proposed.workspace_id = workspace_id.clone();

        let mut active_executing = assessment_recommendation_fixture(
            "legacy-executing",
            RecommendationStatus::Executing,
            ContextLevel::WorkflowContext,
        );
        active_executing.workspace_id = workspace_id.clone();

        let mut completed_legacy = assessment_recommendation_fixture(
            "legacy-completed",
            RecommendationStatus::Completed,
            ContextLevel::SourceCode,
        );
        completed_legacy.workspace_id = workspace_id.clone();

        let mut completed_improvement = assessment_recommendation_fixture(
            "legacy-improvement-completed",
            RecommendationStatus::Completed,
            ContextLevel::WorkflowContext,
        );
        completed_improvement.workspace_id = workspace_id.clone();
        completed_improvement
            .assessment
            .as_mut()
            .unwrap()
            .improvement_reference = Some(ImprovementReference {
            version: 3,
            intent: ImprovementIntent::Implementation,
        });

        {
            let lock = state.workspace.lock().unwrap();
            let store = &lock.as_ref().unwrap().recommendation_store;
            store.put(&active_proposed).unwrap();
            store.put(&active_executing).unwrap();
            store.put(&completed_legacy).unwrap();
            store.put(&completed_improvement).unwrap();
        }

        // Read-only projection hides active legacy assessments and all improvement records,
        // while keeping terminal non-improvement legacy history (redacted for narrowed access).
        let read_visible = with_recommendations(&state, false, |e| e, |_, items| Ok(items))
            .unwrap()
            .unwrap();
        assert_eq!(read_visible.len(), 1);
        assert_eq!(read_visible[0].id, "legacy-completed");
        assert!(read_visible[0].assessment.as_ref().unwrap().access_redacted);
        assert_eq!(read_visible[0].summary, REDACTED_SUMMARY);

        // Read-only projection must not rewrite stored status.
        {
            let lock = state.workspace.lock().unwrap();
            let store = &lock.as_ref().unwrap().recommendation_store;
            assert_eq!(
                store.get("legacy-proposed").unwrap().unwrap().status,
                RecommendationStatus::Proposed
            );
        }

        // Mutating projection supersedes active legacy Proposed assessments on disk
        // and still hides active legacy Executing records and improvement history.
        let write_visible = with_recommendations(&state, true, |e| e, |_, items| Ok(items))
            .unwrap()
            .unwrap();
        assert_eq!(write_visible.len(), 1);
        assert_eq!(write_visible[0].id, "legacy-completed");

        let lock = state.workspace.lock().unwrap();
        let store = &lock.as_ref().unwrap().recommendation_store;
        assert_eq!(
            store.get("legacy-proposed").unwrap().unwrap().status,
            RecommendationStatus::Superseded
        );
        assert_eq!(
            store.get("legacy-executing").unwrap().unwrap().status,
            RecommendationStatus::Executing
        );
    }

    #[test]
    fn reconcile_known_workspaces_redacts_other_workspaces_and_rejects_originless_assessment_dirs()
    {
        let dir = tempfile::tempdir().unwrap();
        let metadata_root = dir.path().join("workspaces");
        let known_dir = metadata_root.join("ws-known");
        std::fs::create_dir_all(&known_dir).unwrap();
        let target_workspace = dir.path().join("repo");
        std::fs::create_dir_all(&target_workspace).unwrap();
        crate::workspace_runtime::write_origin_file_if_absent(&known_dir, &target_workspace);

        let store = super::super::store::RecommendationStore::open(known_dir.clone()).unwrap();
        let card = assessment_recommendation_fixture(
            "rec-other-ws",
            RecommendationStatus::Completed,
            ContextLevel::SourceCode,
        );
        store.put(&card).unwrap();

        let narrowed = TaskmasterSettings {
            context_level: ContextLevel::WorkflowContext,
            ..TaskmasterSettings::default()
        };
        reconcile_known_workspaces(&metadata_root, &narrowed, None).unwrap();
        let saved = store.get("rec-other-ws").unwrap().unwrap();
        assert!(saved.assessment.as_ref().unwrap().access_redacted);
        assert_eq!(saved.summary, REDACTED_SUMMARY);

        // An origin-less directory containing an assessment record fails closed.
        let orphan_dir = metadata_root.join("ws-orphan");
        let orphan_store =
            super::super::store::RecommendationStore::open(orphan_dir.clone()).unwrap();
        orphan_store.put(&card).unwrap();
        assert!(reconcile_known_workspaces(&metadata_root, &narrowed, None).is_err());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn a_switched_workspace_that_is_not_open_is_redacted_under_its_lease() {
        use crate::session_application::sql_writes::leased_recommendations;
        use crate::workspace_runtime::WorkspaceLease;
        let dir = tempfile::tempdir().unwrap();
        let metadata_root = dir.path().join("workspaces");
        let root = metadata_root.join("ws-1");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        crate::workspace_runtime::write_origin_file_if_absent(&root, &repo);
        let narrowed = TaskmasterSettings {
            context_level: ContextLevel::WorkflowContext,
            ..TaskmasterSettings::default()
        };
        let sessions = crate::session_store::SessionStore::initialize(root.clone(), "repo".into());
        sessions.await.unwrap().close().await.unwrap();
        // Without recommendation files there is nothing to redact, or to lease.
        let _ = std::fs::remove_dir(root.join("recommendations"));
        reconcile_known_workspaces(&metadata_root, &narrowed, None).unwrap();

        std::fs::create_dir_all(root.join("recommendations")).unwrap();
        let lease = std::sync::Arc::new(WorkspaceLease::acquire(&root).unwrap());
        let open = leased_recommendations(&root, &lease).unwrap();
        open.put(&assessment_recommendation_fixture(
            "rec-switched",
            RecommendationStatus::Completed,
            ContextLevel::SourceCode,
        ))
        .unwrap();
        // Another owner has it open, so nobody can promise the redaction.
        assert!(reconcile_known_workspaces(&metadata_root, &narrowed, None).is_err());
        let saved = open.get("rec-switched").unwrap().unwrap();
        assert!(!saved.assessment.unwrap().access_redacted);

        drop(lease);
        assert!(matches!(open.list(), Err(StoreError::SqlAuthorityRequired)));
        reconcile_known_workspaces(&metadata_root, &narrowed, None).unwrap();
        let lease = std::sync::Arc::new(WorkspaceLease::acquire(&root).unwrap());
        let open = leased_recommendations(&root, &lease).unwrap();
        let saved = open.get("rec-switched").unwrap().unwrap();
        assert!(saved.assessment.unwrap().access_redacted);
        assert_eq!(saved.summary, REDACTED_SUMMARY);
        // A replaced directory is not the one that was opened.
        std::fs::rename(root.join("recommendations"), root.join("moved")).unwrap();
        std::fs::create_dir(root.join("recommendations")).unwrap();
        assert!(matches!(open.list(), Err(StoreError::Recovery(_))));
    }
}
