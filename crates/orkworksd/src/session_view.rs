use crate::git;
use crate::harness;
use crate::harness::registry::{ResolvedHarness, ResolvedHarnessRegistry};
use crate::metadata;
use crate::session_types::{MemoryState, SessionInfo};
use std::collections::HashMap;

/// Resolves a session's declared harness id against the harness catalog,
/// falling back to `generic-shell` when the id is absent or unknown. Single
/// owner of this fallback (issue #399); previously reimplemented at three
/// call sites in `session_projection.rs`.
pub(crate) fn resolve_harness_or_generic_shell<'a>(
    registry: &'a ResolvedHarnessRegistry,
    harness_id: Option<&str>,
) -> Option<&'a ResolvedHarness> {
    harness_id
        .and_then(|id| registry.get(id))
        .or_else(|| registry.get("generic-shell"))
}

/// Resolves each session's effective cwd (issue #241) via a 3-tier priority
/// chain: the harness's own self-reported cwd (ADR 0032) when available,
/// else its live PTY-process cwd when a tracked pid resolves one (ADR 0031),
/// else its frozen launch-time `cwd`. Shared by `enrich_sessions_with_git_context`
/// and `detect_conflicts` so git-context enrichment and collision warnings
/// agree on where a session actually is right now.
#[cfg(test)]
pub(crate) fn resolve_effective_cwds(
    sessions: &[SessionInfo],
    reported_cwds: &HashMap<String, String>,
    session_pids: &HashMap<String, u32>,
    live_cwds: impl FnOnce(&[u32]) -> HashMap<u32, String>,
) -> HashMap<String, String> {
    resolve_effective_locations(sessions, reported_cwds, session_pids, live_cwds)
        .into_iter()
        .map(|(id, (path, _))| (id, path))
        .collect()
}

pub(crate) fn resolve_effective_locations(
    sessions: &[SessionInfo],
    reported_cwds: &HashMap<String, String>,
    session_pids: &HashMap<String, u32>,
    live_cwds: impl FnOnce(&[u32]) -> HashMap<u32, String>,
) -> HashMap<String, (String, crate::session_location::GitLocationSource)> {
    use crate::session_location::GitLocationSource as Source;
    let pids: Vec<u32> = sessions
        .iter()
        .filter(|s| s.worktree_binding.is_none() && !reported_cwds.contains_key(&s.id))
        .filter_map(|s| session_pids.get(&s.id).copied())
        .collect();
    let resolved = live_cwds(&pids);
    let mut canonicalized: HashMap<String, String> = HashMap::new();
    sessions
        .iter()
        .map(|s| {
            let (cwd, source) = if let Some(binding) = &s.worktree_binding {
                // Keep an unavailable binding; inspection must not fall back to launch.
                (binding.root.clone(), Source::Agent)
            } else if let Some(cwd) = reported_cwds.get(&s.id) {
                (cwd.clone(), Source::Harness)
            } else if let Some(cwd) = session_pids.get(&s.id).and_then(|pid| resolved.get(pid)) {
                (cwd.clone(), Source::Process)
            } else {
                (s.cwd.clone(), Source::Launch)
            };
            let canonical = canonicalized
                .entry(cwd)
                .or_insert_with_key(|raw| best_effort_canonicalize(raw))
                .clone();
            (s.id.clone(), (canonical, source))
        })
        .collect()
}

#[cfg(test)]
thread_local! {
    static CANONICALIZE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn best_effort_canonicalize(cwd: &str) -> String {
    #[cfg(test)]
    CANONICALIZE_CALLS.with(|count| count.set(count.get() + 1));
    match std::fs::canonicalize(cwd)
        .ok()
        .and_then(|p| p.into_os_string().into_string().ok())
    {
        Some(path) => strip_windows_verbatim_prefix(path),
        None => cwd.to_string(),
    }
}

/// `std::fs::canonicalize` on Windows returns a verbatim/extended-length
/// path (e.g. `\\?\C:\repo`), which external tools consuming this value
/// right after (notably `git2`/libgit2 for repository discovery) can fail
/// to handle. Strip the prefix when present so canonicalized paths stay
/// compatible with tools expecting normal Windows paths. A no-op elsewhere:
/// non-Windows canonicalized paths never carry this prefix.
fn strip_windows_verbatim_prefix(path: String) -> String {
    crate::session_location::normalize_windows_path(&path)
}

/// Use the freshly projected checkout root; sharing a Git common directory
/// does not imply that sessions share a worktree. Non-Git paths keep CWD grouping.
pub(crate) fn git_context_group_key<'a>(
    session: &'a SessionInfo,
    effective_cwds: &'a HashMap<String, String>,
) -> &'a str {
    session
        .repo_root
        .as_deref()
        .or_else(|| effective_cwds.get(&session.id).map(String::as_str))
        .unwrap_or(&session.cwd)
}

pub(crate) fn detect_conflicts(
    sessions: &[SessionInfo],
    effective_cwds: &HashMap<String, String>,
) -> Vec<(String, String)> {
    let mut worktree_groups: HashMap<&str, Vec<&SessionInfo>> = HashMap::new();
    for s in sessions {
        if s.organization.session_state != Some(crate::session_archive::SessionState::Archived)
            && (s.status == "running" || s.status == "creating")
            && s.dirty.is_some()
        {
            let key = git_context_group_key(s, effective_cwds);
            worktree_groups.entry(key).or_default().push(s);
        }
    }
    let mut warnings = Vec::new();
    for group in worktree_groups.values() {
        if group.len() >= 2 {
            if let Some(s) = group.first() {
                if s.dirty.unwrap_or(false) {
                    let warning = format!("{} sessions in this dirty workspace", group.len());
                    for session in group {
                        warnings.push((session.id.clone(), warning.clone()));
                    }
                }
            }
        }
    }
    warnings
}

pub(crate) fn session_recommendation(
    ctx: &git::GitContext,
    session_count_in_worktree: usize,
) -> Option<String> {
    if session_count_in_worktree >= 2 && ctx.dirty {
        return Some(
            "Multiple sessions in the same dirty workspace. Consider separate worktrees.".into(),
        );
    }
    if ctx.is_worktree {
        return Some("Running in a separate worktree. Good isolation.".into());
    }
    if !ctx.is_worktree && ctx.dirty && ctx.branch.as_deref() != Some("main") {
        return Some("Working outside main in a dirty workspace. A worktree may be safer.".into());
    }
    None
}

pub(crate) fn connectivity_for_status(status: &str) -> &'static str {
    match status {
        "creating" | "running" => "online",
        _ => "offline",
    }
}

pub(crate) fn terminal_outcome_for_status(status: &str) -> Option<String> {
    match status {
        "ended" | "killed" | "error" => Some(status.to_string()),
        _ => None,
    }
}

