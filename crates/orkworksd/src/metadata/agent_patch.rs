//! Strict, field-scoped agent mutation of the canonical session record.

use super::provenance::{checkpoint_allowed, snapshot, structured_note, ReportedBoundary};
use super::session_transactions::{
    MetadataRevision, RevisionedSession, SessionTransactionError, WriteScope,
};
use super::{
    canonical_attention, source_priority, MetadataStore, PlanReference, PlanSource, SessionMetadata,
};
use crate::plan_handoff::resolve_printed_plan_path_with_home;
use crate::workspace_runtime::iso_now;
use serde::{Deserialize, Deserializer, Serialize};
use std::io;
use std::path::Path;

#[derive(Debug)]
enum PatchSemanticError {
    Conflict,
    BadRequest,
    Unauthorized,
}

impl std::fmt::Display for PatchSemanticError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict => formatter.write_str("agent metadata conflict"),
            Self::BadRequest => formatter.write_str("invalid agent metadata"),
            Self::Unauthorized => formatter.write_str("session is not live"),
        }
    }
}

impl std::error::Error for PatchSemanticError {}

fn semantic_error(error: PatchSemanticError) -> io::Error {
    io::Error::other(error)
}

fn require_live(meta: &SessionMetadata) -> io::Result<()> {
    if meta.lifecycle == "alive" && meta.lifecycle_phase == "active" && meta.status == "running" {
        Ok(())
    } else {
        Err(semantic_error(PatchSemanticError::Unauthorized))
    }
}

#[derive(Debug, Deserialize)]
#[serde(
    rename_all = "camelCase",
    deny_unknown_fields,
    try_from = "RawEnvelope"
)]
pub(crate) struct AgentPatchEnvelope {
    pub(crate) metadata_revision: MetadataRevision,
    pub(crate) patch: AgentPatch,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawEnvelope {
    metadata_revision: MetadataRevision,
    patch: AgentPatch,
}

impl TryFrom<RawEnvelope> for AgentPatchEnvelope {
    type Error = &'static str;

