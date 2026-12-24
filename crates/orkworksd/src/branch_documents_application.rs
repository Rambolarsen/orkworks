//! Application-owned branch document reads, pin reset and approved handoff.
use super::saved_record::{record_in, Lent, SavedRecord};
use super::SessionApplication;
use crate::{
    branch_documents::{self, Document, DocumentKind},
    AppState,
};
use std::{path::PathBuf, sync::Arc};

#[cfg(test)]
#[path = "branch_documents_application_tests.rs"]
mod tests;
pub(crate) struct Subject {
    pub root: PathBuf,
    pub store: Arc<crate::branch_documents_store::Store>,
    pub legacy: Option<crate::metadata::PlanReference>,
    pub launch: PathBuf,
    branch: Option<branch_documents::Identity>,
    head: Option<git2::Oid>,
    bound: bool,
}
/// Reads the store in a SQL workspace, so only for a blocking thread that holds no
/// application guard.
pub(crate) fn subject(state: &Arc<AppState>, id: &str) -> Result<Subject, String> {
    let saved = SavedRecord::read(state, id)?;
    subject_with(state, id, saved.as_ref())
}
/// As `subject`, with the record already read from the store.
fn subject_with(
    state: &AppState,
    id: &str,
    saved: Option<&SavedRecord>,
) -> Result<Subject, String> {
    let (store, meta) = {
        let ws = state
            .workspace
            .lock()
            .map_err(|_| "Workspace unavailable.")?;
        let ws = ws.as_ref().ok_or("Workspace unavailable.")?;
        (
            ws.metadata.branch_documents.clone(),
            record_in(ws, saved, id).ok_or("Session unavailable.")?,
        )
    };
    let (root, _) = crate::session_location::subject_with(state, id, saved)?;
    if meta.worktree_binding.is_none() {
        crate::session_location::WorktreeBinding::resolve(
            &meta.cwd,
            root.to_str().ok_or("Unsupported worktree path.")?,
        )
        .map_err(str::to_owned)?;
    }
    let branch = branch_documents::identity(&root).ok();
    let head = git2::Repository::open(&root)
        .ok()
        .and_then(|repo| repo.head().ok().and_then(|h| h.target()));
    Ok(Subject {
        root,
        store,
        legacy: meta.plan_path,
        launch: meta.cwd.into(),
        branch,
        head,
        bound: meta.worktree_binding.is_some(),
    })
}
fn current(state: &Arc<AppState>, id: &str, old: &Subject) -> bool {
    SavedRecord::read(state, id).is_ok_and(|saved| current_with(state, id, saved.as_ref(), old))
}
fn current_with(state: &AppState, id: &str, saved: Option<&SavedRecord>, old: &Subject) -> bool {
    subject_with(state, id, saved).is_ok_and(|now| {
        now.root == old.root
            && now.branch == old.branch
            && now.head == old.head
            && now.bound == old.bound
            && Arc::ptr_eq(&now.store, &old.store)
    })
}
fn current_metadata(
    state: &AppState,
    organization: &crate::session_archive::OrganizationStore,
    saved: Option<&SavedRecord>,
    meta: &crate::metadata::SessionMetadata,
    old: &Subject,
) -> bool {
    if meta.cwd != old.launch.to_string_lossy() || meta.worktree_binding.is_some() != old.bound {
        return false;
    }
    crate::session_location::subject_from_metadata(state, organization, saved, meta).is_ok_and(
        |root| {
            root == old.root
                && branch_documents::identity(&root).ok() == old.branch
                && git2::Repository::open(&root)
                    .ok()
                    .and_then(|repo| repo.head().ok().and_then(|h| h.target()))
                    == old.head
        },
    )
}
pub(crate) fn selected(
    state: &Arc<AppState>,
    id: &str,
    kind: Option<DocumentKind>,
    selection_id: Option<&str>,
) -> Result<(Subject, Document), String> {
    let context = subject(state, id)?;
    if let (Some(kind), Some(expected)) = (kind, selection_id) {
        if let Some(doc) = explicit_selection(&context, kind, expected) {
            if !current(state, id, &context) {
                return Err("Session workspace changed; refresh.".into());
            }
            return Ok((context, doc));
        }
    }
    let scan = context.store.scan(&context.root, true);
    if !current(state, id, &context) {
        return Err("Session workspace changed; refresh.".into());
    }
    let resolved = {
        let workspace = state
            .workspace
            .lock()
            .map_err(|_| "Workspace unavailable.")?;
        if !workspace
            .as_ref()
            .is_some_and(|ws| Arc::ptr_eq(&context.store, &ws.metadata.branch_documents))
        {
            return Err("Session workspace changed; refresh.".into());
        }
        branch_documents::resolve_from_scan(&context.store, &context.root, scan)
    };
    let mut result = None;
    if let Ok((identity, documents, _)) = &resolved {
        for wanted in kind
            .map(|k| vec![k])
            .unwrap_or_else(|| vec![DocumentKind::Implementation, DocumentKind::Design])
        {
            if let Some(doc) = documents.iter().find(|d| d.kind == wanted) {
                // A missing pinned selection is authoritative; never substitute
                // another document or another slot for an explicit request.
                if let Err(error) = branch_documents::validate_document(identity, doc) {
                    if kind.is_some() {
                        return Err(error);
                    }
                    continue;
                }
                result = Some(doc.clone());
                break;
            }
        }
    }
    if result.is_none() && (kind.is_none() || context.branch.is_none()) {
        if let Some(reference) = &context.legacy {
            let legacy_kind = branch_documents::kind_for_path(&reference.relative_path);
            if legacy_kind.is_some() && (kind.is_none() || kind == legacy_kind) {
                let path = crate::plan_handoff::resolve_openable_plan_reference(
                    &context.launch,
                    reference,
                )?;
                let root = reference
                    .worktree_root
                    .as_deref()
                    .map(PathBuf::from)
                    .unwrap_or(context.launch.clone());
                if context.bound
                    && root.canonicalize().map_err(|_| "Document unavailable.")? != context.root
                {
                    return Err("Document is outside the bound worktree.".into());
                }
                // Legacy session-local fallback is readable, never a shared write.
                if path.starts_with(&root.canonicalize().map_err(|_| "Document unavailable.")?) {
                    result = Some(branch_documents::document(
                        &root,
                        &reference.relative_path,
                        reference.source,
                        reference.source == crate::metadata::PlanSource::UserSelected,
                    )?);
                }
            }
        }
    }
    if !current(state, id, &context) {
        return Err("Session workspace changed; refresh.".into());
    }
    if let Ok((before, _, _)) = resolved {
        if branch_documents::identity(&context.root)? != before {
            return Err("Branch changed; refresh.".into());
        }
    }
    Ok((
        context,
        result.ok_or("No available document for this step.")?,
    ))
}