/// Resolves whether a *live* handle's session is still live, given its
/// in-memory process-handle status and persisted metadata. Not meaningful
/// for a remembered session (no live handle exists at all) — callers with no
/// live handle must pass `is_live: false` to [`project_session_info`]
/// directly rather than calling this.
pub(crate) fn is_live_session(status: &str, meta: Option<&metadata::SessionMetadata>) -> bool {
    // `status` reflects the in-memory process-handle registry, which can lag
    // persisted metadata's `lifecycle_phase` (e.g. a harness process that
    // errors/exits before the handle's own status transitions). Trust either
    // terminal signal so memory_state doesn't get stuck at Live (#286).
    status != "killed"
        && status != "ended"
        && status != "error"
        && !meta.is_some_and(|m| m.lifecycle_phase == "ended")
}

pub(crate) fn merge_live_session_info(
    info: SessionInfo,
    meta: Option<&metadata::SessionMetadata>,
    peon_last_inference: Option<&String>,
    harness: Option<&ResolvedHarness>,
    saved_codex_session_ids: &std::collections::HashSet<String>,
) -> SessionInfo {
    let is_live = is_live_session(&info.status, meta);
    project_session_info(
        info,
        meta,
        is_live,
        peon_last_inference,
        harness,
        saved_codex_session_ids,
    )
}

/// Single owner of `SessionInfo`'s field-precedence policy (canonical
/// metadata owns the complete attention tuple, live wins for process status,
/// and attention is visible only while alive), shared by the live-session path (`merge_live_session_info`,
/// `is_live` computed from the live handle) and the remembered-session path
/// (`session_projection::remembered_session_info`, which has no live handle
/// and always passes `is_live: false`). `info` supplies every field a live
/// handle can override; a remembered caller passes a baseline built purely
/// from `meta` ([`SessionInfo::baseline_from_metadata`]) so live fallbacks
/// below are deliberate no-ops instead of a second, independently
/// maintained set of precedence rules (issue #399).
pub(crate) fn project_session_info(
    info: SessionInfo,
    meta: Option<&metadata::SessionMetadata>,
    is_live: bool,
    peon_last_inference: Option<&String>,
    harness: Option<&ResolvedHarness>,
    saved_codex_session_ids: &std::collections::HashSet<String>,
) -> SessionInfo {
    let raw_resume = meta
        .and_then(|m| m.resume.as_ref())
        .or(info.resume.as_ref());
    let harness_id = meta
        .and_then(|m| (!m.harness.is_empty()).then_some(m.harness.as_str()))
        .or(info.harness_id.as_deref())
        .or(info.harness.as_deref());
    let assessment = crate::resume_diagnostics::derive_assessment(
        &crate::resume_diagnostics::ResumeContext::for_projection(
            is_live,
            false,
            harness,
            harness_id,
            raw_resume,
            saved_codex_session_ids,
        ),
    );
    let memory_state = assessment.memory_state;
    let resume_strategy = assessment.preferred_strategy;
    let resume_options = assessment.options;
    let mut resume = meta.and_then(|m| m.resume.clone()).or(info.resume);
    if !is_live
        && memory_state == MemoryState::Unsupported
        && harness.is_some_and(|harness| harness.definition.id == "codex")
    {
        if let Some(resume) = resume.as_mut() {
            resume.state = harness::ResumeState::Unavailable;
        }
    }
    let lifecycle = meta.map(|m| m.lifecycle.clone()).unwrap_or(info.lifecycle);
    let attention = if lifecycle == "alive" && info.at_usage_limit == Some(true) {
        Some("capped".into())
    } else if lifecycle == "alive" {
        meta.map(|m| m.attention.clone()).unwrap_or(info.attention)
    } else {
        None
    };
    let attention_reason = if lifecycle == "alive"
        && attention.as_deref() == Some("needs_you")
        && meta.map_or(true, |m| {
            m.provenance.attention_source == info.provenance.attention_source
                && m.provenance.attention_origin == info.provenance.attention_origin
                && m.provenance.attention_updated_at == info.provenance.attention_updated_at
        }) {
        info.attention_reason
    } else {
        None
    };

    let mut provenance = meta
        .map(|m| m.provenance.clone())
        .unwrap_or(info.provenance);
    let attention_snapshot = meta.and_then(|m| match m.lifecycle_phase.as_str() {
        "ending" => m
            .ending_observed_status_snapshot
            .as_ref()
            .or(m.final_observed_status_snapshot.as_ref()),
        "ended" => m
            .final_observed_status_snapshot
            .as_ref()
            .or(m.ending_observed_status_snapshot.as_ref()),
        _ => None,
    });
    if let Some(snapshot) = attention_snapshot {
        provenance.attention_source = Some(if snapshot.source == "codex_hook" {
            "agent".into()
        } else {
            snapshot.source.clone()
        });
        provenance.attention_confidence = snapshot.confidence;
        provenance.attention_origin = Some(
            snapshot
                .attention_origin
                .clone()
                .unwrap_or_else(|| "legacy_unknown".into()),
        );
        provenance.attention_updated_at = snapshot.observed_at.clone();
    }

    let summary = meta
        .map(|m| m.summary.clone())
        .unwrap_or(info.summary)
        .filter(|text| {
            provenance
                .current_summary(Some(text))
                .display_text()
                .is_some()
        });

    SessionInfo {
        organization: Default::default(),
        provenance,
        id: info.id,
        label: meta.map(|m| m.label.clone()).unwrap_or(info.label),
        harness_id: meta
            .and_then(|m| (!m.harness.is_empty()).then(|| m.harness.clone()))
            .or(info.harness_id),
        model_provider_id: meta
            .and_then(|m| m.provider_id.clone())
            .or(info.model_provider_id),
        model_id: meta
            .and_then(|m| (!m.model.is_empty()).then(|| m.model.clone()))
            .or(info.model_id),
        harness: meta
            .and_then(|m| (!m.harness.is_empty()).then(|| m.harness.clone()))
            .or(info.harness),
        model: meta
            .and_then(|m| (!m.model.is_empty()).then(|| m.model.clone()))
            .or(info.model),
        work_phase: meta
            .map(|m| m.work_phase.clone())
            .unwrap_or(info.work_phase),
        lifecycle_phase: meta
            .map(|m| m.lifecycle_phase.clone())
            .unwrap_or(info.lifecycle_phase),
        lifecycle,
        attention,
        attention_reason,
        status: info.status.clone(),
        connectivity: Some(connectivity_for_status(&info.status).to_string()),
        terminal_outcome: terminal_outcome_for_status(&info.status),
        startup_failure: info
            .startup_failure
            .or_else(|| meta.and_then(|m| m.startup_failure.clone())),
        worktree_binding: meta
            .map(|m| m.worktree_binding.clone())
            .unwrap_or(info.worktree_binding),
        git_context_source: info.git_context_source,
        cwd: info.cwd,
        created_at: info.created_at.clone(),
        // Falls back to `created_at` when neither `meta` nor `info` carries a
        // last-activity timestamp (e.g. a live handle whose metadata hasn't
        // been persisted yet). This branch is unreachable for a remembered
        // session's baseline: `meta.last_activity` is a required, always-set
        // field there, so the fallback never fires — same output as before
        // this function was unified, just via an inert rather than absent
        // branch (issue #399, deliberate decision: keep this defensive
        // fallback rather than drop it, since it still protects the live
        // path).
        last_activity_at: meta
            .map(|m| m.last_activity.clone())
            .or(info.last_activity_at)
            .or_else(|| Some(info.created_at)),
        last_output_at: info
            .last_output_at
            .or_else(|| meta.and_then(|m| m.last_output_at.clone())),
        final_observed_status: meta
            .and_then(|m| {
                m.final_observed_status_snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.value.clone())
            })
            .or(info.final_observed_status),
        observed_status: meta
            .map(|m| m.observed_status.clone())
            .unwrap_or(info.observed_status),
        summary,
        next_action: meta
            .map(|m| m.next_action.clone())
            .unwrap_or(info.next_action),
        needs_user_input: meta
            .map(|m| m.needs_user_input)
            .unwrap_or(info.needs_user_input),
        detected_question: meta
            .map(|m| m.detected_question.clone())
            .unwrap_or(info.detected_question),
        suggested_options: meta
            .map(|m| m.suggested_options.clone())
            .unwrap_or(info.suggested_options),
        blocker_description: meta
            .map(|m| m.blocker_description.clone())
            .unwrap_or(info.blocker_description),
        failed_command: meta
            .map(|m| m.failed_command.clone())
            .unwrap_or(info.failed_command),
        failed_test: meta
            .map(|m| m.failed_test.clone())
            .unwrap_or(info.failed_test),
        capacity_hints: meta
            .and_then(|m| m.capacity_hints.clone())
            .or(info.capacity_hints),
        at_usage_limit: info.at_usage_limit,
        capacity_check_pending: info.capacity_check_pending,
        // Carried through as a fallback; list_sessions overwrites this with a
        // fresh terminal-scan detection for non-debug sources (recomputed
        // from source on every poll), but preserves this carried value for a
        // debug-injected hint that has no real terminal output to detect.
        usage_limit_reset_hint: info.usage_limit_reset_hint,
        usage_limit_inherited: info.usage_limit_inherited,
        usage_limit_latched_at: info.usage_limit_latched_at,
        usage_limit_evidence: info.usage_limit_evidence,
        metadata_source: meta
            .map(|m| m.metadata_source.clone())
            .or(info.metadata_source),
        metadata_confidence: meta
            .map(|m| m.metadata_confidence)
            .or(info.metadata_confidence),
        peon_last_inference: meta
            .and_then(|m| m.peon_last_inference.clone())
            .or(info.peon_last_inference)
            .or_else(|| peon_last_inference.cloned()),
        prompt_suggestion: None,
        peon_diagnostics: info.peon_diagnostics,
        next_prompt_enabled: None,
        repo_root: meta.and_then(|m| m.repo_root.clone()).or(info.repo_root),
        branch: meta.and_then(|m| m.branch.clone()).or(info.branch),
        dirty: meta.and_then(|m| m.dirty).or(info.dirty),
        changed_files: meta.and_then(|m| m.changed_files).or(info.changed_files),
        line_changes: info.line_changes,
        is_worktree: meta.and_then(|m| m.is_worktree).or(info.is_worktree),
        conflict_warning: info.conflict_warning,
        recommendation: info.recommendation,
        memory_state,
        resume_strategy,
        resume,
        resume_options,
        resumed_from: meta
            .and_then(|m| m.resumed_from.clone())
            .or(info.resumed_from),
        continuation_lineage: meta
            .and_then(|m| m.continuation_lineage.clone())
            .or(info.continuation_lineage),
        has_openable_plan: None,
        plan_documents: None,
        auto_archive_warning: info.auto_archive_warning,
        provider: meta
            .and_then(|m| m.provider_label.clone())
            .or(info.provider),
        provider_model: meta
            .and_then(|m| m.provider_model.clone())
            .or(info.provider_model),
        provider_state: meta
            .and_then(|m| m.provider_state.clone())
            .or(info.provider_state),
    }
}