    fn try_from(value: RawEnvelope) -> Result<Self, Self::Error> {
        value.patch.validate()?;
        Ok(Self {
            metadata_revision: value.metadata_revision,
            patch: value.patch,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AgentPatch {
    #[serde(skip)]
    observed_head: Option<(std::path::PathBuf, String, Vec<String>)>,
    #[serde(default, deserialize_with = "present_object")]
    attention_state: Option<AttentionState>,
    #[serde(default, deserialize_with = "present_object")]
    agent_metadata: Option<AgentMetadata>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AttentionState {
    #[serde(deserialize_with = "nullable")]
    observed_status: Option<String>,
    #[serde(deserialize_with = "nullable")]
    needs_user_input: Option<bool>,
    #[serde(deserialize_with = "nullable")]
    detected_question: Option<String>,
    #[serde(deserialize_with = "nullable")]
    suggested_options: Option<Vec<String>>,
}

fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(deserializer)
}

fn present_object<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Clone, Debug, Default, Serialize)]
enum FieldUpdate<T> {
    #[default]
    Omitted,
    Clear,
    Set(T),
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for FieldUpdate<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Option::<T>::deserialize(deserializer)? {
            Some(value) => Self::Set(value),
            None => Self::Clear,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AgentMetadata {
    #[serde(default, deserialize_with = "present_object")]
    checkpoint_boundary: Option<ReportedBoundary>,
    #[serde(default, deserialize_with = "present_object")]
    work_fields: Option<WorkFields>,
    #[serde(default)]
    summary: FieldUpdate<String>,
    #[serde(default)]
    plan_path: FieldUpdate<String>,
    #[serde(default)]
    worktree_path: FieldUpdate<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkFields {
    task: String,
    #[serde(deserialize_with = "nullable")]
    next_action: Option<String>,
    work_phase: String,
    #[serde(deserialize_with = "nullable")]
    blocker_description: Option<String>,
    #[serde(deserialize_with = "nullable")]
    failed_command: Option<String>,
    #[serde(deserialize_with = "nullable")]
    failed_test: Option<String>,
}

impl WorkFields {
    fn failure_report(&self, summary: &FieldUpdate<String>) -> Option<String> {
        let failed = self.failed_test.is_some() || self.failed_command.is_some();
        let blocked = self.work_phase == "debugging" && self.blocker_description.is_some();
        if !failed && !blocked {
            return None;
        }
        let detail = match summary {
            FieldUpdate::Set(text) if checkpoint_allowed(text) => text.as_str(),
            FieldUpdate::Omitted if failed => "Failure reported without a summary",
            _ => return None,
        };
        let mut parts = Vec::new();
        if let Some(command) = self.failed_command.as_deref() {
            let runners = [
                "cargo test",
                "node --test",
                "pnpm test",
                "npm test",
                "pytest",
                "dotnet test",
            ];
            if runners.iter().any(|runner| {
                command == *runner
                    || command
                        .strip_prefix(*runner)
                        .and_then(|tail| tail.strip_prefix(' '))
                        .is_some_and(super::provenance::safe_path)
            }) {
                parts.push(command);
            }
        }
        if let Some(test) = self.failed_test.as_deref() {
            if super::provenance::safe_path(test) && !parts.contains(&test) {
                parts.push(test);
            }
        }
        parts.push(detail);
        let mut report = parts.join(" | ");
        if report.len() > 384 {
            let mut end = 381;
            while !report.is_char_boundary(end) {
                end -= 1;
            }
            report.truncate(end);
            report.push('…');
        }
        Some(report)
    }
}

impl AttentionState {
    fn validate(&self) -> Result<(), &'static str> {
        let status = self.observed_status.as_deref();
        if !matches!(
            status,
            None | Some(
                "waiting_for_input"
                    | "blocked"
                    | "failed"
                    | "capped"
                    | "working"
                    | "idle"
                    | "stale"
                    | "done"
            )
        ) {
            return Err("invalid observed status");
        }
        let input = self.needs_user_input == Some(true);
        if status == Some("waiting_for_input") && !input {
            return Err("waiting status requires user input");
        }
        if input
            && !matches!(
                status,
                Some("waiting_for_input" | "blocked" | "failed" | "capped")
            )
        {
            return Err("status cannot require user input");
        }
        if let Some(question) = &self.detected_question {
            if !valid_text(question) || !input {
                return Err("question requires user input");
            }
        }
        if let Some(options) = &self.suggested_options {
            if options.iter().any(|option| !valid_text(option)) {
                return Err("invalid suggested option");
            }
            if !options.is_empty() && self.detected_question.is_none() {
                return Err("options require a question");
            }
        }
        if !input
            && (self.detected_question.is_some()
                || self
                    .suggested_options
                    .as_ref()
                    .is_some_and(|options| !options.is_empty()))
        {
            return Err("prompt fields require user input");
        }
        Ok(())
    }
}

fn valid_text(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control)
}

/// Where a patch's paths lead for one saved record. Finding this out reads files
/// and Git, so it happens before the record is changed.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ResolvedPaths {
    binding: Option<crate::session_location::WorktreeBinding>,
    plan: Option<PlanReference>,
}

impl ResolvedPaths {
    pub(crate) fn worktree_binding(&self) -> Option<&crate::session_location::WorktreeBinding> {
        self.binding.as_ref()
    }
}

impl AgentPatch {
    pub(crate) fn observe_checkpoint(&mut self, root: std::path::PathBuf) {
        let Some(AgentMetadata {
            summary: FieldUpdate::Set(text),
            checkpoint_boundary,
            ..
        }) = &self.agent_metadata
        else {
            return;
        };
        if (structured_note(text) || checkpoint_boundary.is_some())
            && !self.touches_worktree_binding()
        {
            let commit = *checkpoint_boundary == Some(ReportedBoundary::Commit);
            self.observed_head = snapshot(&root, commit).map(|(oid, paths)| (root, oid, paths));
        }
    }

    fn validate(&self) -> Result<(), &'static str> {
        if self.attention_state.is_none() && self.agent_metadata.is_none() {
            return Err("empty patch");
        }
        if let Some(attention) = &self.attention_state {
            attention.validate()?;
        }
        if let Some(agent) = &self.agent_metadata {
            if agent.checkpoint_boundary.is_some() {
                let FieldUpdate::Set(text) = &agent.summary else {
                    return Err("checkpoint requires a fresh summary");
                };
                if structured_note(text)
                    || !checkpoint_allowed(text)
                    || agent.work_fields.as_ref().is_some_and(|work| {
                        work.failed_test.is_some() || work.failed_command.is_some()
                    })
                {
                    return Err("invalid checkpoint boundary");
                }
            }
            if agent.work_fields.is_none()
                && matches!(agent.summary, FieldUpdate::Omitted)
                && matches!(agent.plan_path, FieldUpdate::Omitted)
                && matches!(agent.worktree_path, FieldUpdate::Omitted)
            {
                return Err("empty agent metadata");
            }
            if let FieldUpdate::Set(summary) = &agent.summary {
                if !valid_text(summary)
                    || (super::provenance::structured_note(summary)
                        && !super::provenance::checkpoint_allowed(summary))
                {
                    return Err("invalid summary");
                }
            }
            if let FieldUpdate::Set(path) = &agent.plan_path {
                if !valid_text(path) || Path::new(path).is_absolute() || path.starts_with('~') {
                    return Err("invalid plan path");
                }
            }
            if let Some(work) = &agent.work_fields {
                if !valid_text(&work.task)
                    || !matches!(
                        work.work_phase.as_str(),
                        "ideation" | "implementation" | "review" | "debugging" | "unknown"
                    )
                {
                    return Err("invalid work fields");
                }
                if [
                    work.next_action.as_deref(),
                    work.blocker_description.as_deref(),
                    work.failed_command.as_deref(),
                    work.failed_test.as_deref(),
                ]
                .into_iter()
                .flatten()
                .any(|value| !valid_text(value))
                {
                    return Err("invalid work field text");
                }
            }
        }
        Ok(())
    }

    pub(crate) fn scope(&self) -> WriteScope {
        WriteScope {
            attention: self.attention_state.is_some(),
            work: self
                .agent_metadata
                .as_ref()
                .is_some_and(|agent| agent.work_fields.is_some()),
            summary: self.updates_summary(),
        }
    }

    pub(crate) fn changes_plan(&self) -> bool {
        let agent = self.agent_metadata.as_ref();
        agent.is_some_and(|agent| !matches!(agent.plan_path, FieldUpdate::Omitted))
    }

    pub(crate) fn updates_summary(&self) -> bool {
        self.agent_metadata
            .as_ref()
            .is_some_and(|agent| !matches!(agent.summary, FieldUpdate::Omitted))
    }

    pub(crate) fn touches_worktree_binding(&self) -> bool {
        self.agent_metadata
            .as_ref()
            .is_some_and(|agent| !matches!(agent.worktree_path, FieldUpdate::Omitted))
    }

    fn validate_current(
        &self,
        meta: &SessionMetadata,
        check_source: bool,
        branch_store: Option<&crate::branch_documents_store::Store>,
    ) -> io::Result<Option<PlanReference>> {
        if check_source && self.attention_state.is_some() {
            let source = meta
                .provenance
                .attention_source
                .as_deref()
                .unwrap_or(&meta.metadata_source);
            if !source_priority::can_overwrite("agent", source, None) {
                return Err(semantic_error(PatchSemanticError::Conflict));
            }
        }
        let Some(agent) = &self.agent_metadata else {
            return Ok(None);
        };
        if check_source
            && agent.work_fields.is_some()
            && !source_priority::can_overwrite("agent", &meta.metadata_source, None)
        {
            return Err(semantic_error(PatchSemanticError::Conflict));
        }
        if check_source
            && !matches!(agent.summary, FieldUpdate::Omitted)
            && !source_priority::can_overwrite(
                "agent",
                meta.provenance
                    .summary_source
                    .as_deref()
                    .unwrap_or("unknown"),
                None,
            )
        {
            return Err(semantic_error(PatchSemanticError::Conflict));
        }
        if let FieldUpdate::Set(path) = &agent.worktree_path {
            crate::session_location::WorktreeBinding::resolve(&meta.cwd, path)
                .map_err(|_| semantic_error(PatchSemanticError::BadRequest))?;
        }
        if matches!(agent.plan_path, FieldUpdate::Omitted) {
            return Ok(None);
        }
        if meta
            .plan_path
            .as_ref()
            .is_some_and(|plan| plan.source == PlanSource::UserSelected)
            && matches!(agent.plan_path, FieldUpdate::Clear)
        {
            return Err(semantic_error(PatchSemanticError::Conflict));
        }
        let FieldUpdate::Set(path) = &agent.plan_path else {
            return Ok(None);
        };
        let binding = match &agent.worktree_path {
            FieldUpdate::Set(root) => Some(
                crate::session_location::WorktreeBinding::resolve(&meta.cwd, root)
                    .map_err(|_| semantic_error(PatchSemanticError::BadRequest))?,
            ),
            FieldUpdate::Clear => None,
            FieldUpdate::Omitted => meta.worktree_binding.clone(),
        };
        let launch = binding
            .as_ref()
            .map(|b| b.validate())
            .transpose()
            .map_err(|_| semantic_error(PatchSemanticError::BadRequest))?
            .unwrap_or_else(|| Path::new(&meta.cwd).to_owned());
        // `AgentPatch::validate` already rejects `~`-prefixed and absolute plan paths,
        // so home expansion never applies here.
        let (root, relative_path) = resolve_printed_plan_path_with_home(&launch, path, None)
            .map_err(|_| semantic_error(PatchSemanticError::BadRequest))?;
        if binding.is_some() && root != launch {
            return Err(semantic_error(PatchSemanticError::BadRequest));
        }
        if let Some(pin) = meta
            .plan_path
            .as_ref()
            .filter(|plan| plan.source == PlanSource::UserSelected)
        {
            let independent = crate::branch_documents::kind_for_path(&pin.relative_path)
                .zip(crate::branch_documents::kind_for_path(&relative_path))
                .is_some_and(|(pinned, reported)| pinned != reported);
            let shared_pin = if pin.worktree_root.is_some()
                && crate::branch_documents::kind_for_path(&pin.relative_path).is_some()
            {
                match (
                    branch_store,
                    crate::branch_documents::identity(&root).ok(),
                    crate::branch_documents::kind_for_path(&relative_path),
                ) {
                    (Some(store), Some(identity), Some(kind)) => Some(
                        store
                            .load(&identity)
                            .map_err(io::Error::other)?
                            .iter()
                            .any(|doc| doc.kind == kind && doc.pinned),
                    ),
                    _ => None,
                }
            } else {
                None
            };
            if shared_pin.unwrap_or(!independent) {
                return Err(semantic_error(PatchSemanticError::Conflict));
            }
        }
        Ok(Some(PlanReference {
            worktree_root: Some(root.to_string_lossy().into_owned()),
            relative_path,
            source: PlanSource::AgentReported,
        }))
    }

    /// The checks and paths of a patch to one saved record.
    pub(crate) fn resolve(
        &self,
        record: &RevisionedSession,
        expected: &MetadataRevision,
        has_managed_worktree: impl FnOnce() -> bool,
        branch_store: &crate::branch_documents_store::Store,
    ) -> Result<ResolvedPaths, AgentPatchError> {
        if &record.revision != expected {
            return Err(AgentPatchError::Conflict);
        }
        if self.touches_worktree_binding() && has_managed_worktree() {
            return Err(AgentPatchError::Conflict);
        }
        self.resolve_paths(&record.metadata, Some(branch_store))
            .map_err(|error| map_error(SessionTransactionError::Io(error)))
    }

    fn resolve_paths(
        &self,
        meta: &SessionMetadata,
        branch_store: Option<&crate::branch_documents_store::Store>,
    ) -> io::Result<ResolvedPaths> {
        require_live(meta)?;
        let plan = self.validate_current(meta, true, branch_store)?;
        let binding = match self.agent_metadata.as_ref().map(|a| &a.worktree_path) {
            Some(FieldUpdate::Set(path)) => Some(
                crate::session_location::WorktreeBinding::resolve(&meta.cwd, path)
                    .map_err(|_| semantic_error(PatchSemanticError::BadRequest))?,
            ),
            _ => None,
        };
        Ok(ResolvedPaths { binding, plan })
    }

    pub(crate) fn target_worktree_binding(
        &self,
        meta: &SessionMetadata,
    ) -> Result<Option<crate::session_location::WorktreeBinding>, AgentPatchError> {
        match self.agent_metadata.as_ref().map(|a| &a.worktree_path) {
            Some(FieldUpdate::Set(path)) => {
                crate::session_location::WorktreeBinding::resolve(&meta.cwd, path)
                    .map(Some)
                    .map_err(|_| AgentPatchError::BadRequest)
            }
            _ => Ok(None),
        }
    }

    /// Checks a patch that will not be saved.
    pub(crate) fn validate_record(
        &self,
        record: &RevisionedSession,
        expected: &MetadataRevision,
        has_managed_worktree: impl FnOnce() -> bool,
        branch_store: &crate::branch_documents_store::Store,
    ) -> Result<(), AgentPatchError> {
        if &record.revision != expected {
            return Err(AgentPatchError::Conflict);
        }
        require_live(&record.metadata)
            .map_err(|error| map_error(SessionTransactionError::Io(error)))?;
        if self.touches_worktree_binding() && has_managed_worktree() {
            return Err(AgentPatchError::Conflict);
        }
        self.validate_current(&record.metadata, false, Some(branch_store))
            .map(|_| ())
            .map_err(|error| map_error(SessionTransactionError::Io(error)))
    }

    /// Resolves and applies in one step, for tests of the rules.
    #[cfg(test)]
    pub(crate) fn apply(
        &self,
        meta: &mut SessionMetadata,
        branch_store: Option<&crate::branch_documents_store::Store>,
    ) -> Result<(), AgentPatchError> {
        let paths = self
            .resolve_paths(meta, branch_store)
            .map_err(|error| map_error(SessionTransactionError::Io(error)))?;
        self.commit(meta, &paths);
        Ok(())
    }

    /// Applies a resolved patch. Reads no files.
    pub(crate) fn commit(&self, meta: &mut SessionMetadata, paths: &ResolvedPaths) {
        if let Some(attention) = &self.attention_state {
            meta.observed_status = attention.observed_status.clone();
            meta.needs_user_input = attention.needs_user_input;
            meta.detected_question = attention.detected_question.clone();
            meta.suggested_options = attention.suggested_options.clone();
            meta.attention = canonical_attention(attention.observed_status.as_deref());
            let cleared = attention.observed_status.is_none();
            meta.provenance.attention_source =
                Some(if cleared { "unknown" } else { "agent" }.into());
            meta.provenance.attention_confidence = Some(if cleared { 0.0 } else { 1.0 });
            meta.provenance.attention_origin = Some("direct_agent".into());
        }
        if let Some(agent) = &self.agent_metadata {
            if !matches!(agent.worktree_path, FieldUpdate::Omitted) {
                meta.worktree_binding.clone_from(&paths.binding);
            }
            let fresh_failure = agent.work_fields.as_ref().is_some_and(|work| {
                let repeated = matches!(&agent.summary, FieldUpdate::Set(text)
                    if text.starts_with("Tried/failed: "));
                let changed =
                    |new: &Option<String>, old: &Option<String>| new.is_some() && new != old;
                repeated
                    || changed(&work.failed_command, &meta.failed_command)
                    || changed(&work.failed_test, &meta.failed_test)
                    || (work.work_phase == "debugging"
                        && changed(&work.blocker_description, &meta.blocker_description))
            });
            if let Some(work) = &agent.work_fields {
                meta.task = work.task.clone();
                meta.next_action = work.next_action.clone();
                meta.work_phase = work.work_phase.clone();
                meta.blocker_description = work.blocker_description.clone();
                meta.failed_command = work.failed_command.clone();
                meta.failed_test = work.failed_test.clone();
                meta.metadata_source = "agent".into();
                meta.metadata_confidence = 1.0;
            }
            match &agent.summary {
                FieldUpdate::Omitted => {}
                FieldUpdate::Clear => {
                    meta.clear_current_summary();
                    meta.provenance.handover_checkpoint = None;
                }
                FieldUpdate::Set(value) => {
                    meta.replace_current_summary(value, "agent", 1.0, &iso_now());
                    let boundary = agent.checkpoint_boundary.is_some()
                        || agent.work_fields.as_ref().is_some_and(|work| {
                            work.failed_test.is_some()
                                || work.failed_command.is_some()
                                || work.work_phase == "review"
                        });
                    let observed = self.observed_head.as_ref().filter(|(root, _, _)| {
                        meta.worktree_binding.is_none()
                            && Path::new(&meta.cwd) == root.as_path()
                            && Path::new(&meta.workspace) == root.as_path()
                    });
                    if let Some(checkpoint) = meta.capture_checkpoint(boundary) {
                        checkpoint.reported_boundary = agent.checkpoint_boundary;
                        if let Some((_, oid, paths)) = observed {
                            checkpoint.head_oid = Some(oid.clone());
                            checkpoint.changed_paths.clone_from(paths);
                        }
                    }
                }
            }
            if fresh_failure && agent.checkpoint_boundary.is_none() {
                if let Some(report) = agent
                    .work_fields
                    .as_ref()
                    .and_then(|work| work.failure_report(&agent.summary))
                {
                    meta.remember_failure(report);
                }
            }
            match &agent.plan_path {
                FieldUpdate::Omitted => {}
                FieldUpdate::Clear => meta.plan_path = None,
                FieldUpdate::Set(_) => {
                    if !meta
                        .plan_path
                        .as_ref()
                        .is_some_and(|reference| reference.source == PlanSource::UserSelected)
                    {
                        meta.plan_path.clone_from(&paths.plan);
                    }
                }
            }
        }
        meta.last_activity = iso_now();
    }
}

impl ResolvedPaths {
    pub(crate) fn sets_plan(&self) -> bool {
        self.plan.is_some()
    }

