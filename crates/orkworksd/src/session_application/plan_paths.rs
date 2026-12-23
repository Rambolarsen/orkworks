//! Rules for a session's plan path, shared by the JSON and SQL writers. They read
//! files and Git, so the SQL writers run them before the store is involved.
use super::*;
use crate::branch_documents_store::Store as BranchDocuments;
use crate::metadata::{PlanReference, PlanSource, SessionMetadata};
use std::io::{Error, ErrorKind};

#[derive(PartialEq)]
pub(super) struct PlanLocation {
    pub(super) directory: PathBuf,
    branch: Option<crate::branch_documents::Identity>,
    head: Option<git2::Oid>,
}

impl PlanLocation {
    pub(super) fn capture(state: &AppState, meta: &SessionMetadata) -> Result<Self, String> {
        let (directory, _) = crate::session_location::effective_directory(
            state,
            &SessionInfo::baseline_from_metadata(meta),
        )?;
        if meta.worktree_binding.is_none() && git::worktree_root(Path::new(&meta.cwd)).is_some() {
            crate::session_location::WorktreeBinding::resolve(
                &meta.cwd,
                directory.to_str().ok_or("Unsupported directory.")?,
            )
            .map_err(str::to_owned)?;
        }
        let branch = crate::branch_documents::identity(&directory).ok();
        let head = git2::Repository::discover(&directory)
            .ok()
            .and_then(|repo| repo.head().ok().and_then(|h| h.target()));
        Ok(Self {
            directory,
            branch,
            head,
        })
    }

    pub(super) fn matches(&self, state: &AppState, meta: &SessionMetadata) -> bool {
        Self::capture(state, meta).is_ok_and(|now| now == *self)
    }
}

/// What an automatic plan path does to a session.
pub(super) enum PlanChange {
    Set(PlanReference),
    /// The session keeps its plan, but its branch learns of this document.
    DocumentOnly(PlanReference),
    Keep,
}

/// The directory a reported path is relative to. `follow` finds the worktree of
/// a session that is not bound to one.
pub(super) fn report_root(
    meta: &SessionMetadata,
    follow: impl FnOnce() -> Result<Option<PathBuf>, SessionError>,
    workspace: PathBuf,
) -> Result<PathBuf, SessionError> {
    let root = if let Some(binding) = &meta.worktree_binding {
        binding.validate().map_err(|_| SessionError::Conflict)?
    } else {
        follow()?.unwrap_or(workspace)
    };
    if meta.worktree_binding.is_none() && git::worktree_root(Path::new(&meta.cwd)).is_some() {
        crate::session_location::WorktreeBinding::resolve(
            &meta.cwd,
            root.to_str().ok_or(SessionError::Conflict)?,
        )
        .map_err(|_| SessionError::Conflict)?;
    }
    Ok(root)
}

pub(super) fn reported_plan(
    meta: &SessionMetadata,
    root: &Path,
    path: &str,
) -> std::io::Result<PlanChange> {
    if meta.lifecycle != "alive" {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "session not active",
        ));
    }
    let pinned = meta
        .plan_path
        .as_ref()
        .is_some_and(|reference| reference.source == PlanSource::UserSelected);
    let relative_path = match normalize_reported_plan_path(root, path) {
        Ok(path) => path,
        Err(_) if pinned => return Ok(PlanChange::Keep),
        Err(_) => return Err(Error::new(ErrorKind::InvalidInput, "invalid plan path")),
    };
    let reference = PlanReference {
        worktree_root: Some(root.to_string_lossy().into_owned()),
        relative_path,
        source: PlanSource::HookReported,
    };
    // The legacy single reference remains pinned, but a fresh report for the
    // other branch slot is independent of it.
    Ok(if pinned {
        PlanChange::DocumentOnly(reference)
    } else {
        PlanChange::Set(reference)
    })
}

pub(super) fn printed_plan(
    meta: &SessionMetadata,
    root: &PathBuf,
    path: &str,
    home: Option<&Path>,
) -> PlanChange {
    let Ok((worktree_root, relative_path)) = resolve_printed_plan_path_with_home(root, path, home)
    else {
        return PlanChange::Keep;
    };
    if meta.worktree_binding.is_some() && &worktree_root != root {
        return PlanChange::Keep;
    }
    let reference = PlanReference {
        worktree_root: Some(worktree_root.to_string_lossy().into_owned()),
        relative_path,
        source: PlanSource::TerminalFallback,
    };
    if meta.plan_path.is_some() {
        PlanChange::DocumentOnly(reference)
    } else {
        PlanChange::Set(reference)
    }
}

pub(super) fn selected_plan(
    meta: &SessionMetadata,
    root: &PathBuf,
    path: &str,
) -> std::io::Result<PlanReference> {
    let refused = |reason| Error::new(ErrorKind::PermissionDenied, reason);
    let (worktree_root, relative_path) = resolve_printed_plan_path(root, path)
        .map_err(|_| refused("plan path resolution failed"))?;
    if meta.worktree_binding.is_some() && &worktree_root != root {
        return Err(refused("document is outside the bound worktree"));
    }
    Ok(PlanReference {
        worktree_root: Some(worktree_root.to_string_lossy().into_owned()),
        relative_path,
        source: PlanSource::UserSelected,
    })
}

/// Follows a saved report: its branch document, then its event.
pub(super) fn finish_plan_report(
    documents: &BranchDocuments,
    events: &metadata::MetadataStore,
    id: &str,
    meta: &SessionMetadata,
) -> Result<(), SessionError> {
    if let Some(reference) = &meta.plan_path {
        crate::branch_documents::publish(documents, reference)
            .map_err(|_| SessionError::Conflict)?;
    }
    events.append_event(id, &plan_event(meta, "session.plan_path_hooked", "agent"));
    Ok(())
}

/// Follows a saved selection: its branch document, its event and its answer.
pub(super) fn finish_plan_selection(
    documents: &BranchDocuments,
    events: &metadata::MetadataStore,
    id: &str,
    meta: &SessionMetadata,
) -> Result<PlanSelectionResult, SessionError> {
    if let Some(reference) = &meta.plan_path {
        crate::branch_documents::publish(documents, reference)
            .map_err(|_| SessionError::Conflict)?;
    }
    let document = meta.plan_path.as_ref().and_then(|reference| {
        let root = Path::new(reference.worktree_root.as_deref()?);
        crate::branch_documents::document(root, &reference.relative_path, reference.source, true)
            .ok()
            .map(|doc| {
                let branch = crate::branch_documents::identity(root).ok();
                (
                    doc.kind,
                    doc.selection_id(branch.as_ref()),
                    branch.map(|id| id.branch.trim_start_matches("refs/heads/").to_owned()),
                )
            })
    });
    events.append_event(
        id,
        &plan_event(meta, "session.plan_selected_by_user", "user"),
    );
    Ok(PlanSelectionResult {
        kind: document.as_ref().map(|d| d.0),
        branch: document.as_ref().and_then(|d| d.2.clone()),
        selection_id: document.map(|d| d.1),
    })
}

fn plan_event(meta: &SessionMetadata, event_type: &str, source: &str) -> metadata::Event {
    metadata::Event {
        event_type: event_type.into(),
        timestamp: iso_now(),
        status: meta.status.clone(),
        observed_status: meta.observed_status.clone(),
        confidence: Some(1.0),
        summary: None,
        source: Some(source.into()),
        recommendation_id: None,
    }
}
