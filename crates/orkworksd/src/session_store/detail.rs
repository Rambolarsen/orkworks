//! Recorded historical session facts and bounded selected-detail availability.
//!
//! Historical facts come solely from canonical persisted metadata and must
//! never be overwritten or backfilled from current Git or filesystem state.
//! Current availability checks run only on selected-detail open (never during
//! list queries).

use crate::codex_session_store::{self, SavedSessionProbe};
use crate::harness::registry::HarnessCatalog;
use crate::harness::{ResumeState, ResumeStrategy};
use crate::metadata::{PlanReference, SessionMetadata};
use crate::resume_diagnostics::{evaluate_strategy, valid_native_session_id, ResumeContext};
use crate::session_archive::{is_valid_session_id, OrganizationStore};
use crate::session_location::canonical_git_path;
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResourceAvailability {
    Available,
    Missing,
    Unavailable,
    Unsupported,
    NotChecked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecordedFacts {
    pub(crate) repository: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) worktree_root: Option<String>,
    pub(crate) harness: String,
    pub(crate) model: String,
    pub(crate) summary: Option<String>,
    pub(crate) outcome: Option<String>,
    pub(crate) created_at: String,
    pub(crate) last_activity_at: String,
    pub(crate) native_id: Option<String>,
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value.filter(|s| !s.is_empty()).map(str::to_owned)
}