    /// Adds a reported plan to its branch's documents. The patch is saved by
    /// now, so its acknowledgement must reach the caller even if this fails;
    /// discovery can retry it.
    pub(crate) fn publish_plan(&self, id: &str, documents: &crate::branch_documents_store::Store) {
        let Some(reference) = &self.plan else {
            return;
        };
        if let Err(error) = crate::branch_documents::publish(documents, reference) {
            tracing::warn!(session_id = id, %error, "Accepted metadata patch could not publish its branch document");
        }
    }
}

#[derive(Debug)]
pub(crate) enum AgentPatchError {
    Conflict,
    BadRequest,
    Unauthorized,
    Io(io::Error),
}

fn map_error(error: SessionTransactionError) -> AgentPatchError {
    match error {
        SessionTransactionError::Conflict => AgentPatchError::Conflict,
        SessionTransactionError::Io(error) => match error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<PatchSemanticError>())
        {
            Some(PatchSemanticError::Conflict) => AgentPatchError::Conflict,
            Some(PatchSemanticError::BadRequest) => AgentPatchError::BadRequest,
            Some(PatchSemanticError::Unauthorized) => AgentPatchError::Unauthorized,
            None => AgentPatchError::Io(error),
        },
    }
}

impl MetadataStore {
    pub(crate) fn validate_agent_patch(
        &self,
        id: &str,
        expected: &MetadataRevision,
        patch: &AgentPatch,
    ) -> Result<MetadataRevision, AgentPatchError> {
        self.with_session_write_lock(id, || {
            let record = self
                .try_read_revisioned_session(id)
                .map_err(AgentPatchError::Io)?
                .ok_or_else(|| {
                    AgentPatchError::Io(io::Error::new(
                        io::ErrorKind::NotFound,
                        "session record missing",
                    ))
                })?;
            let managed = || {
                self.organization
                    .has_active_managed_worktree(id, &record.metadata.created_at)
                    .unwrap_or(true)
            };
            patch.validate_record(&record, expected, managed, &self.branch_documents)?;
            Ok(record.revision)
        })
    }