fn explicit_selection(context: &Subject, kind: DocumentKind, expected: &str) -> Option<Document> {
    let reference = context.legacy.as_ref()?;
    if reference.source != crate::metadata::PlanSource::UserSelected {
        return None;
    }
    let root = PathBuf::from(reference.worktree_root.as_deref()?);
    if context.bound && root.canonicalize().ok()? != context.root {
        return None;
    }
    crate::plan_handoff::resolve_openable_plan_reference(&context.root, reference).ok()?;
    let doc =
        branch_documents::document(&root, &reference.relative_path, reference.source, true).ok()?;
    let branch = branch_documents::identity(&root).ok();
    if doc.kind != kind || doc.selection_id(branch.as_ref()) != expected {
        return None;
    }
    if let Some(branch) = &branch {
        context
            .store
            .with_current_document(branch, &doc, &mut || Ok(()))
            .ok()?;
    }
    Some(doc)
}

impl SessionApplication {
    pub(crate) fn reset_invalid_documents(
        &self,
        id: &str,
        recovery_id: &str,
    ) -> Result<(), String> {
        use crate::session_projection::LocationInputs;
        let saved = SavedRecord::read(&self.state, id)?.map(|saved| saved.info());
        let inputs = {
            let _fence = self
                .state
                .lock_projection_fence_result(crate::input_fence_metrics::FenceHolder::Other)
                .map_err(|_| "Workspace unavailable.")?;
            LocationInputs::capture_with_remembered(&self.state, id, saved.as_ref())
                .ok_or("Session unavailable.")?
        };
        let context = subject(&self.state, id)?;
        let branch = context
            .branch
            .as_ref()
            .ok_or("No shared branch to reset.")?;
        let lease = {
            let workspace = self
                .state
                .workspace
                .lock()
                .map_err(|_| "Workspace unavailable.")?;
            let workspace = workspace.as_ref().ok_or("Workspace unavailable.")?;
            if !Arc::ptr_eq(&context.store, &workspace.metadata.branch_documents) {
                return Err("Workspace changed; refresh.".into());
            }
            workspace
                .lease
                .clone()
                .ok_or("Workspace writer unavailable; reopen the workspace.")?
        };
        let snapshot = context
            .store
            .recovery_id(&context.root)
            .ok_or("Saved choices changed or cannot be preserved safely; refresh.")?;
        if inputs.bind_recovery(&snapshot) != recovery_id {
            return Err(
                "Saved choices or session location changed; refresh before resetting.".into(),
            );
        }
        let held = SavedRecord::hold_blocking(&self.state, id)?;
        let saved = held.as_ref().map(SavedRecord::info);
        context.store.reset_invalid(&context.root, &snapshot, || {
            // Reinspect Git/process location outside the input fence, then
            // compare raw location inputs and exact owner without waiting.
            if inputs.resolve_root().as_ref() != Some(&context.root)
                || branch_documents::identity(&context.root).ok().as_ref() != Some(branch)
            {
                return Err("Branch or worktree changed; refresh.".into());
            }
            let fence = self
                .state
                .try_lock_projection_fence(crate::input_fence_metrics::FenceHolder::Other)
                .map_err(|_| "Workspace busy; refresh and try again.")?;
            let workspace = self
                .state
                .workspace
                .try_lock()
                .map_err(|_| "Workspace busy; refresh and try again.")?;
            let owner = workspace.as_ref().ok_or("Workspace unavailable.")?;
            if !Arc::ptr_eq(&context.store, &owner.metadata.branch_documents)
                || !owner
                    .lease
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &lease))
                || LocationInputs::try_capture_owned(&self.state, id, owner, saved.as_ref())
                    .as_ref()
                    != Some(&inputs)
            {
                return Err(
                    "Workspace or session location changed; refresh before resetting.".into(),
                );
            }
            Ok((fence, workspace))
        })
    }
    pub(crate) fn read_document_content(
        &self,
        id: &str,
        kind: Option<DocumentKind>,
        selection_id: Option<&str>,
    ) -> Result<String, String> {
        if kind.is_none() {
            if let Ok(content) = self.read_plan_content(id) {
                return Ok(content);
            }
        }
        let (context, mut doc) = selected(&self.state, id, kind, selection_id)?;
        let root = PathBuf::from(
            doc.reference
                .worktree_root
                .as_deref()
                .ok_or("Document anchor unavailable.")?,
        );
        let content = branch_documents::read_document(&root, &doc.reference.relative_path)?;
        doc.content_hash = branch_documents::content_hash(&content);
        let document_branch = branch_documents::identity(&root).ok();
        if selection_id
            .is_some_and(|expected| expected != doc.selection_id(document_branch.as_ref()))
        {
            return Err("Document selection changed; refresh.".into());
        }
        if !current(&self.state, id, &context) {
            return Err("Session workspace changed; refresh.".into());
        }
        #[cfg(test)]
        if let Some(hook) = context.store.before_content_return.lock().unwrap().take() {
            hook();
        }
        let saved = SavedRecord::read(&self.state, id)?;
        let saved = saved.as_ref();
        let workspace = self
            .state
            .workspace
            .lock()
            .map_err(|_| "Workspace unavailable.")?;
        let ws = workspace.as_ref().ok_or("Workspace unavailable.")?;
        if !Arc::ptr_eq(&context.store, &ws.metadata.branch_documents) {
            return Err("Session workspace changed; refresh.".into());
        }
        let meta = record_in(ws, saved, id).ok_or("Session unavailable.")?;
        let organization = &ws.metadata.organization;
        if !current_metadata(&self.state, organization, saved, &meta, &context) {
            return Err("Session workspace changed; refresh.".into());
        }
        if let Some(branch) = &document_branch {
            context
                .store
                .with_current_document(branch, &doc, &mut || {
                    current_metadata(&self.state, organization, saved, &meta, &context)
                        .then_some(())
                        .ok_or(())
                })
                .map_err(|_| "Document selection changed; refresh.")?;
        } else if meta.plan_path != context.legacy {
            return Err("Document selection changed; refresh.".into());
        }
        Ok(content)
    }
    pub(crate) fn reset_document_pin(
        &self,
        id: &str,
        kind: DocumentKind,
        selection_id: Option<&str>,
    ) -> Result<(), String> {
        let context = subject(&self.state, id)?;
        let key = branch_documents::identity(&context.root)?;
        let held = SavedRecord::hold_blocking(&self.state, id)?;
        let saved = held.as_ref();
        let _fence = self
            .state
            .lock_projection_fence_result(crate::input_fence_metrics::FenceHolder::Other)
            .map_err(|_| "Workspace unavailable.")?;
        if !current_with(&self.state, id, saved, &context) {
            return Err("Session workspace changed; refresh.".into());
        }
        let workspace = self
            .state
            .workspace
            .lock()
            .map_err(|_| "Workspace unavailable.")?;
        let ws = workspace
            .as_ref()
            .filter(|ws| Arc::ptr_eq(&context.store, &ws.metadata.branch_documents))
            .ok_or("Session workspace changed; refresh.")?;
        let meta = record_in(ws, saved, id).ok_or("Session unavailable.")?;
        let organization = &ws.metadata.organization;
        if !current_metadata(&self.state, organization, saved, &meta, &context) {
            return Err("Session workspace changed; refresh.".into());
        }
        context.store.use_latest(&key, kind, selection_id)
    }
    pub(crate) async fn request_document_review(
        &self,
        id: &str,
        kind: Option<DocumentKind>,
        selection_id: Option<&str>,
    ) -> Result<(), String> {
        let (identity, control_tx) = {
            let sessions = self.state.sessions.lock().unwrap();
            let handle = sessions.get(id).ok_or("Session runtime unavailable.")?;
            (handle.runtime.identity(), handle.runtime.control_tx.clone())
        };
        let (reader, target) = (self.state.clone(), id.to_owned());
        let has_plan = kind.is_none()
            && tokio::task::spawn_blocking(move || {
                SessionApplication::new(reader).read_plan_content(&target)
            })
            .await
            .is_ok_and(|content| content.is_ok());
        if has_plan {
            return self
                .request_plan_review_to_runtime(id, &identity, &control_tx)
                .await
                .map_err(|_| "Could not request plan review.".into());
        }
        let captured = self.state.clone();
        let target = id.to_owned();
        let expected = selection_id.map(str::to_owned);
        let (context, mut doc) = tokio::task::spawn_blocking(move || {
            selected(&captured, &target, kind, expected.as_deref())
        })
        .await
        .map_err(|_| "Document inspection failed.")??;
        let held = SavedRecord::hold(&self.state, id).await?;
        let live = {
            let ws = self.state.workspace.lock().unwrap();
            ws.as_ref()
                .and_then(|ws| record_in(ws, held.as_ref(), id))
                .is_some_and(|meta| meta.lifecycle == "alive")
        };
        if !live || !current_with(&self.state, id, held.as_ref(), &context) {
            return Err("Session workspace changed; refresh.".into());
        }
        let held = Lent::new(held);
        let root = PathBuf::from(
            doc.reference
                .worktree_root
                .as_deref()
                .ok_or("Document anchor unavailable.")?,
        );
        let path = root.join(&doc.reference.relative_path);
        let content = branch_documents::read_document(&root, &doc.reference.relative_path)?;
        doc.content_hash = branch_documents::content_hash(&content);
        let document_branch = branch_documents::identity(&root).ok();
        if selection_id
            .is_some_and(|expected| expected != doc.selection_id(document_branch.as_ref()))
        {
            return Err("Document selection changed; refresh.".into());
        }
        let prompt=format!("Please review the plan or specification at {}. Delegate this review to a subagent if you can; otherwise review it yourself. Check for missing requirements, risky assumptions, and unclear steps, then report the findings.\r",path.display());
        let checked_state = self.state.clone();
        let target = id.to_owned();
        let audit_store = context.store.clone();
        crate::runtime::terminal_runtime::submit_approved_input_to_runtime_with_admission(
            &self.state,
            id,
            &identity,
            &control_tx,
            prompt,
            move |send| {
                let held = held.take()?;
                let saved = held.as_ref();
                if !current_with(&checked_state, &target, saved, &context) {
                    return Err(());
                }
                let workspace = checked_state.workspace.lock().map_err(|_| ())?;
                let ws = workspace.as_ref().ok_or(())?;
                if !Arc::ptr_eq(&context.store, &ws.metadata.branch_documents) {
                    return Err(());
                }
                let meta = record_in(ws, saved, &target).ok_or(())?;
                let organization = &ws.metadata.organization;
                if meta.lifecycle != "alive"
                    || !current_metadata(&checked_state, organization, saved, &meta, &context)
                {
                    return Err(());
                }
                if let Some(binding) = &meta.worktree_binding {
                    if binding.validate().map_err(|_| ())? != context.root {
                        return Err(());
                    }
                }
                if let Some(branch) = &document_branch {
                    context.store.with_current_document(branch, &doc, &mut || {
                        if !current_metadata(&checked_state, organization, saved, &meta, &context) {
                            return Err(());
                        }
                        send()
                    })
                } else {
                    // Detached/non-Git documents remain session-local. They have
                    // no shared record, but retain the same stale-content fence.
                    if meta.plan_path != context.legacy {
                        return Err(());
                    }
                    let content =
                        branch_documents::read_document(&root, &doc.reference.relative_path)
                            .map_err(|_| ())?;
                    if branch_documents::content_hash(&content) != doc.content_hash {
                        return Err(());
                    }
                    send()
                }
            },
        )
        .await
        .map_err(|_| "Could not deliver review request.")?;
        if let Some(ws) = self.state.workspace.lock().unwrap().as_ref() {
            if !Arc::ptr_eq(&audit_store, &ws.metadata.branch_documents) {
                return Ok(());
            }
            ws.metadata.append_event(
                id,
                &crate::metadata::Event {
                    event_type: "plan_review_requested".into(),
                    timestamp: chrono::Utc::now().to_rfc3339(),
                    status: "working".into(),
                    observed_status: Some("working".into()),
                    confidence: None,
                    summary: Some("User requested document review.".into()),
                    source: Some("user".into()),
                    recommendation_id: None,
                },
            );
        }
        Ok(())
    }
}