impl RecordedFacts {
    pub(crate) fn from_metadata(meta: &SessionMetadata) -> Self {
        let worktree_root = meta
            .worktree_binding
            .as_ref()
            .and_then(|binding| non_empty(Some(binding.root.as_str())))
            .or_else(|| non_empty(Some(meta.cwd.as_str())));
        let outcome = non_empty(meta.terminal_outcome.as_deref()).or_else(|| {
            matches!(meta.status.as_str(), "ended" | "killed" | "error")
                .then(|| meta.status.clone())
        });
        let native_id = non_empty(
            meta.resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
        );
        Self {
            repository: non_empty(meta.repo_root.as_deref()),
            branch: non_empty(meta.branch.as_deref()),
            worktree_root,
            harness: meta.harness.clone(),
            model: meta.model.clone(),
            summary: meta.summary.clone(),
            outcome,
            created_at: meta.created_at.clone(),
            last_activity_at: meta.last_activity.clone(),
            native_id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DetailAvailability {
    pub(crate) worktree: ResourceAvailability,
    pub(crate) plan: ResourceAvailability,
    pub(crate) replay: ResourceAvailability,
    pub(crate) native_resume: ResourceAvailability,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) current_branch: Option<String>,
}

impl DetailAvailability {
    pub(crate) fn not_checked() -> Self {
        Self {
            worktree: ResourceAvailability::NotChecked,
            plan: ResourceAvailability::NotChecked,
            replay: ResourceAvailability::NotChecked,
            native_resume: ResourceAvailability::NotChecked,
            current_branch: None,
        }
    }
}

pub(crate) struct DetailAvailabilityInput {
    pub(crate) metadata: SessionMetadata,
    pub(crate) organization_state: String,
    pub(crate) metadata_root: PathBuf,
    pub(crate) workspace_root: PathBuf,
    pub(crate) managed_worktree_removed: Option<bool>,
}

pub(crate) trait DetailAvailabilityResolver: Send + Sync {
    fn resolve(&self, input: &DetailAvailabilityInput) -> DetailAvailability;
}

pub(crate) struct LocalDetailAvailabilityResolver {
    harnesses: HarnessCatalog,
    organization: Option<Arc<OrganizationStore>>,
    codex_probe: Arc<dyn Fn(&str) -> SavedSessionProbe + Send + Sync>,
}

impl LocalDetailAvailabilityResolver {
    pub(crate) fn new(
        harnesses: HarnessCatalog,
        organization: Option<Arc<OrganizationStore>>,
    ) -> Self {
        Self {
            harnesses,
            organization,
            codex_probe: Arc::new(codex_session_store::probe_saved_session),
        }
    }

    pub(crate) fn with_codex_probe(
        harnesses: HarnessCatalog,
        organization: Option<Arc<OrganizationStore>>,
        codex_probe: Arc<dyn Fn(&str) -> SavedSessionProbe + Send + Sync>,
    ) -> Self {
        Self {
            harnesses,
            organization,
            codex_probe,
        }
    }

    fn check_worktree(
        &self,
        input: &DetailAvailabilityInput,
    ) -> (ResourceAvailability, Option<String>) {
        let meta = &input.metadata;
        match input.managed_worktree_removed {
            Some(true) => return (ResourceAvailability::Missing, None),
            Some(false) => {}
            None => {
                if let Some(organization) = self.organization.as_ref() {
                    match organization.removed_managed_worktree(&meta.id, &meta.created_at) {
                        Ok(Some(_)) => return (ResourceAvailability::Missing, None),
                        Ok(None) => {}
                        Err(_) => return (ResourceAvailability::Unavailable, None),
                    }
                }
            }
        }

        if let Some(binding) = meta.worktree_binding.as_ref() {
            return match binding.validate_with_identity() {
                Ok((_, identity)) => (
                    ResourceAvailability::Available,
                    identity.map(|id| shorthand_branch(&id.branch)),
                ),
                Err(_) => match std::fs::metadata(&binding.root) {
                    Err(err) if err.kind() == ErrorKind::NotFound => {
                        (ResourceAvailability::Missing, None)
                    }
                    _ => (ResourceAvailability::Unavailable, None),
                },
            };
        }

        let Some(cwd) = non_empty(Some(meta.cwd.as_str())) else {
            return (ResourceAvailability::Unavailable, None);
        };
        let cwd_path = Path::new(&cwd);
        match std::fs::metadata(cwd_path) {
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return (ResourceAvailability::Missing, None);
            }
            Err(_) => return (ResourceAvailability::Unavailable, None),
            Ok(meta_fs) if !meta_fs.is_dir() => return (ResourceAvailability::Unavailable, None),
            Ok(_) => {}
        }

        let Some(recorded_repo) = non_empty(meta.repo_root.as_deref()) else {
            return (ResourceAvailability::Available, None);
        };
        let Ok(repo) = git2::Repository::discover(cwd_path) else {
            return (ResourceAvailability::Unavailable, None);
        };
        let Some(discovered_root) = repo.workdir().and_then(|p| canonical_git_path(p).ok()) else {
            return (ResourceAvailability::Unavailable, None);
        };
        let Ok(recorded_root) = canonical_git_path(Path::new(&recorded_repo)) else {
            return (ResourceAvailability::Unavailable, None);
        };
        if discovered_root != recorded_root {
            return (ResourceAvailability::Unavailable, None);
        }
        let current_branch = crate::branch_documents::identity_in_repository(&repo)
            .ok()
            .map(|id| shorthand_branch(&id.branch));
        (ResourceAvailability::Available, current_branch)
    }

    fn check_native_resume(&self, input: &DetailAvailabilityInput) -> ResourceAvailability {
        let meta = &input.metadata;
        let Ok(registry) = self.harnesses.read() else {
            return ResourceAvailability::Unavailable;
        };
        let Some(harness) = registry.get(&meta.harness).cloned() else {
            return ResourceAvailability::Unsupported;
        };
        drop(registry);

        let (supports_exact, _, _) = harness.resume_flags();
        if !supports_exact {
            return ResourceAvailability::Unsupported;
        }
        if input.organization_state != "closed" {
            return ResourceAvailability::Unavailable;
        }
        let Some(resume) = meta.resume.as_ref() else {
            return ResourceAvailability::Missing;
        };
        let Some(raw_id) = resume
            .harness_session_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
        else {
            return ResourceAvailability::Missing;
        };
        let Some(native_id) = valid_native_session_id(Some(raw_id)) else {
            return ResourceAvailability::Unavailable;
        };
        if resume.state != ResumeState::Available {
            return ResourceAvailability::Unavailable;
        }

        let is_codex = harness.definition.id == "codex";
        if is_codex {
            match (self.codex_probe)(native_id) {
                SavedSessionProbe::Found => {
                    let ctx = ResumeContext::for_launch(
                        false,
                        false,
                        Some(&harness),
                        Some(meta.harness.as_str()),
                        Some(resume),
                        Some(true),
                    );
                    if evaluate_strategy(&ctx, &ResumeStrategy::Exact).is_ok() {
                        ResourceAvailability::Available
                    } else {
                        ResourceAvailability::Unavailable
                    }
                }
                SavedSessionProbe::Missing => ResourceAvailability::Missing,
                SavedSessionProbe::Unavailable => ResourceAvailability::Unavailable,
            }
        } else {
            let ctx = ResumeContext::for_launch(
                false,
                false,
                Some(&harness),
                Some(meta.harness.as_str()),
                Some(resume),
                None,
            );
            // Non-Codex harnesses do not yet expose a read-only detail-time native store probe;
            // never claim `available` from a saved native ID alone.
            if evaluate_strategy(&ctx, &ResumeStrategy::Exact).is_ok() {
                ResourceAvailability::NotChecked
            } else {
                ResourceAvailability::Unavailable
            }
        }
    }
}

impl DetailAvailabilityResolver for LocalDetailAvailabilityResolver {
    fn resolve(&self, input: &DetailAvailabilityInput) -> DetailAvailability {
        let (worktree, current_branch) = self.check_worktree(input);
        let plan = check_plan(&input.workspace_root, input.metadata.plan_path.as_ref());
        let replay = check_replay(&input.metadata_root, &input.metadata.id);
        let native_resume = self.check_native_resume(input);
        DetailAvailability {
            worktree,
            plan,
            replay,
            native_resume,
            current_branch,
        }
    }
}

fn shorthand_branch(ref_name: &str) -> String {
    ref_name
        .strip_prefix("refs/heads/")
        .unwrap_or(ref_name)
        .to_owned()
}

fn same_git_repo_family(workspace_root: &Path, anchor: &Path) -> bool {
    let Ok(anchor_canon) = canonical_git_path(anchor) else {
        return false;
    };
    let Ok(anchor_repo) = git2::Repository::discover(&anchor_canon) else {
        return false;
    };
    let Some(anchor_workdir) = anchor_repo
        .workdir()
        .and_then(|p| canonical_git_path(p).ok())
    else {
        return false;
    };
    if anchor_workdir != anchor_canon {
        return false;
    }
    let Ok(ws_repo) = git2::Repository::discover(workspace_root) else {
        return false;
    };
    let Ok(anchor_common) = canonical_git_path(anchor_repo.commondir()) else {
        return false;
    };
    let Ok(ws_common) = canonical_git_path(ws_repo.commondir()) else {
        return false;
    };
    anchor_common == ws_common
}

fn check_plan(workspace_root: &Path, plan_ref: Option<&PlanReference>) -> ResourceAvailability {
    let Some(plan_ref) = plan_ref else {
        return ResourceAvailability::Missing;
    };
    if crate::plan_handoff::resolve_openable_plan_reference(workspace_root, plan_ref).is_ok() {
        return ResourceAvailability::Available;
    }
    if plan_ref.relative_path.chars().any(char::is_control) {
        return ResourceAvailability::Unavailable;
    }
    let relative = Path::new(&plan_ref.relative_path);
    if relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
        || !relative
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
    {
        return ResourceAvailability::Unavailable;
    }
    if let Some(worktree_root) = plan_ref.worktree_root.as_deref() {
        if worktree_root.is_empty()
            || worktree_root.chars().any(char::is_control)
            || !Path::new(worktree_root).is_absolute()
            || !crate::plan_handoff::is_supported_plan_path(relative)
        {
            return ResourceAvailability::Unavailable;
        }
        let anchor = Path::new(worktree_root);
        match std::fs::metadata(anchor) {
            Err(err) if err.kind() == ErrorKind::NotFound => return ResourceAvailability::Missing,
            Err(_) => return ResourceAvailability::Unavailable,
            Ok(meta) if !meta.is_dir() => return ResourceAvailability::Unavailable,
            Ok(_) => {}
        }
        if !same_git_repo_family(workspace_root, anchor) {
            return ResourceAvailability::Unavailable;
        }
        return match std::fs::metadata(anchor.join(relative)) {
            Err(err) if err.kind() == ErrorKind::NotFound => ResourceAvailability::Missing,
            _ => ResourceAvailability::Unavailable,
        };
    }
    match std::fs::metadata(workspace_root) {
        Err(err) if err.kind() == ErrorKind::NotFound => return ResourceAvailability::Missing,
        Err(_) => return ResourceAvailability::Unavailable,
        Ok(meta) if !meta.is_dir() => return ResourceAvailability::Unavailable,
        Ok(_) => {}
    }
    match std::fs::metadata(workspace_root.join(relative)) {
        Err(err) if err.kind() == ErrorKind::NotFound => ResourceAvailability::Missing,
        _ => ResourceAvailability::Unavailable,
    }
}

fn check_replay(metadata_root: &Path, id: &str) -> ResourceAvailability {
    if !is_valid_session_id(id) {
        return ResourceAvailability::Unavailable;
    }
    let path = metadata_root.join("events").join(format!("{id}.terminal"));
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_file() => {
            if meta.len() > 0 {
                ResourceAvailability::Available
            } else {
                ResourceAvailability::Missing
            }
        }
        Ok(_) => ResourceAvailability::Unavailable,
        Err(err) if err.kind() == ErrorKind::NotFound => ResourceAvailability::Missing,
        Err(_) => ResourceAvailability::Unavailable,
    }
}