    pub(crate) fn apply_agent_patch(
        &self,
        id: &str,
        expected: &MetadataRevision,
        patch: &AgentPatch,
    ) -> Result<RevisionedSession, AgentPatchError> {
        let mut resolved = None;
        let updated = self
            .try_update_session_scoped(id, expected, patch.scope(), |meta| {
                if patch.touches_worktree_binding()
                    && self
                        .organization
                        .has_active_managed_worktree(id, &meta.created_at)
                        .unwrap_or(true)
                {
                    return Err(semantic_error(PatchSemanticError::Conflict));
                }
                let paths = patch.resolve_paths(meta, Some(&self.branch_documents))?;
                if patch.touches_worktree_binding()
                    && (self.organization.transfer_blocked(id)
                        || paths.binding.as_ref().is_some_and(|binding| {
                            !self.organization.permits_root(&binding.root, id)
                        })
                        || meta.worktree_binding.as_ref().is_some_and(|binding| {
                            !self.organization.permits_root(&binding.root, id)
                        }))
                {
                    return Err(semantic_error(PatchSemanticError::Conflict));
                }
                patch.commit(meta, &paths);
                resolved = Some(paths);
                Ok(())
            })
            .map_err(map_error)?;
        if let Some(resolved) = resolved {
            resolved.publish_plan(id, &self.branch_documents);
        }
        Ok(updated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_session_metadata;
    use serde_json::json;
    use std::sync::{mpsc, Arc};
    use std::time::Duration;

    fn live_meta(id: &str, workspace: &str) -> SessionMetadata {
        let mut meta = test_session_metadata(id, "test", workspace, "running", "before", "before");
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.connectivity = "online".into();
        meta.terminal_outcome = None;
        meta.final_observed_status_snapshot = None;
        meta.cwd = workspace.into();
        meta
    }

    fn parse(value: serde_json::Value) -> Result<AgentPatchEnvelope, serde_json::Error> {
        serde_json::from_value(value)
    }

    #[test]
    fn task_worktree_report_is_revisioned_canonical_and_preserved_by_legacy_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("main");
        let b = tmp.path().join("feature");
        let repo = git2::Repository::init(&a).unwrap();
        let tree = repo
            .find_tree(repo.index().unwrap().write_tree().unwrap())
            .unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "base", &tree, &[])
            .unwrap();
        repo.worktree("feature", &b, None).unwrap();
        std::fs::create_dir(b.join("src")).unwrap();
        let store = MetadataStore::new(&tmp.path().join("state"));
        let original = live_meta("worktree-report", a.to_str().unwrap());
        store.write_session(&original);
        let before = store
            .try_read_revisioned_session(&original.id)
            .unwrap()
            .unwrap();
        let set = parse(json!({"metadataRevision":"0","patch":{"agentMetadata":{"worktreePath":b.join("src")}}})).expect("worktree patch must be accepted").patch;
        let bound = store
            .apply_agent_patch(&original.id, &before.revision, &set)
            .unwrap();
        let json = serde_json::to_value(&bound.metadata).unwrap();
        assert_eq!(
            Path::new(json["worktreeBinding"]["root"].as_str().unwrap())
                .canonicalize()
                .unwrap(),
            b.canonicalize().unwrap()
        );
        assert_eq!(bound.metadata.cwd, original.cwd);
        assert_eq!(
            bound.metadata.provenance.attention_updated_at,
            before.metadata.provenance.attention_updated_at
        );
        assert!(matches!(
            store.apply_agent_patch(&original.id, &before.revision, &set),
            Err(AgentPatchError::Conflict)
        ));
        store.write_session(&original); // a stale legacy writer must retain the newer binding
        let after = store
            .try_read_revisioned_session(&original.id)
            .unwrap()
            .unwrap();
        let summary = parse(
            json!({"metadataRevision":"0","patch":{"agentMetadata":{"summary":"separate update"}}}),
        )
        .unwrap()
        .patch;
        let after = store
            .apply_agent_patch(&original.id, &after.revision, &summary)
            .unwrap();
        assert_eq!(
            serde_json::to_value(&after.metadata).unwrap()["worktreeBinding"],
            json["worktreeBinding"]
        );
        let unrelated = tempfile::tempdir().unwrap();
        git2::Repository::init(unrelated.path()).unwrap();
        let bad = parse(json!({"metadataRevision":"0","patch":{"agentMetadata":{"worktreePath":unrelated.path(),"summary":"must not land"}}})).unwrap().patch;
        assert!(matches!(
            store.apply_agent_patch(&original.id, &after.revision, &bad),
            Err(AgentPatchError::BadRequest)
        ));
        assert_eq!(
            store
                .try_read_revisioned_session(&original.id)
                .unwrap()
                .unwrap()
                .revision,
            after.revision
        );
        let root = &after.metadata.worktree_binding.as_ref().unwrap().root;
        let org = &store.organization;
        org.reserve_transfer("previous", &original.id, root)
            .unwrap();
        org.finish_transfer(&original.id).unwrap();
        let clear =
            parse(json!({"metadataRevision":"0","patch":{"agentMetadata":{"worktreePath":null}}}))
                .unwrap()
                .patch;
        let cleared = store
            .apply_agent_patch(&original.id, &after.revision, &clear)
            .unwrap();
        store.write_session(&bound.metadata);
        assert!(store
            .read_session(&original.id)
            .unwrap()
            .worktree_binding
            .is_none());
        assert!(serde_json::to_value(&cleared.metadata)
            .unwrap()
            .get("worktreeBinding")
            .is_none_or(|v| v.is_null()));
    }

    fn owned_native_wait(
        store: &MetadataStore,
        id: &str,
    ) -> (SessionMetadata, super::super::SessionWriteToken) {
        let mut meta = live_meta(id, "/tmp");
        meta.observed_status = Some("waiting_for_input".into());
        meta.attention = Some("needs_you".into());
        meta.needs_user_input = Some(true);
        meta.detected_question = Some("Native prompt".into());
        meta.suggested_options = Some(vec!["Continue".into()]);
        meta.provenance.attention_source = Some("agent".into());
        meta.provenance.attention_origin = Some("native_codex".into());
        meta.provenance.attention_confidence = Some(1.0);
        let owner = store.try_write_session_owned(&meta).unwrap().unwrap();
        (meta, owner)
    }

    fn native_clear(mut meta: SessionMetadata) -> SessionMetadata {
        meta.observed_status = Some("working".into());
        meta.attention = Some("working".into());
        meta.needs_user_input = Some(false);
        meta.detected_question = None;
        meta.suggested_options = Some(vec![]);
        meta
    }

    fn attention_patch() -> AgentPatch {
        parse(json!({"metadataRevision":"0","patch":{"attentionState":{
            "observedStatus":"blocked","needsUserInput":true,
            "detectedQuestion":"Agent prompt","suggestedOptions":[]}}}))
        .unwrap()
        .patch
    }

    fn work_patch() -> AgentPatch {
        parse(
            json!({"metadataRevision":"0","patch":{"agentMetadata":{"workFields":{
            "task":"Latest API work","nextAction":"Review patch","workPhase":"implementation",
            "blockerDescription":null,"failedCommand":null,"failedTest":null}}}}),
        )
        .unwrap()
        .patch
    }