#[cfg(test)]
pub(crate) fn derive_memory_state(
    is_live: bool,
    resume: Option<&harness::ResumeMemory>,
    harness: Option<&ResolvedHarness>,
    saved_codex_session_ids: &std::collections::HashSet<String>,
) -> (MemoryState, harness::ResumeStrategy) {
    let assessment = crate::resume_diagnostics::derive_assessment(
        &crate::resume_diagnostics::ResumeContext::for_projection(
            is_live,
            false,
            harness,
            harness.map(|harness| harness.definition.id.as_str()),
            resume,
            saved_codex_session_ids,
        ),
    );
    (assessment.memory_state, assessment.preferred_strategy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_effective_locations_deduplicates_canonicalize_for_shared_cwds() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let sessions: Vec<_> = (0..20)
            .map(|i| {
                let cwd = if i % 2 == 0 { &a } else { &b };
                crate::test_support::test_session_info(
                    format!("s-{i}"),
                    format!("S {i}"),
                    cwd.to_string_lossy(),
                    "ended",
                    "2026-11-28T00:00:00Z",
                )
            })
            .collect();

        CANONICALIZE_CALLS.with(|count| count.set(0));
        let resolved =
            resolve_effective_locations(&sessions, &HashMap::new(), &HashMap::new(), |_| {
                HashMap::new()
            });
        assert_eq!(resolved.len(), 20);
        assert_eq!(
            CANONICALIZE_CALLS.with(|count| count.get()),
            2,
            "resolve_effective_locations should canonicalize each unique CWD once per call"
        );
    }

    fn registry() -> ResolvedHarnessRegistry {
        let builtins = crate::harness::definition::BuiltinDocument::parse(
            crate::harness::definition::EMBEDDED_BUILTINS,
        )
        .unwrap();
        crate::harness::registry::resolve_document(
            &builtins,
            &crate::harness::definition::HarnessUserDocument::default(),
        )
        .unwrap()
    }

    fn harness(id: &str) -> crate::harness::registry::ResolvedHarness {
        registry().get(id).unwrap().clone()
    }

    #[test]
    fn resolve_harness_or_generic_shell_falls_back_when_id_is_unknown_or_absent() {
        let registry = registry();

        let known = resolve_harness_or_generic_shell(&registry, Some("opencode"));
        assert_eq!(known.map(|h| h.definition.id.as_str()), Some("opencode"));

        let unknown = resolve_harness_or_generic_shell(&registry, Some("not-a-real-harness"));
        assert_eq!(
            unknown.map(|h| h.definition.id.as_str()),
            Some("generic-shell")
        );

        let absent = resolve_harness_or_generic_shell(&registry, None);
        assert_eq!(
            absent.map(|h| h.definition.id.as_str()),
            Some("generic-shell")
        );
    }

    fn test_session_info(
        id: impl Into<String>,
        label: impl Into<String>,
        cwd: impl Into<String>,
        status: impl Into<String>,
        created_at: impl Into<String>,
    ) -> SessionInfo {
        let status = status.into();
        let created_at = created_at.into();
        SessionInfo {
            worktree_binding: None,
            git_context_source: None,
            organization: Default::default(),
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
            status: status.clone(),
            connectivity: Some(connectivity_for_status(&status).to_string()),
            terminal_outcome: terminal_outcome_for_status(&status),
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
            auto_archive_warning: None,
        }
    }

    #[test]
    fn merge_live_session_info_uses_live_contract_fields_without_metadata() {
        let info = SessionInfo {
            connectivity: Some("offline".into()),
            terminal_outcome: Some("ended".into()),
            startup_failure: None,
            last_activity_at: Some("2026-06-28T09:05:00Z".into()),
            last_output_at: Some("2026-06-28T09:06:00Z".into()),
            resume_options: vec![metadata::ResumeOption {
                strategy: harness::ResumeStrategy::Exact,
                label: "Resume exact session".into(),
                available: true,
                preferred: true,
                reason: None,
            }],
            ..test_session_info(
                "merge-live",
                "Merge Live",
                "/tmp/project",
                "ended",
                "2026-06-28T09:00:00Z",
            )
        };
        let harness = harness("opencode");

        let merged = merge_live_session_info(
            info,
            None,
            None,
            Some(&harness),
            &std::collections::HashSet::new(),
        );

        assert_eq!(merged.connectivity.as_deref(), Some("offline"));
        assert_eq!(merged.terminal_outcome.as_deref(), Some("ended"));
        assert_eq!(
            merged.last_activity_at.as_deref(),
            Some("2026-06-28T09:05:00Z")
        );
        assert_eq!(
            merged.last_output_at.as_deref(),
            Some("2026-06-28T09:06:00Z")
        );
        assert_eq!(merged.resume_options.len(), 3);
        assert!(!merged.resume_options[0].available);
        assert_eq!(
            merged.resume_options[0].reason.as_deref(),
            Some("No compatible remembered session exists"),
        );
        assert!(!merged.resume_options[1].available);
        assert!(!merged.resume_options[2].available);
    }

    #[test]
    fn merge_live_session_info_resolves_non_live_when_metadata_ended_but_handle_status_stale() {
        // Regression for #286: the harness process errored/exited before Peon
        // ever transitioned the in-memory handle's status off "creating", but
        // metadata already finalized to lifecycle_phase "ended". memory_state
        // must follow metadata's terminal signal, not just the stale handle.
        let info = test_session_info(
            "stale-handle",
            "Stale Handle",
            "/tmp/project",
            "creating",
            "2026-06-28T09:00:00Z",
        );
        let meta = metadata::SessionMetadata {
            worktree_binding: None,
            provenance: Default::default(),
            id: "stale-handle".into(),
            label: "Stale Handle".into(),
            label_source: metadata::LabelSource::Legacy,
            label_from_initial_prompt: false,
            label_context_refined: false,
            workspace: "/tmp/project".into(),
            task: "".into(),
            harness: "".into(),
            model: "".into(),
            cwd: "/tmp/project".into(),
            status: "error".into(),
            work_phase: "unknown".into(),
            lifecycle_phase: "ended".into(),
            lifecycle: "dead".into(),
            attention: None,
            plan_path: None,
            connectivity: "offline".into(),
            terminal_outcome: Some("error".into()),
            startup_failure: None,
            pending_terminal_status: None,
            observed_status: None,
            ending_observed_status_snapshot: None,
            final_observed_status_snapshot: Some(metadata::ObservedStatusSnapshotMetadata {
                attention_origin: None,
                value: None,
                source: "recovery".into(),
                confidence: None,
                observed_at: None,
            }),
            summary: None,
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            peon_last_inference: None,
            provider_id: None,
            provider_label: None,
            provider_model: None,
            provider_state: None,
            created_at: "2026-06-28T09:00:00Z".into(),
            last_activity: "2026-06-28T09:00:05Z".into(),
            last_output_at: None,
            metadata_source: "process".into(),
            metadata_confidence: 1.0,
            repo_root: Some("/tmp/project".into()),
            branch: Some("main".into()),
            dirty: Some(false),
            changed_files: Some(0),
            is_worktree: Some(false),
            resume: Some(harness::ResumeMemory {
                state: harness::ResumeState::Available,
                preferred_strategy: harness::ResumeStrategy::Exact,
                harness_session_id: Some("captured-session-id".into()),
                latest_fallback: true,
                last_seen_at: Some("2026-06-28T09:00:05Z".into()),
            }),
            resume_options: vec![],
            harness_session_id_source: None,
            harness_session_id_confidence: None,
            harness_session_id_captured_at: None,
            resumed_from: None,
            continuation_lineage: None,
            last_user_input: None,
        };
        let harness = harness("claude-code");

        // Finalization persists ended metadata before updating the live
        // mirror. Retain reconciliation for that exact running/ending window
        // as well as older creating/active mirrors.
        for (status, phase, lifecycle) in [
            ("creating", "creating", "creating"),
            ("running", "active", "alive"),
            ("running", "ending", "stopping"),
        ] {
            let mut live = info.clone();
            live.status = status.into();
            live.lifecycle_phase = phase.into();
            live.lifecycle = lifecycle.into();
            let merged = merge_live_session_info(
                live,
                Some(&meta),
                None,
                Some(&harness),
                &std::collections::HashSet::new(),
            );
            assert_eq!(merged.lifecycle_phase, "ended");
            assert_ne!(merged.memory_state, MemoryState::Live);
            assert_eq!(merged.memory_state, MemoryState::Resumable);
            assert_eq!(merged.resume_strategy, harness::ResumeStrategy::Exact);
        }
    }

    #[test]
    fn connectivity_for_status_marks_running_sessions_online() {
        assert_eq!(connectivity_for_status("creating"), "online");
        assert_eq!(connectivity_for_status("running"), "online");
        assert_eq!(connectivity_for_status("ended"), "offline");
    }

    #[test]
    fn merge_live_session_info_projects_usage_limit_as_capped_attention() {
        let info = SessionInfo {
            at_usage_limit: Some(true),
            ..test_session_info(
                "capped-live",
                "Capped Live",
                "/tmp/project",
                "running",
                "2026-06-28T09:00:00Z",
            )
        };
        let harness = harness("generic-shell");

        let merged = merge_live_session_info(
            info,
            None,
            None,
            Some(&harness),
            &std::collections::HashSet::new(),
        );

        assert_eq!(merged.lifecycle, "alive");
        assert_eq!(merged.attention.as_deref(), Some("capped"));
    }

    #[test]
    fn terminal_outcome_for_status_marks_ended_sessions_offline_with_terminal_outcome() {
        assert_eq!(terminal_outcome_for_status("running"), None);
        assert_eq!(
            terminal_outcome_for_status("ended").as_deref(),
            Some("ended")
        );
        assert_eq!(
            terminal_outcome_for_status("killed").as_deref(),
            Some("killed")
        );
    }

    #[test]
    fn merge_live_session_info_derives_resume_options_from_resume_memory_and_capabilities() {
        let info = test_session_info(
            "merge-derived",
            "Merge Derived",
            "/tmp/project",
            "ended",
            "2026-06-28T09:00:00Z",
        );
        let meta = metadata::SessionMetadata {
            worktree_binding: None,
            provenance: Default::default(),
            id: "merge-derived".into(),
            label: "Merge Derived".into(),
            label_source: metadata::LabelSource::Legacy,
            label_from_initial_prompt: false,
            label_context_refined: false,
            workspace: "/tmp/project".into(),
            task: "".into(),
            harness: "opencode".into(),
            model: "".into(),
            cwd: "/tmp/project".into(),
            status: "ended".into(),
            work_phase: "unknown".into(),
            lifecycle_phase: "ended".into(),
            lifecycle: "dead".into(),
            attention: None,
            plan_path: None,
            connectivity: "offline".into(),
            terminal_outcome: Some("ended".into()),
            startup_failure: None,
            pending_terminal_status: None,
            observed_status: None,
            ending_observed_status_snapshot: None,
            final_observed_status_snapshot: Some(metadata::ObservedStatusSnapshotMetadata {
                attention_origin: None,
                value: None,
                source: "recovery".into(),
                confidence: None,
                observed_at: None,
            }),
            summary: None,
            next_action: None,
            needs_user_input: None,
            detected_question: None,
            suggested_options: None,
            blocker_description: None,
            failed_command: None,
            failed_test: None,
            capacity_hints: None,
            peon_last_inference: None,
            provider_id: None,
            provider_label: None,
            provider_model: None,
            provider_state: None,
            created_at: "2026-06-28T09:00:00Z".into(),
            last_activity: "2026-06-28T09:05:00Z".into(),
            last_output_at: None,
            metadata_source: "process".into(),
            metadata_confidence: 1.0,
            repo_root: Some("/tmp/project".into()),
            branch: Some("main".into()),
            dirty: Some(false),
            changed_files: Some(0),
            is_worktree: Some(false),
            resume: Some(harness::ResumeMemory {
                state: harness::ResumeState::Available,
                preferred_strategy: harness::ResumeStrategy::Exact,
                harness_session_id: None,
                latest_fallback: true,
                last_seen_at: Some("2026-06-28T09:05:00Z".into()),
            }),
            resume_options: vec![metadata::ResumeOption {
                strategy: harness::ResumeStrategy::Exact,
                label: "Resume exact session".into(),
                available: true,
                preferred: true,
                reason: None,
            }],
            harness_session_id_source: None,
            harness_session_id_confidence: None,
            harness_session_id_captured_at: None,
            resumed_from: None,
            continuation_lineage: None,
            last_user_input: None,
        };
        let harness = harness("claude-code");

        let merged = merge_live_session_info(
            info,
            Some(&meta),
            None,
            Some(&harness),
            &std::collections::HashSet::new(),
        );

        assert_eq!(merged.resume_options.len(), 3);
        assert_eq!(
            merged.resume_options[0].strategy,
            harness::ResumeStrategy::Exact
        );
        assert!(!merged.resume_options[0].available);
        assert_eq!(
            merged.resume_options[0].reason.as_deref(),
            Some("No harness session id was captured"),
        );
        assert_eq!(
            merged.resume_options[1].strategy,
            harness::ResumeStrategy::LatestCwd
        );
        assert!(merged.resume_options[1].available);
        assert!(merged.resume_options[1].preferred);
        assert_eq!(
            merged.resume_options[2].strategy,
            harness::ResumeStrategy::LatestRepo
        );
        assert!(!merged.resume_options[2].available);
    }

    #[test]
    fn detect_conflicts_warns_on_multiple_dirty_sessions() {
        let sessions = vec![
            SessionInfo {
                dirty: Some(true),
                ..test_session_info("a", "A", "/repo", "running", "now")
            },
            SessionInfo {
                dirty: Some(true),
                ..test_session_info("b", "B", "/repo", "running", "now")
            },
        ];
        let warnings = detect_conflicts(&sessions, &HashMap::new());
        assert_eq!(warnings.len(), 2);
        assert!(warnings.iter().any(|(id, _)| id == "a"));
        assert!(warnings.iter().any(|(id, _)| id == "b"));
        for (_, w) in &warnings {
            assert!(w.contains("2 sessions"));
        }
    }

    #[test]
    fn detect_conflicts_no_warning_on_clean_sessions() {
        let sessions = vec![
            SessionInfo {
                dirty: Some(false),
                ..test_session_info("a", "A", "/repo", "running", "now")
            },
            SessionInfo {
                dirty: Some(false),
                ..test_session_info("b", "B", "/repo", "running", "now")
            },
        ];
        let warnings = detect_conflicts(&sessions, &HashMap::new());
        assert!(warnings.is_empty());
    }

    #[test]
    fn detect_conflicts_no_warning_when_dirty_is_none() {
        let sessions = vec![
            SessionInfo {
                dirty: None,
                ..test_session_info("a", "A", "/repo", "running", "now")
            },
            SessionInfo {
                dirty: None,
                ..test_session_info("b", "B", "/repo", "running", "now")
            },
        ];
        let warnings = detect_conflicts(&sessions, &HashMap::new());
        assert!(warnings.is_empty());
    }

    #[test]
    fn detect_conflicts_does_not_group_sessions_that_have_moved_to_different_live_cwds() {
        let sessions = vec![
            SessionInfo {
                dirty: Some(true),
                ..test_session_info("a", "A", "/repo", "running", "now")
            },
            SessionInfo {
                dirty: Some(true),
                ..test_session_info("b", "B", "/repo", "running", "now")
            },
        ];
        // Both launched in "/repo", but "b" has since moved to its own worktree.
        let effective_cwds: HashMap<String, String> =
            HashMap::from([("b".to_string(), "/repo-worktree".to_string())]);

        let warnings = detect_conflicts(&sessions, &effective_cwds);

        assert!(warnings.is_empty());
    }

    #[test]
    fn strip_windows_verbatim_prefix_removes_the_prefix_when_present() {
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\C:\repo\worktree".to_string()),
            r"C:\repo\worktree"
        );
    }

    #[test]
    fn canonical_unc_path_remains_an_absolute_network_share() {
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\UNC\server\share\feature".into()),
            r"\\server\share\feature"
        );
    }

    #[test]
    fn strip_windows_verbatim_prefix_is_a_noop_for_unix_paths() {
        assert_eq!(
            strip_windows_verbatim_prefix("/private/tmp/repo".to_string()),
            "/private/tmp/repo"
        );
    }

    #[test]
    fn explicit_task_worktree_outweighs_hook_and_process_even_when_missing() {
        let mut info = test_session_info("bound", "Bound", "/launch", "running", "now");
        info.worktree_binding = Some(crate::session_location::WorktreeBinding {
            root: "/task/worktree".into(),
            common_dir: "/launch/.git".into(),
        });
        let hook = HashMap::from([("bound".into(), "/launch".into())]);
        let pids = HashMap::from([("bound".into(), 99)]);
        let resolved = resolve_effective_cwds(&[info], &hook, &pids, |pids| {
            assert!(
                pids.is_empty(),
                "bound sessions must not need process probing"
            );
            HashMap::new()
        });
        assert_eq!(resolved["bound"], "/task/worktree");
    }

    #[test]
    fn resolve_effective_cwds_prefers_live_cwd_and_falls_back_to_launch_cwd() {
        let sessions = vec![
            test_session_info("tracked", "Tracked", "/launch", "running", "now"),
            test_session_info("untracked", "Untracked", "/launch", "running", "now"),
        ];
        let session_pids: HashMap<String, u32> = HashMap::from([("tracked".to_string(), 99)]);

        let resolved = resolve_effective_cwds(&sessions, &HashMap::new(), &session_pids, |pids| {
            assert_eq!(pids, &[99]);
            HashMap::from([(99, "/live".to_string())])
        });

        // Neither "/live" nor "/launch" exist on disk in this test, so
        // canonicalization falls back to the raw string for both.
        assert_eq!(resolved.get("tracked").map(String::as_str), Some("/live"));
        assert_eq!(
            resolved.get("untracked").map(String::as_str),
            Some("/launch")
        );
    }

    #[test]
    #[cfg(unix)]
    fn resolve_effective_cwds_normalizes_symlinked_paths_so_they_compare_equal() {
        let real_dir = tempfile::tempdir().unwrap();
        let link_dir = tempfile::tempdir().unwrap();
        let link_path = link_dir.path().join("alias");
        std::os::unix::fs::symlink(real_dir.path(), &link_path).unwrap();

        let launch_cwd = link_path.display().to_string();
        let sessions = vec![
            test_session_info("live", "Live", &launch_cwd, "running", "now"),
            test_session_info("stale", "Stale", &launch_cwd, "running", "now"),
        ];
        let real_dir_str = real_dir.path().display().to_string();
        let session_pids: HashMap<String, u32> = HashMap::from([("live".to_string(), 1)]);

        let resolved = resolve_effective_cwds(&sessions, &HashMap::new(), &session_pids, |_| {
            HashMap::from([(1, real_dir_str.clone())])
        });

        // "live" resolved via the (already-canonical) probe result; "stale"
        // fell back to the symlinked launch cwd. Both should canonicalize to
        // the same real path.
        assert_eq!(resolved.get("live"), resolved.get("stale"));
    }

    #[test]
    fn resolve_effective_cwds_prefers_harness_reported_cwd_over_pid_probe_and_launch_cwd() {
        let sessions = vec![
            test_session_info("reported", "Reported", "/launch", "running", "now"),
            test_session_info("pid-only", "PidOnly", "/launch", "running", "now"),
            test_session_info("neither", "Neither", "/launch", "running", "now"),
        ];
        let reported_cwds: HashMap<String, String> =
            HashMap::from([("reported".to_string(), "/harness-reported".to_string())]);
        // "reported" also has a tracked pid that would resolve to a
        // different directory — the harness-reported value must win anyway.
        let session_pids: HashMap<String, u32> =
            HashMap::from([("reported".to_string(), 1), ("pid-only".to_string(), 2)]);

        let resolved = resolve_effective_cwds(&sessions, &reported_cwds, &session_pids, |pids| {
            // Efficiency: "reported"'s pid (1) already has a higher-priority
            // reported cwd, so it must not even be probed — only "pid-only"'s
            // pid (2) should reach the batched probe.
            assert_eq!(pids, &[2]);
            HashMap::from([
                (1, "/pid-probed-but-overridden".to_string()),
                (2, "/pid-probed".to_string()),
            ])
        });

        assert_eq!(
            resolved.get("reported").map(String::as_str),
            Some("/harness-reported")
        );
        assert_eq!(
            resolved.get("pid-only").map(String::as_str),
            Some("/pid-probed")
        );
        assert_eq!(resolved.get("neither").map(String::as_str), Some("/launch"));
    }

    #[test]
    fn memory_state_marks_absent_session_as_resumable_when_strategy_exists() {
        let harness = harness("claude-code");
        let resume = harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("sess-1".into()),
            latest_fallback: true,
            last_seen_at: None,
        };

        let (memory_state, strategy) = derive_memory_state(
            false,
            Some(&resume),
            Some(&harness),
            &std::collections::HashSet::new(),
        );

        assert_eq!(memory_state, MemoryState::Resumable);
        assert_eq!(strategy, harness::ResumeStrategy::Exact);
    }

    #[test]
    fn memory_state_marks_codex_session_unsupported_when_saved_rollout_is_missing() {
        let harness = harness("codex");
        let resume = harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("orkworks-test-session-without-rollout".into()),
            latest_fallback: true,
            last_seen_at: None,
        };

        let (memory_state, strategy) = derive_memory_state(
            false,
            Some(&resume),
            Some(&harness),
            &std::collections::HashSet::new(),
        );

        assert_eq!(memory_state, MemoryState::Unsupported);
        assert_eq!(strategy, harness::ResumeStrategy::None);
    }

    #[test]
    fn memory_state_uses_batched_saved_codex_ids() {
        let harness = harness("codex");
        let resume = harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("saved-thread".into()),
            latest_fallback: false,
            last_seen_at: None,
        };
        let saved = std::collections::HashSet::from(["saved-thread".to_owned()]);

        let (memory_state, strategy) =
            derive_memory_state(false, Some(&resume), Some(&harness), &saved);

        assert_eq!(memory_state, MemoryState::Resumable);
        assert_eq!(strategy, harness::ResumeStrategy::Exact);
    }

    #[test]
    fn memory_state_marks_codex_session_unsupported_without_captured_id() {
        let harness = harness("codex");
        let resume = harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::None,
            harness_session_id: None,
            latest_fallback: true,
            last_seen_at: None,
        };

        let (memory_state, strategy) = derive_memory_state(
            false,
            Some(&resume),
            Some(&harness),
            &std::collections::HashSet::new(),
        );

        assert_eq!(memory_state, MemoryState::Unsupported);
        assert_eq!(strategy, harness::ResumeStrategy::None);
    }

    #[test]
    fn unsaved_codex_rollout_disables_the_projected_resume_option() {
        let root = tempfile::tempdir().unwrap();
        let harness = harness("codex");
        let mut meta = crate::test_support::test_session_metadata(
            "codex-unsaved-rollout",
            "Codex session",
            root.path().display().to_string(),
            "ended",
            "before",
            "before",
        );
        meta.harness = "codex".into();
        meta.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("orkworks-projection-thread-without-rollout".into()),
            latest_fallback: false,
            last_seen_at: Some("before".into()),
        });
        let info = crate::test_support::test_session_info(
            "codex-unsaved-rollout",
            "Codex session",
            root.path().display().to_string(),
            "ended",
            "before",
        );

        let projected = merge_live_session_info(
            info,
            Some(&meta),
            None,
            Some(&harness),
            &std::collections::HashSet::new(),
        );

        assert_eq!(projected.memory_state, MemoryState::Unsupported);
        assert_eq!(
            projected.resume.as_ref().unwrap().state,
            harness::ResumeState::Unavailable
        );
        assert!(!projected.resume_options[0].available);
        assert_eq!(
            projected.resume_options[0].reason.as_deref(),
            Some("Codex has no saved local session for this ID"),
        );
    }

    #[test]
    fn live_session_marks_resume_options_unavailable_with_running_reason() {
        let mut info = test_session_info(
            "live-resume",
            "Live Resume",
            "/tmp/project",
            "running",
            "2026-06-28T09:00:00Z",
        );
        info.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("ses_live".into()),
            latest_fallback: true,
            last_seen_at: Some("2026-06-28T09:05:00Z".into()),
        });
        let harness = harness("opencode");

        let projected = merge_live_session_info(
            info,
            None,
            None,
            Some(&harness),
            &std::collections::HashSet::new(),
        );

        assert_eq!(projected.memory_state, MemoryState::Live);
        assert_eq!(projected.resume_strategy, harness::ResumeStrategy::None);
        assert!(projected.resume_options.iter().all(|o| !o.available));
        assert!(projected
            .resume_options
            .iter()
            .all(|o| o.reason.as_deref() == Some("Session is currently running")));
    }

    #[test]
    fn blank_native_session_id_is_rejected_for_exact_resume_in_projection() {
        let mut info = test_session_info(
            "blank-id",
            "Blank ID",
            "/tmp/project",
            "ended",
            "2026-06-28T09:00:00Z",
        );
        info.resume = Some(harness::ResumeMemory {
            state: harness::ResumeState::Available,
            preferred_strategy: harness::ResumeStrategy::Exact,
            harness_session_id: Some("   ".into()),
            latest_fallback: true,
            last_seen_at: Some("2026-06-28T09:05:00Z".into()),
        });
        let harness = harness("claude-code");

        let projected = merge_live_session_info(
            info,
            None,
            None,
            Some(&harness),
            &std::collections::HashSet::new(),
        );

        assert!(!projected.resume_options[0].available);
        assert_eq!(
            projected.resume_options[0].reason.as_deref(),
            Some("No harness session id was captured"),
        );
        assert_eq!(
            projected.resume_strategy,
            harness::ResumeStrategy::LatestCwd
        );
    }

    #[test]
    fn memory_state_marks_active_session_as_live() {
        let harness = harness("generic-shell");

        let (memory_state, strategy) = derive_memory_state(
            true,
            None,
            Some(&harness),
            &std::collections::HashSet::new(),
        );

        assert_eq!(memory_state, MemoryState::Live);
        assert_eq!(strategy, harness::ResumeStrategy::None);
    }

    fn recommendation_ctx(dirty: bool, branch: Option<&str>, is_worktree: bool) -> git::GitContext {
        git::GitContext {
            repo_root: Some("/repo".into()),
            branch: branch.map(Into::into),
            dirty,
            changed_files: 3,
            line_changes: None,
            is_worktree,
            unavailable_reason: None,
        }
    }

    #[test]
    fn session_recommendation_pins_each_branch_message_and_none_fallthrough() {
        assert_eq!(
            session_recommendation(&recommendation_ctx(false, Some("feature"), true), 1).as_deref(),
            Some("Running in a separate worktree. Good isolation."),
        );
        assert_eq!(
            session_recommendation(&recommendation_ctx(true, Some("feature"), false), 2).as_deref(),
            Some("Multiple sessions in the same dirty workspace. Consider separate worktrees."),
        );
        assert_eq!(
            session_recommendation(&recommendation_ctx(true, Some("feature"), false), 1).as_deref(),
            Some("Working outside main in a dirty workspace. A worktree may be safer."),
        );
        assert_eq!(
            session_recommendation(&recommendation_ctx(false, Some("main"), false), 1),
            None
        );
        assert_eq!(
            session_recommendation(&recommendation_ctx(true, Some("main"), false), 1),
            None
        );
    }

    #[test]
    fn shared_worktree_dirty_recommendation_precedes_isolation() {
        // A linked checkout is not isolated when active sessions share its dirty worktree.
        assert_eq!(
            session_recommendation(&recommendation_ctx(true, Some("feature"), true), 2).as_deref(),
            Some("Multiple sessions in the same dirty workspace. Consider separate worktrees."),
        );
    }

    #[test]
    fn session_recommendation_prefers_multi_session_dirty_over_outside_main() {
        // Non-worktree, dirty, side branch, 2+ sessions: the multi-session
        // message wins over the outside-main message.
        assert_eq!(
            session_recommendation(&recommendation_ctx(true, Some("feature"), false), 3).as_deref(),
            Some("Multiple sessions in the same dirty workspace. Consider separate worktrees."),
        );
    }

    #[test]
    fn merge_live_session_info_extracts_only_the_snapshot_value() {
        // The API-facing `final_observed_status` must take only the snapshot's
        // `value`, never its source/confidence/observedAt bookkeeping (issue
        // #394): a populated snapshot with non-default provenance pins the
        // extraction against a future refactor that serializes the whole
        // snapshot. Every other fixture in the suite leaves `value: None`.
        let info = test_session_info(
            "snap-value",
            "Snap Value",
            "/tmp/project",
            "error",
            "2026-06-28T09:00:00Z",
        );
        let mut meta = crate::test_support::test_session_metadata(
            "snap-value",
            "Snap Value",
            "/tmp/project",
            "error",
            "2026-06-28T09:00:00Z",
            "2026-06-28T09:05:00Z",
        );
        meta.final_observed_status_snapshot = Some(metadata::ObservedStatusSnapshotMetadata {
            attention_origin: None,
            value: Some("done".into()),
            source: "peon".into(),
            confidence: Some(0.9),
            observed_at: Some("2026-06-28T09:01:00Z".into()),
        });

        let merged = merge_live_session_info(
            info,
            Some(&meta),
            None,
            None,
            &std::collections::HashSet::new(),
        );

        assert_eq!(merged.final_observed_status.as_deref(), Some("done"));
    }

    #[test]
    fn session_summary_read_preserves_legacy_text_without_rewriting_metadata() {
        let root = tempfile::tempdir().unwrap();
        let store = metadata::MetadataStore::new(root.path());
        let id = "legacy-summary";
        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Legacy summary",
            "/tmp",
            "ended",
            "now",
            "now",
        );
        let mut live = test_session_info(id, "Cached summary", "/tmp", "running", "now");
        live.summary = Some("Cached text".into());
        live.provenance.summary_source = Some("agent".into());
        live.provenance.summary_confidence = Some(1.0);
        live.provenance.summary_observed_at = Some("2026-10-31T10:00:00Z".into());
        let metadata_path = store.sessions_dir().join(format!("{id}.json"));

        for (stored, expected, complete) in [
            (" \t\n", None, false),
            ("  Legacy text  ", Some("  Legacy text  "), false),
            ("Finished work", Some("Finished work"), true),
        ] {
            meta.summary = Some(stored.into());
            meta.provenance.summary_source = complete.then(|| "peon".into());
            meta.provenance.summary_confidence = complete.then_some(0.9);
            meta.provenance.summary_observed_at = complete.then(|| "2026-10-31T10:00:00Z".into());
            store.try_write_session(&meta).unwrap();
            let before = std::fs::read(&metadata_path).unwrap();

            let durable = store.read_session(id).unwrap();
            let view = merge_live_session_info(
                live.clone(),
                Some(&durable),
                None,
                None,
                &Default::default(),
            );
            assert_eq!(view.summary.as_deref(), expected);
            assert_eq!(
                view.provenance.summary_source,
                meta.provenance.summary_source
            );
            assert_eq!(
                view.provenance.summary_confidence,
                meta.provenance.summary_confidence
            );
            assert_eq!(
                view.provenance.summary_observed_at,
                meta.provenance.summary_observed_at
            );
            assert_eq!(std::fs::read(&metadata_path).unwrap(), before);

            let summary = durable
                .provenance
                .current_summary(durable.summary.as_deref());
            assert_eq!(
                matches!(summary, metadata::provenance::CurrentSummary::Eligible(_)),
                complete
            );
        }
    }

    #[test]
    fn canonical_attention_clear_does_not_resurrect_cached_live_tuple() {
        let mut live = test_session_info("clear", "Clear", "/tmp", "running", "now");
        live.attention = Some("needs_you".into());
        live.observed_status = Some("waiting_for_input".into());
        live.needs_user_input = Some(true);
        live.detected_question = Some("Proceed?".into());
        live.suggested_options = Some(vec!["yes".into()]);
        live.summary = Some("Old summary".into());
        live.next_action = Some("Old action".into());
        live.blocker_description = Some("Old blocker".into());
        live.failed_command = Some("old command".into());
        live.failed_test = Some("old test".into());
        let mut meta = crate::test_support::test_session_metadata(
            "clear", "Clear", "/tmp", "running", "now", "now",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.final_observed_status_snapshot = None;
        meta.provenance.attention_source = Some("unknown".into());
        meta.provenance.attention_confidence = Some(0.0);
        meta.provenance.attention_origin = Some("direct_agent".into());
        let merged = merge_live_session_info(live, Some(&meta), None, None, &Default::default());
        assert_eq!(merged.attention, None);
        assert_eq!(merged.observed_status, None);
        assert_eq!(merged.needs_user_input, None);
        assert_eq!(merged.detected_question, None);
        assert_eq!(merged.suggested_options, None);
        assert_eq!(merged.summary, None);
        assert_eq!(merged.next_action, None);
        assert_eq!(merged.blocker_description, None);
        assert_eq!(merged.failed_command, None);
        assert_eq!(merged.failed_test, None);
        assert_eq!(
            merged.provenance.attention_source.as_deref(),
            Some("unknown")
        );
    }

    #[test]
    fn attention_and_work_provenance_remain_independent_in_live_and_final_views() {
        let live = test_session_info("split", "Split", "/tmp", "running", "now");
        let mut meta = crate::test_support::test_session_metadata(
            "split", "Split", "/tmp", "running", "now", "now",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.final_observed_status_snapshot = None;
        meta.metadata_source = "peon".into();
        meta.metadata_confidence = 0.55;
        meta.provenance.attention_source = Some("agent".into());
        meta.provenance.attention_confidence = Some(1.0);
        meta.provenance.attention_origin = Some("direct_agent".into());
        meta.provenance.summary_source = Some("user".into());
        let current =
            merge_live_session_info(live.clone(), Some(&meta), None, None, &Default::default());
        assert_eq!(current.metadata_source.as_deref(), Some("peon"));
        assert_eq!(
            current.provenance.attention_source.as_deref(),
            Some("agent")
        );
        assert_eq!(current.provenance.attention_confidence, Some(1.0));
        assert_eq!(current.provenance.summary_source.as_deref(), Some("user"));

        meta.lifecycle = "dead".into();
        meta.lifecycle_phase = "ended".into();
        meta.final_observed_status_snapshot = Some(metadata::ObservedStatusSnapshotMetadata {
            value: Some("done".into()),
            source: "peon".into(),
            confidence: Some(0.8),
            attention_origin: Some("peon".into()),
            observed_at: Some("later".into()),
        });
        let final_view =
            merge_live_session_info(live, Some(&meta), None, None, &Default::default());
        assert_eq!(
            final_view.provenance.attention_source.as_deref(),
            Some("peon")
        );
        assert_eq!(final_view.provenance.attention_confidence, Some(0.8));
        assert_eq!(
            final_view.provenance.attention_origin.as_deref(),
            Some("peon")
        );

        meta.lifecycle = "stopping".into();
        meta.lifecycle_phase = "ending".into();
        meta.final_observed_status_snapshot = None;
        meta.ending_observed_status_snapshot = Some(metadata::ObservedStatusSnapshotMetadata {
            value: Some("waiting_for_input".into()),
            source: "agent".into(),
            confidence: Some(1.0),
            attention_origin: Some("direct_agent".into()),
            observed_at: Some("ending".into()),
        });
        let ending_view = merge_live_session_info(
            test_session_info("split", "Split", "/tmp", "running", "now"),
            Some(&meta),
            None,
            None,
            &Default::default(),
        );
        assert_eq!(
            ending_view.provenance.attention_source.as_deref(),
            Some("agent")
        );
        assert_eq!(ending_view.provenance.attention_confidence, Some(1.0));
        assert_eq!(
            ending_view.provenance.attention_origin.as_deref(),
            Some("direct_agent")
        );
    }

    #[test]
    fn old_final_snapshot_normalizes_codex_hook_and_marks_unknown_origin() {
        let live = test_session_info("old", "Old", "/tmp", "ended", "now");
        let mut meta =
            crate::test_support::test_session_metadata("old", "Old", "/tmp", "ended", "now", "now");
        meta.lifecycle = "dead".into();
        meta.lifecycle_phase = "ended".into();
        meta.final_observed_status_snapshot = Some(metadata::ObservedStatusSnapshotMetadata {
            value: Some("done".into()),
            source: "codex_hook".into(),
            confidence: Some(0.9),
            attention_origin: None,
            observed_at: Some("before".into()),
        });
        let view = merge_live_session_info(live, Some(&meta), None, None, &Default::default());
        assert_eq!(view.provenance.attention_source.as_deref(), Some("agent"));
        assert_eq!(
            view.provenance.attention_origin.as_deref(),
            Some("legacy_unknown")
        );
    }
}
