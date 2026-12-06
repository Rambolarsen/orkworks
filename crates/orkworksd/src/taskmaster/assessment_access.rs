//! Runtime access and legacy assessment-recommendation redaction fences.
//!
//! Legacy assessment, readiness, and improvement pipelines were removed in
//! Phase 2 of #3045 (ADR 0133). This module retains:
//! - `runtime_for` for resolving the global/test `TaskmasterRuntime`,
//! - redaction and mutability guards for any historical on-disk recommendations
//!   carrying legacy `assessment` provenance when context settings narrow, and
//! - `with_recommendations` to project workspace recommendations safely.

use super::runtime::{ContextLevel, TaskmasterSettings};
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
    }
}

pub(crate) fn reconcile_metadata(
    root: &std::path::Path,
    settings: &TaskmasterSettings,
) -> Result<(), String> {
    let store = super::store::RecommendationStore::open(root.into())
        .map_err(|_| "Assessment recommendations are unavailable")?;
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

#[cfg(not(test))]
fn reconcile_known_workspaces(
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
            continue;
        }
        let Some(origin) = crate::workspace_runtime::read_origin_file(&root) else {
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
        reconcile_metadata(
            &workspace.metadata.root_path(),
            &super::runtime::effective_settings(settings, key),
        )?;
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

fn project_workspace(
    workspace: &crate::WorkspaceState,
    recommendations: Vec<Recommendation>,
    settings: &TaskmasterSettings,
    mutating: bool,
) -> Result<Vec<Recommendation>, super::store::StoreError> {
    let mut visible = Vec::with_capacity(recommendations.len());
    for mut recommendation in recommendations {
        let original = recommendation.clone();
        redact_recommendation(&mut recommendation, settings);
        let allowed = match recommendation.assessment.as_ref() {
            None => true,
            Some(provenance) => {
                if provenance.improvement_reference.is_some() {
                    false
                } else {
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
}

/// Projects workspace recommendations, applying redaction and legacy-assessment
/// fencing while keeping ordinary Peon Observations and `brain:v2:` cards usable.
pub(crate) fn with_recommendations<T, E>(
    state: &std::sync::Arc<crate::AppState>,
    mutating: bool,
    store_error: fn(super::store::StoreError) -> E,
    action: impl FnOnce(&crate::WorkspaceState, Vec<Recommendation>) -> Result<T, E>,
) -> Result<Option<T>, E> {
    let runtime = runtime_for(state);
    let workspace = state.workspace.lock().expect("workspace lock poisoned");
    let Some(workspace) = workspace.as_ref() else {
        return Ok(None);
    };
    let recommendations = workspace.recommendation_store.list().map_err(store_error)?;
    if recommendations.iter().all(|item| item.assessment.is_none()) {
        return action(workspace, recommendations).map(Some);
    }
    let effective = runtime.status(Some(&workspace.path)).effective_settings;
    let projected =
        project_workspace(workspace, recommendations, &effective, mutating).map_err(store_error)?;
    action(workspace, projected).map(Some)
}