    #[test]
    fn native_clear_first_rejects_stale_agent_patch_then_accepts_reread() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(MetadataStore::new(dir.path()));
        let id = "agent-patch-native-clear-first";
        let (native, owner) = owned_native_wait(&store, id);
        let before = store.try_read_revisioned_session(id).unwrap().unwrap();
        let (at_final_check_tx, at_final_check_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let clear_store = Arc::clone(&store);
        let clear = std::thread::spawn(move || {
            clear_store.try_write_session_if_owned_when(&native_clear(native), &owner, || {
                at_final_check_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                true
            })
        });
        at_final_check_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        let (attempt_tx, attempt_rx) = mpsc::channel();
        let writer_store = Arc::clone(&store);
        let patch = attention_patch();
        let writer = std::thread::spawn(move || {
            attempt_tx.send(()).unwrap();
            writer_store.apply_agent_patch(id, &before.revision, &patch)
        });
        attempt_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let lane = store.session_write_lock(id);
        assert!(lane.try_lock().is_err());
        release_tx.send(()).unwrap();
        assert!(clear.join().unwrap().unwrap());
        assert!(matches!(
            writer.join().unwrap(),
            Err(AgentPatchError::Conflict)
        ));

        let after_clear = store.try_read_revisioned_session(id).unwrap().unwrap();
        assert_eq!(
            after_clear.metadata.observed_status.as_deref(),
            Some("working")
        );
        assert_eq!(after_clear.metadata.detected_question, None);
        assert_eq!(
            after_clear.metadata.provenance.attention_origin.as_deref(),
            Some("native_codex")
        );
        let retried = store
            .apply_agent_patch(id, &after_clear.revision, &attention_patch())
            .unwrap();
        assert_eq!(retried.metadata.observed_status.as_deref(), Some("blocked"));
        assert_eq!(
            retried.metadata.detected_question.as_deref(),
            Some("Agent prompt")
        );
        assert_eq!(
            retried.metadata.provenance.attention_origin.as_deref(),
            Some("direct_agent")
        );
    }

    #[test]
    fn attention_patch_first_invalidates_old_native_clear_owner() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "agent-patch-before-native-clear";
        let (native, owner) = owned_native_wait(&store, id);
        let before = store.try_read_revisioned_session(id).unwrap().unwrap();
        let patched = store
            .apply_agent_patch(id, &before.revision, &attention_patch())
            .unwrap();
        assert!(!store
            .try_write_session_if_owned(&native_clear(native), &owner)
            .unwrap());
        let current = store.try_read_revisioned_session(id).unwrap().unwrap();
        assert_eq!(current.revision, patched.revision);
        assert_eq!(current.metadata.observed_status.as_deref(), Some("blocked"));
        assert_eq!(
            current.metadata.detected_question.as_deref(),
            Some("Agent prompt")
        );
        assert_eq!(
            current.metadata.provenance.attention_origin.as_deref(),
            Some("direct_agent")
        );
    }

    #[test]
    fn work_patch_first_keeps_native_clear_owner_and_latest_work() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "agent-work-before-native-clear";
        let (native, owner) = owned_native_wait(&store, id);
        let before = store.try_read_revisioned_session(id).unwrap().unwrap();
        let patched = store
            .apply_agent_patch(id, &before.revision, &work_patch())
            .unwrap();
        assert_eq!(patched.metadata.task, "Latest API work");
        assert!(store
            .try_write_session_if_owned(&native_clear(native), &owner)
            .unwrap());
        let current = store.try_read_revisioned_session(id).unwrap().unwrap();
        assert_eq!(current.metadata.observed_status.as_deref(), Some("working"));
        assert_eq!(current.metadata.detected_question, None);
        assert_eq!(current.metadata.task, "Latest API work");
        assert_eq!(
            current.metadata.next_action.as_deref(),
            Some("Review patch")
        );
        assert_eq!(current.metadata.metadata_source, "agent");
        assert_eq!(
            current.metadata.provenance.attention_origin.as_deref(),
            Some("native_codex")
        );
    }

    #[test]
    fn attention_requires_all_fields_and_rejects_protected_fields() {
        let base = json!({"metadataRevision":"1","patch":{"attentionState":{
            "observedStatus":"waiting_for_input","needsUserInput":true,
            "detectedQuestion":null,"suggestedOptions":[]}}});
        assert!(parse(base.clone()).is_ok());
        let mut missing = base.clone();
        missing["patch"]["attentionState"]
            .as_object_mut()
            .unwrap()
            .remove("detectedQuestion");
        assert!(parse(missing).is_err());
        let mut protected = base;
        protected["patch"]["attentionState"]["attentionSource"] = json!("user");
        assert!(parse(protected).is_err());
    }

    #[test]
    fn prompt_tuple_rules_cover_each_status() {
        for status in ["blocked", "failed", "capped", "waiting_for_input"] {
            let tuple = AttentionState {
                observed_status: Some(status.into()),
                needs_user_input: Some(true),
                detected_question: None,
                suggested_options: Some(vec![]),
            };
            assert!(tuple.validate().is_ok(), "{status}");
        }
        for status in ["working", "idle", "stale", "done"] {
            let tuple = AttentionState {
                observed_status: Some(status.into()),
                needs_user_input: Some(true),
                detected_question: None,
                suggested_options: Some(vec![]),
            };
            assert!(tuple.validate().is_err(), "{status}");
        }
        let tuple = AttentionState {
            observed_status: None,
            needs_user_input: Some(false),
            detected_question: Some("still here".into()),
            suggested_options: None,
        };
        assert!(tuple.validate().is_err());
        let waiting_without_input = AttentionState {
            observed_status: Some("waiting_for_input".into()),
            needs_user_input: Some(false),
            detected_question: None,
            suggested_options: None,
        };
        assert!(waiting_without_input.validate().is_err());
        let options_without_question = AttentionState {
            observed_status: Some("blocked".into()),
            needs_user_input: Some(true),
            detected_question: None,
            suggested_options: Some(vec!["Continue".into()]),
        };
        assert!(options_without_question.validate().is_err());
        let whitespace_question = AttentionState {
            observed_status: Some("blocked".into()),
            needs_user_input: Some(true),
            detected_question: Some("  ".into()),
            suggested_options: None,
        };
        assert!(whitespace_question.validate().is_err());
        let clear = AttentionState {
            observed_status: None,
            needs_user_input: Some(false),
            detected_question: None,
            suggested_options: Some(vec![]),
        };
        assert!(clear.validate().is_ok());
    }

    #[test]
    fn agent_groups_reject_empty_partial_and_whitespace() {
        assert!(parse(json!({"metadataRevision":"0","patch":{}})).is_err());
        assert!(parse(json!({"metadataRevision":"0","patch":{"agentMetadata":null}})).is_err());
        assert!(parse(json!({"metadataRevision":"0","patch":{"attentionState":null}})).is_err());
        assert!(parse(json!({"metadataRevision":"0","patch":{"agentMetadata":{}}})).is_err());
        assert!(parse(json!({"metadataRevision":"0","patch":{"agentMetadata":{"workFields":null,"summary":"x"}}})).is_err());
        assert!(parse(
            json!({"metadataRevision":"0","patch":{"agentMetadata":{"workFields":{"task":"x"}}}})
        )
        .is_err());
        assert!(
            parse(json!({"metadataRevision":"0","patch":{"agentMetadata":{"summary":"   "}}}))
                .is_err()
        );
    }

    #[test]
    fn summary_only_keeps_work_and_attention_authority() {
        let mut meta = live_meta("patch-summary", "/tmp");
        meta.metadata_source = "user".into();
        meta.provenance.attention_source = Some("peon".into());
        let patch =
            parse(json!({"metadataRevision":"0","patch":{"agentMetadata":{"summary":"Done"}}}))
                .unwrap()
                .patch;
        assert_eq!(patch.scope().attention, false);
        assert_eq!(patch.scope().work, false);
        patch.apply(&mut meta, None).unwrap();
        assert_eq!(meta.summary.as_deref(), Some("Done"));
        assert_eq!(meta.provenance.summary_source.as_deref(), Some("agent"));
        assert_eq!(meta.metadata_source, "user");
        assert_eq!(meta.provenance.attention_source.as_deref(), Some("peon"));
    }

    #[test]
    fn reported_boundary_requires_safe_summary_and_preserves_explicit_evidence() {
        let report =
            |fields| parse(json!({"metadataRevision": "0", "patch": {"agentMetadata": fields}}));
        for invalid in [
            json!({"checkpointBoundary": "commit", "summary": null}),
            json!({"checkpointBoundary": "commit", "summary": "PIN=1234"}),
            json!({"checkpointBoundary": "commit", "summary": "src/a-sk-abcdefgh1234.ts"}),
            json!({"checkpointBoundary": "unknown", "summary": "ok"}),
            json!({"checkpointBoundary": null, "summary": "ok"}),
        ] {
            assert!(report(invalid).is_err());
        }
        let mut meta = live_meta("checkpoint", "/tmp");
        let update =
            report(json!({"checkpointBoundary": "testsPassed", "summary": "cargo test"})).unwrap();
        update.patch.apply(&mut meta, None).unwrap();
        let saved = serde_json::to_value(&meta).unwrap();
        assert_eq!(
            saved["handoverCheckpoint"]["reportedBoundary"],
            "testsPassed"
        );
        let note = "Progress: v2 | Decision: x | Tried/failed: y | Verification: z | Next: test";
        report(json!({"summary": note}))
            .unwrap()
            .patch
            .apply(&mut meta, None)
            .unwrap();
        let before = meta.provenance.handover_checkpoint.clone();
        let mut later = report(json!({"checkpointBoundary": "commit", "summary": "done"})).unwrap();
        later.patch.observed_head = Some(("/tmp".into(), "abc".into(), vec!["a.rs".into()]));
        later.patch.apply(&mut meta, None).unwrap();
        assert_eq!(meta.provenance.handover_checkpoint, before);
    }

    #[test]
    fn failure_history_survives_success_restart_and_explicit_notes() {
        let mut meta = live_meta("checkpoint", "/tmp");
        let apply = |meta: &mut SessionMetadata, fields| {
            parse(json!({"metadataRevision": "0", "patch": {"agentMetadata": fields}}))
                .unwrap()
                .patch
                .apply(meta, None)
                .unwrap();
        };
        let mut fields = json!({"workFields": {
            "task": "Refresh", "nextAction": null, "workPhase": "debugging",
            "blockerDescription": null, "failedCommand": "cargo test", "failedTest": "src/a.rs"
        }});
        apply(&mut meta, fields.clone());
        let history = |m: &SessionMetadata| {
            serde_json::to_value(m).unwrap()["handoverCheckpoint"]["failures"].clone()
        };
        assert_eq!(
            history(&meta)[0],
            "cargo test | src/a.rs | Failure reported without a summary"
        );
        fields["workFields"]["failedCommand"] = json!("deploy --token private");
        fields["summary"] = json!("Timeout failed");
        apply(&mut meta, fields.clone());
        apply(&mut meta, fields.clone());
        meta.blocker_description = Some("Missing SDK".into());
        let before = history(&meta);
        fields["summary"] = json!("SDK installed");
        apply(&mut meta, fields.clone());
        assert_eq!(history(&meta), before);
        fields["workFields"]["nextAction"] = json!("Review");
        fields.as_object_mut().unwrap().remove("summary");
        apply(&mut meta, fields.clone());
        fields["summary"] = json!("Progress update");
        apply(&mut meta, fields.clone());
        assert_eq!(history(&meta), before);
        fields["summary"] = json!("Tried/failed: Bearer\u{a0}private");
        apply(&mut meta, fields.clone());
        assert_eq!(history(&meta), before);
        fields["summary"] = json!("Tried/failed: TOKEN=private");
        apply(&mut meta, fields.clone());
        assert_eq!(history(&meta).as_array().unwrap().len(), 2);
        apply(
            &mut meta,
            json!({"checkpointBoundary":"testsPassed","summary":"passed"}),
        );
        let note = "Progress: v2 | Decision: x | Tried/failed: y | Verification: z | Next: test";
        apply(&mut meta, json!({"summary":note}));
        fields["workFields"]["failedCommand"] = json!(null);
        fields["workFields"]["failedTest"] = json!(null);
        fields["workFields"]["blockerDescription"] = json!("stale version");
        for text in ["Cancellation raced", "Retry reused stale state"] {
            fields["workFields"]["blockerDescription"] = json!(text);
            fields["summary"] = json!(text);
            apply(&mut meta, fields.clone());
        }
        let mut meta: SessionMetadata =
            serde_json::from_value(serde_json::to_value(meta).unwrap()).unwrap();
        assert_eq!(
            history(&meta),
            json!([
                "Retry reused stale state",
                "Cancellation raced",
                "src/a.rs | Timeout failed"
            ])
        );
        assert_eq!(
            meta.provenance.handover_checkpoint.as_ref().unwrap().text,
            note
        );
        apply(&mut meta, json!({"summary":null}));
        assert!(meta.provenance.handover_checkpoint.is_none());
    }

    #[test]
    fn checkpoint_tracks_fresh_boundaries_and_protects_structured_notes() {
        let mut meta = live_meta("checkpoint", "/tmp");
        let write = |meta: &mut SessionMetadata, summary: &str| {
            let patch = parse(json!({
                "metadataRevision": "0",
                "patch": {"agentMetadata": {"summary": summary, "workFields": {
                    "task": "Refresh", "nextAction": null, "workPhase": "debugging",
                    "blockerDescription": null, "failedCommand": "cargo test", "failedTest": null
                }}}
            }))
            .unwrap();
            patch.patch.apply(meta, None).unwrap();
        };
        for unsafe_text in [
            "API_KEY=private",
            "https://user:private@example.test",
            "deploy --token synthetic",
            "deploy --api-key synthetic",
            "deploy --secret synthetic",
            "Bearer synthetic",
            "TOKEN=private",
            "PIN=1234",
            "PIN: 1234",
            "deploy --pin 1234",
            "Authorization=private",
        ] {
            write(&mut meta, unsafe_text);
            assert!(meta.provenance.handover_checkpoint.is_none());
        }
        write(&mut meta, "Older reply replaced version 2");
        let saved = serde_json::to_value(&meta).unwrap();
        assert_eq!(saved["handoverCheckpoint"]["kind"], "automatic");
        assert_eq!(saved["handoverCheckpoint"]["text"], meta.summary.unwrap());
        let mut meta: SessionMetadata = serde_json::from_value(saved).unwrap();
        let note = "Progress: v2 | Decision: x | Tried/failed: y | Verification: z | Next: test";
        write(&mut meta, note);
        write(&mut meta, "New observation");
        assert_eq!(meta.summary.as_deref(), Some("New observation"));
        let checkpoint = meta.provenance.handover_checkpoint.unwrap();
        assert_eq!(checkpoint.text, note);
    }

    #[test]
    fn explicit_null_summary_clears_content_and_all_provenance() {
        let mut meta = live_meta("agent-patch-summary-clear", "/tmp");
        meta.summary = Some("prior".into());
        meta.provenance.summary_source = Some("agent".into());
        meta.provenance.summary_confidence = Some(1.0);
        meta.provenance.summary_observed_at = Some("2026-01-01T00:00:00Z".into());
        meta.checkpoint_summary(true);
        assert!(meta.provenance.handover_checkpoint.is_some());
        let patch =
            parse(json!({"metadataRevision":"0","patch":{"agentMetadata":{"summary":null}}}))
                .unwrap()
                .patch;
        patch.apply(&mut meta, None).unwrap();
        assert_eq!(meta.summary, None);
        assert_eq!(meta.provenance.summary_source, None);
        assert_eq!(meta.provenance.summary_confidence, None);
        assert_eq!(meta.provenance.summary_observed_at, None);
        assert!(meta.provenance.handover_checkpoint.is_none());
    }

    #[test]
    fn identical_attention_write_advances_revision_and_clear_relinquishes_source() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "agent-patch-identical";
        store.write_session(&live_meta(id, "/tmp"));
        let first = store.try_read_revisioned_session(id).unwrap().unwrap();
        let set = parse(json!({"metadataRevision":"0","patch":{"attentionState":{
            "observedStatus":"working","needsUserInput":false,"detectedQuestion":null,"suggestedOptions":[]}}})).unwrap().patch;
        let second = store.apply_agent_patch(id, &first.revision, &set).unwrap();
        let third = store.apply_agent_patch(id, &second.revision, &set).unwrap();
        assert_ne!(third.revision, second.revision);
        assert_eq!(
            third.metadata.provenance.attention_source.as_deref(),
            Some("agent")
        );
        let clear = parse(json!({"metadataRevision":"0","patch":{"attentionState":{
            "observedStatus":null,"needsUserInput":false,"detectedQuestion":null,"suggestedOptions":[]}}})).unwrap().patch;
        let fourth = store
            .apply_agent_patch(id, &third.revision, &clear)
            .unwrap();
        assert_eq!(fourth.metadata.attention, None);
        assert_eq!(
            fourth.metadata.provenance.attention_source.as_deref(),
            Some("unknown")
        );
        assert!(source_priority::can_overwrite("peon", "unknown", Some(0)));
    }

    #[test]
    fn user_selected_plan_conflicts_without_applying_summary() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "agent-patch-user-plan";
        let mut meta = live_meta(id, "/tmp");
        meta.plan_path = Some(PlanReference {
            worktree_root: None,
            relative_path: "specs/user.md".into(),
            source: PlanSource::UserSelected,
        });
        store.write_session(&meta);
        let first = store.try_read_revisioned_session(id).unwrap().unwrap();
        let patch = parse(json!({"metadataRevision":"0","patch":{"agentMetadata":{"summary":"new", "planPath":null}}})).unwrap().patch;
        assert!(matches!(
            store.apply_agent_patch(id, &first.revision, &patch),
            Err(AgentPatchError::Conflict)
        ));
        let after = store.try_read_revisioned_session(id).unwrap().unwrap();
        assert_eq!(after.revision, first.revision);
        assert_eq!(after.metadata.summary, first.metadata.summary);
        assert_eq!(
            after.metadata.plan_path.as_ref().unwrap().source,
            PlanSource::UserSelected
        );
    }

    #[test]
    fn user_owned_attention_conflicts_with_combined_patch_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "agent-patch-user-attention";
        let mut meta = live_meta(id, "/tmp");
        meta.provenance.attention_source = Some("user".into());
        store.write_session(&meta);
        let before = store.try_read_revisioned_session(id).unwrap().unwrap();
        let patch = parse(json!({"metadataRevision":"0","patch":{
            "attentionState":{"observedStatus":"working","needsUserInput":false,"detectedQuestion":null,"suggestedOptions":[]},
            "agentMetadata":{"summary":"must not land"}}})).unwrap().patch;
        assert!(matches!(
            store.apply_agent_patch(id, &before.revision, &patch),
            Err(AgentPatchError::Conflict)
        ));
        let after = store.try_read_revisioned_session(id).unwrap().unwrap();
        assert_eq!(after.revision, before.revision);
        assert_eq!(after.metadata.summary, before.metadata.summary);
        assert_eq!(
            after.metadata.provenance.attention_source.as_deref(),
            Some("user")
        );
    }

    #[test]
    fn summary_only_write_preserves_scope_timestamps() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "agent-patch-summary-scope";
        let mut meta = live_meta(id, "/tmp");
        meta.provenance.attention_updated_at = Some("2026-01-01T00:00:00Z".into());
        meta.provenance.work_metadata_updated_at = Some("2026-01-02T00:00:00Z".into());
        store.write_session(&meta);
        let before = store.try_read_revisioned_session(id).unwrap().unwrap();
        let patch =
            parse(json!({"metadataRevision":"0","patch":{"agentMetadata":{"summary":"Done"}}}))
                .unwrap()
                .patch;
        let after = store
            .apply_agent_patch(id, &before.revision, &patch)
            .unwrap();
        assert_ne!(after.revision, before.revision);
        assert_eq!(
            after.metadata.provenance.attention_updated_at,
            before.metadata.provenance.attention_updated_at
        );
        assert_eq!(
            after.metadata.provenance.work_metadata_updated_at,
            before.metadata.provenance.work_metadata_updated_at
        );
    }

    #[test]
    fn complete_work_snapshot_updates_work_only() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let id = "agent-patch-work-snapshot";
        let mut meta = live_meta(id, "/tmp");
        meta.provenance.attention_source = Some("peon".into());
        meta.provenance.attention_updated_at = Some("2026-01-01T00:00:00Z".into());
        store.write_session(&meta);
        let before = store.try_read_revisioned_session(id).unwrap().unwrap();
        let patch = parse(
            json!({"metadataRevision":"0","patch":{"agentMetadata":{"workFields":{
            "task":"Implement API","nextAction":"Run tests","workPhase":"implementation",
            "blockerDescription":null,"failedCommand":null,"failedTest":null}}}}),
        )
        .unwrap()
        .patch;
        let after = store
            .apply_agent_patch(id, &before.revision, &patch)
            .unwrap();
        assert_eq!(after.metadata.task, "Implement API");
        assert_eq!(after.metadata.next_action.as_deref(), Some("Run tests"));
        assert_eq!(after.metadata.metadata_source, "agent");
        assert_eq!(
            after.metadata.provenance.attention_source.as_deref(),
            Some("peon")
        );
        assert_eq!(
            after.metadata.provenance.attention_updated_at,
            before.metadata.provenance.attention_updated_at
        );
        assert_ne!(
            after.metadata.provenance.work_metadata_updated_at,
            before.metadata.provenance.work_metadata_updated_at
        );
    }

    #[test]
    fn filesystem_permission_error_remains_server_error() {
        let error = SessionTransactionError::Io(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "disk denied",
        ));
        assert!(matches!(map_error(error), AgentPatchError::Io(_)));
    }

    async fn isolated_agent_patch_home(test: &str) -> Option<std::path::PathBuf> {
        let exact = format!("metadata::agent_patch::tests::{test}");
        crate::test_support::isolated_git_fixture::home(
            &exact,
            "orkworks-agent-patch-",
            "agent_patch.rs",
        )
        .await
    }

    #[tokio::test]
    async fn plan_path_resolves_inside_session_repository_with_sidecar_source() {
        let Some(home) = isolated_agent_patch_home(
            "plan_path_resolves_inside_session_repository_with_sidecar_source",
        )
        .await
        else {
            return;
        };
        let root = home.join("workspace/repo");
        std::fs::create_dir_all(root.join("specs")).unwrap();
        git2::Repository::init(&root).unwrap();
        std::fs::write(root.join("specs/plan.md"), "# Plan\n").unwrap();
        std::fs::write(home.join("outside-shell.md"), "# Outside\n").unwrap();
        let store = MetadataStore::new(&root.join("metadata"));
        let id = "agent-patch-plan-path";
        store.write_session(&live_meta(id, &root.display().to_string()));
        let before = store.try_read_revisioned_session(id).unwrap().unwrap();
        let patch = parse(
            json!({"metadataRevision":"0","patch":{"agentMetadata":{"planPath":"specs/plan.md"}}}),
        )
        .unwrap()
        .patch;
        let after = store
            .apply_agent_patch(id, &before.revision, &patch)
            .unwrap();
        let plan = after.metadata.plan_path.unwrap();
        assert_eq!(Path::new(&plan.relative_path), Path::new("specs/plan.md"));
        assert_eq!(plan.source, PlanSource::AgentReported);
        assert_eq!(
            plan.worktree_root.as_deref(),
            root.canonicalize().unwrap().to_str()
        );

        for rejected in ["~/outside-shell.md", "~/workspace/repo/specs/plan.md"] {
            assert!(
                parse(json!({
                    "metadataRevision": "0",
                    "patch": {"agentMetadata": {"planPath": rejected}}
                }))
                .is_err(),
                "{rejected}"
            );
        }
        let escaped = parse(json!({
            "metadataRevision": "0",
            "patch": {"agentMetadata": {"planPath": "../../outside-shell.md"}}
        }))
        .unwrap()
        .patch;
        assert!(matches!(
            store.apply_agent_patch(id, &after.revision, &escaped),
            Err(AgentPatchError::BadRequest)
        ));
        assert_eq!(
            store
                .try_read_revisioned_session(id)
                .unwrap()
                .unwrap()
                .metadata
                .plan_path,
            Some(plan)
        );
    }

    #[tokio::test]
    async fn branch_document_publication_failure_does_not_reject_an_already_committed_patch() {
        let Some(home) = isolated_agent_patch_home(
            "branch_document_publication_failure_does_not_reject_an_already_committed_patch",
        )
        .await
        else {
            return;
        };
        let dir = tempfile::tempdir_in(&home).unwrap();
        git2::Repository::init(dir.path()).unwrap();
        std::fs::create_dir(dir.path().join("specs")).unwrap();
        std::fs::write(dir.path().join("specs/plan.md"), "# Plan\n").unwrap();
        let store = MetadataStore::new(&dir.path().join("metadata"));
        let id = "publication-failure";
        store.write_session(&live_meta(id, dir.path().to_str().unwrap()));
        let doc = crate::branch_documents::document(
            dir.path(),
            "specs/plan.md",
            PlanSource::AgentReported,
            false,
        )
        .unwrap();
        store
            .branch_documents
            .report(&crate::branch_documents::identity(dir.path()).unwrap(), doc)
            .unwrap();
        let record = std::fs::read_dir(store.root_path().join("branch-documents"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        std::fs::write(&record, "{").unwrap();
        let before = store.try_read_revisioned_session(id).unwrap().unwrap();
        let patch = parse(json!({"metadataRevision":"0","patch":{
            "agentMetadata":{"planPath":"specs/plan.md"},
            "attentionState":{"observedStatus":"working","needsUserInput":false,"detectedQuestion":null,"suggestedOptions":[]}
        }})).unwrap().patch;
        let accepted = store
            .apply_agent_patch(id, &before.revision, &patch)
            .expect("committed patch must be acknowledged so live bookkeeping proceeds");
        assert_ne!(accepted.revision, before.revision);
        assert_eq!(
            accepted.metadata.observed_status.as_deref(),
            Some("working")
        );
        assert!(accepted.metadata.plan_path.is_some());
        assert_eq!(std::fs::read_to_string(record).unwrap(), "{");
    }

    #[tokio::test]
    async fn branch_document_report_for_other_slot_preserves_a_legacy_user_pin() {
        let Some(home) = isolated_agent_patch_home(
            "branch_document_report_for_other_slot_preserves_a_legacy_user_pin",
        )
        .await
        else {
            return;
        };
        let dir = tempfile::tempdir_in(&home).unwrap();
        git2::Repository::init(dir.path()).unwrap();
        std::fs::create_dir_all(dir.path().join("specs")).unwrap();
        std::fs::create_dir_all(dir.path().join("docs/superpowers/plans")).unwrap();
        std::fs::write(dir.path().join("specs/design.md"), "# Design\n").unwrap();
        std::fs::write(
            dir.path().join("docs/superpowers/plans/implementation.md"),
            "# Implementation\n",
        )
        .unwrap();
        let store = MetadataStore::new(&dir.path().join("metadata"));
        let mut meta = live_meta("independent-slot", dir.path().to_str().unwrap());
        let pin = crate::branch_documents::document(
            dir.path(),
            "specs/design.md",
            PlanSource::UserSelected,
            true,
        )
        .unwrap();
        meta.plan_path = Some(pin.reference.clone());
        store.write_session(&meta);
        let identity = crate::branch_documents::identity(dir.path()).unwrap();
        store.branch_documents.report(&identity, pin).unwrap();
        let before = store
            .try_read_revisioned_session(&meta.id)
            .unwrap()
            .unwrap();
        let patch = parse(json!({"metadataRevision":"0","patch":{"agentMetadata":{"planPath":"docs/superpowers/plans/implementation.md"}}})).unwrap().patch;
        let after = store
            .apply_agent_patch(&meta.id, &before.revision, &patch)
            .unwrap();
        assert_eq!(after.metadata.plan_path, meta.plan_path);
        let documents = store.branch_documents.load(&identity).unwrap();
        assert_eq!(documents.len(), 2);
        assert!(documents
            .iter()
            .any(|doc| doc.kind == crate::branch_documents::DocumentKind::Implementation));
    }

    #[tokio::test]
    async fn branch_document_reports_follow_current_pins_after_reset_or_branch_switch() {
        let Some(home) = isolated_agent_patch_home(
            "branch_document_reports_follow_current_pins_after_reset_or_branch_switch",
        )
        .await
        else {
            return;
        };
        for switch_branch in [false, true] {
            let dir = tempfile::tempdir_in(&home).unwrap();
            let repo = git2::Repository::init(dir.path()).unwrap();
            std::fs::create_dir(dir.path().join("specs")).unwrap();
            std::fs::write(dir.path().join("specs/design.md"), "# Old pin\n").unwrap();
            std::fs::write(dir.path().join("specs/new.md"), "# Current report\n").unwrap();
            let store = MetadataStore::new(&dir.path().join("metadata"));
            let mut meta = live_meta("current-pin", dir.path().to_str().unwrap());
            let pin = crate::branch_documents::document(
                dir.path(),
                "specs/design.md",
                PlanSource::UserSelected,
                true,
            )
            .unwrap();
            meta.plan_path = Some(pin.reference.clone());
            store.write_session(&meta);
            let identity = crate::branch_documents::identity(dir.path()).unwrap();
            store.branch_documents.report(&identity, pin).unwrap();
            if switch_branch {
                repo.set_head("refs/heads/next").unwrap();
            } else {
                store
                    .branch_documents
                    .use_latest(
                        &identity,
                        crate::branch_documents::DocumentKind::Design,
                        None,
                    )
                    .unwrap();
            }
            let before = store
                .try_read_revisioned_session(&meta.id)
                .unwrap()
                .unwrap();
            let patch = parse(json!({"metadataRevision":"0","patch":{
                "agentMetadata":{"planPath":"specs/new.md"},
                "attentionState":{"observedStatus":"working","needsUserInput":false,"detectedQuestion":null,"suggestedOptions":[]}
            }})).unwrap().patch;
            let accepted = store
                .apply_agent_patch(&meta.id, &before.revision, &patch)
                .unwrap();
            assert_eq!(
                accepted.metadata.observed_status.as_deref(),
                Some("working")
            );
            assert_eq!(
                accepted.metadata.plan_path, meta.plan_path,
                "legacy compatibility selection stays session-local"
            );
            let documents = store
                .branch_documents
                .load(&crate::branch_documents::identity(dir.path()).unwrap())
                .unwrap();
            assert_eq!(
                Path::new(&documents[0].reference.relative_path),
                Path::new("specs/new.md")
            );
            assert!(!documents[0].pinned);
        }
    }
}
