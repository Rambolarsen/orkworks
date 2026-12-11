//! Opt-in launch-time managed Git worktree provisioning, local-only branch
//! discovery, Git-safe hook reconciliation, and fail-closed clean-only cleanup
//! (ADR 0125, issue #2306).

use crate::harness::definition::IntegrationBinding;
use crate::harness::integration::{
    handler as integration_handler, GitTargetState, IntegrationContext, IntegrationError,
    IntegrationHandler, IntegrationOwnership, IntegrationRegistration, IntegrationStatus,
    ReporterAssetResolver, ValidatedWorkspaceTarget,
};
use crate::probe_process::{self, ProbeError, ProbePolicy};
use crate::session_archive::{
    ManagedHookFileRecord, ManagedWorktreeCleanupStatus, ManagedWorktreeRecord,
};
use crate::workspace_runtime::{orkworks_worktrees_root, workspace_hash};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

type RemovalCustody = Option<Arc<crate::git_changes_owner::ManagedRemovalGuard>>;

const GIT_WORKTREE_ADD_TIMEOUT: Duration = Duration::from_secs(30);
const GIT_WORKTREE_CLEANUP_TIMEOUT: Duration = Duration::from_secs(20);
const GIT_STATUS_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_GIT_OUTPUT_BYTES: usize = 1024 * 1024;
const MAX_SLUG_LEN: usize = 32;
const MAX_COLLISION_RETRIES: usize = 16;

/// Narrow, explicit allowlist of regenerable dependency and build cache
/// directories that do not classify an otherwise clean managed worktree as
/// dirty when gitignored (ADR 0125).
const DISPOSABLE_CACHE_SINGLE_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    ".next",
    "__pycache__",
    ".venv",
    ".pytest_cache",
    ".mypy_cache",
];

const DISPOSABLE_CACHE_PAIR_DIRS: &[(&str, &str)] =
    &[(".vitepress", "cache"), (".vitepress", "dist")];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WorkspaceGitBranchIneligibleReason {
    NonGit,
    Bare,
    Unborn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WorkspaceGitRefKind {
    Local,
    Remote,
    DetachedHead,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkspaceGitRef {
    pub(crate) name: String,
    pub(crate) full_ref: String,
    pub(crate) kind: WorkspaceGitRefKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkspaceGitBranchesResponse {
    pub(crate) eligible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<WorkspaceGitBranchIneligibleReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) default_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) default_full_ref: Option<String>,
    pub(crate) refs: Vec<WorkspaceGitRef>,
}

impl WorkspaceGitBranchesResponse {
    fn ineligible(reason: WorkspaceGitBranchIneligibleReason) -> Self {
        Self {
            eligible: false,
            reason: Some(reason),
            default_ref: None,
            default_full_ref: None,
            refs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ManagedWorktreeError {
    BadRequest(String),
    Io(String),
    Git(String),
}

impl std::fmt::Display for ManagedWorktreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadRequest(msg) | Self::Io(msg) | Self::Git(msg) => f.write_str(msg),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProvisionedWorktree {
    pub(crate) record: ManagedWorktreeRecord,
    pub(crate) base_oid: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorktreeHookReconciliation {
    pub(crate) managed_hook_files: Vec<ManagedHookFileRecord>,
    pub(crate) hook_note: Option<String>,
}

impl WorktreeHookReconciliation {
    fn empty() -> Self {
        Self {
            managed_hook_files: Vec::new(),
            hook_note: None,
        }
    }

    fn with_note(note: String) -> Self {
        Self {
            managed_hook_files: Vec::new(),
            hook_note: Some(note),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CleanupOutcome {
    Removed,
    RetainedDirty { note: String },
    RemovalFailed { note: String },
}

impl CleanupOutcome {
    pub(crate) fn status(&self) -> ManagedWorktreeCleanupStatus {
        match self {
            Self::Removed => ManagedWorktreeCleanupStatus::Removed,
            Self::RetainedDirty { .. } => ManagedWorktreeCleanupStatus::RetainedDirty,
            Self::RemovalFailed { .. } => ManagedWorktreeCleanupStatus::RemovalFailed,
        }
    }

    pub(crate) fn note(&self) -> Option<String> {
        match self {
            Self::Removed => None,
            Self::RetainedDirty { note } | Self::RemovalFailed { note } => Some(note.clone()),
        }
    }
}

fn resolve_repo_head<'a>(
    repo: &'a git2::Repository,
) -> Result<git2::Reference<'a>, WorkspaceGitBranchIneligibleReason> {
    if repo.is_bare() {
        return Err(WorkspaceGitBranchIneligibleReason::Bare);
    }
    match repo.head() {
        Ok(head) if head.peel_to_commit().is_ok() => Ok(head),
        Ok(_) => Err(WorkspaceGitBranchIneligibleReason::Unborn),
        Err(err) if err.code() == git2::ErrorCode::UnbornBranch => {
            Err(WorkspaceGitBranchIneligibleReason::Unborn)
        }
        Err(_) if repo.is_empty().unwrap_or(false) => {
            Err(WorkspaceGitBranchIneligibleReason::Unborn)
        }
        Err(_) => Err(WorkspaceGitBranchIneligibleReason::NonGit),
    }
}

fn collect_local_branch_names(repo: &git2::Repository) -> BTreeSet<String> {
    let mut local_names = BTreeSet::new();
    let Ok(branches) = repo.branches(Some(git2::BranchType::Local)) else {
        return local_names;
    };
    for (branch, _) in branches.flatten() {
        if branch.get().peel_to_commit().is_err() {
            continue;
        }
        if let Ok(Some(name)) = branch.name() {
            local_names.insert(name.to_owned());
        }
    }
    local_names
}

fn collect_remote_branch_names(repo: &git2::Repository) -> BTreeSet<String> {
    let mut remote_names = BTreeSet::new();
    let Ok(branches) = repo.branches(Some(git2::BranchType::Remote)) else {
        return remote_names;
    };
    for (branch, _) in branches.flatten() {
        let reference = branch.get();
        if reference.kind() == Some(git2::ReferenceType::Symbolic) {
            continue;
        }
        let Ok(Some(name)) = branch.name() else {
            continue;
        };
        if name.ends_with("/HEAD") || reference.peel_to_commit().is_err() {
            continue;
        }
        remote_names.insert(name.to_owned());
    }
    remote_names
}

fn select_default_workspace_ref(
    repo: &git2::Repository,
    head: &git2::Reference<'_>,
    local_names: &BTreeSet<String>,
    remote_names: &BTreeSet<String>,
    head_detached: bool,
) -> Option<(String, String)> {
    let current_local = (!head_detached)
        .then(|| head.shorthand().map(str::to_owned))
        .flatten()
        .filter(|name| local_names.contains(name));

    let origin_head_target = repo
        .find_reference("refs/remotes/origin/HEAD")
        .ok()
        .and_then(|reference| reference.symbolic_target().map(str::to_owned))
        .and_then(|target| target.strip_prefix("refs/remotes/").map(str::to_owned))
        .filter(|name| remote_names.contains(name));

    origin_head_target
        .map(|name| (name.clone(), format!("refs/remotes/{name}")))
        .or_else(|| {
            remote_names
                .contains("origin/main")
                .then(|| ("origin/main".into(), "refs/remotes/origin/main".into()))
        })
        .or_else(|| {
            remote_names
                .contains("origin/master")
                .then(|| ("origin/master".into(), "refs/remotes/origin/master".into()))
        })
        .or_else(|| {
            local_names
                .contains("main")
                .then(|| ("main".into(), "refs/heads/main".into()))
        })
        .or_else(|| {
            local_names
                .contains("master")
                .then(|| ("master".into(), "refs/heads/master".into()))
        })
        .or_else(|| current_local.map(|name| (name.clone(), format!("refs/heads/{name}"))))
        .or_else(|| head_detached.then(|| ("HEAD".into(), "HEAD".into())))
        .or_else(|| {
            local_names
                .iter()
                .next()
                .map(|name| (name.clone(), format!("refs/heads/{name}")))
        })
        .or_else(|| {
            remote_names
                .iter()
                .next()
                .map(|name| (name.clone(), format!("refs/remotes/{name}")))
        })
}

/// Strictly local branch discovery for the New Agent Session composer.
/// Never invokes `git fetch` or touches the network.
pub(crate) fn list_workspace_branches(workspace_path: &Path) -> WorkspaceGitBranchesResponse {
    let Ok(repo) = git2::Repository::discover(workspace_path) else {
        return WorkspaceGitBranchesResponse::ineligible(
            WorkspaceGitBranchIneligibleReason::NonGit,
        );
    };
    let head = match resolve_repo_head(&repo) {
        Ok(head) => head,
        Err(reason) => return WorkspaceGitBranchesResponse::ineligible(reason),
    };

    let local_names = collect_local_branch_names(&repo);
    let remote_names = collect_remote_branch_names(&repo);
    let head_detached = repo.head_detached().unwrap_or(false);
    let default_pair =
        select_default_workspace_ref(&repo, &head, &local_names, &remote_names, head_detached);
    let (default_ref, default_full_ref) = match default_pair {
        Some((short, full)) => (Some(short), Some(full)),
        None => (None, None),
    };

    let mut refs =
        Vec::with_capacity(local_names.len() + remote_names.len() + usize::from(head_detached));
    for name in local_names {
        let full_ref = format!("refs/heads/{name}");
        refs.push(WorkspaceGitRef {
            name,
            full_ref,
            kind: WorkspaceGitRefKind::Local,
        });
    }
    for name in remote_names {
        let full_ref = format!("refs/remotes/{name}");
        refs.push(WorkspaceGitRef {
            name,
            full_ref,
            kind: WorkspaceGitRefKind::Remote,
        });
    }
    if head_detached {
        refs.push(WorkspaceGitRef {
            name: "HEAD".into(),
            full_ref: "HEAD".into(),
            kind: WorkspaceGitRefKind::DetachedHead,
        });
    }

    WorkspaceGitBranchesResponse {
        eligible: true,
        reason: None,
        default_ref,
        default_full_ref,
        refs,
    }
}

/// Sanitizes an optional prompt into a lowercase ASCII kebab-case slug capped
/// at `MAX_SLUG_LEN` characters.
pub(crate) fn slugify_prompt(prompt: Option<&str>) -> String {
    let Some(prompt) = prompt else {
        return String::new();
    };
    let mut slug = String::new();
    let mut last_dash = true;
    for ch in prompt.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
        if slug.len() >= MAX_SLUG_LEN {
            break;
        }
    }
    slug.truncate(MAX_SLUG_LEN);
    slug.trim_matches('-').to_owned()
}

fn random_hex(bytes_len: usize) -> Result<String, ManagedWorktreeError> {
    let mut buf = vec![0u8; bytes_len];
    getrandom::fill(&mut buf)
        .map_err(|_| ManagedWorktreeError::Io("OS randomness is unavailable".into()))?;
    Ok(hex::encode(buf))
}

fn generate_worktree_id() -> Result<String, ManagedWorktreeError> {
    random_hex(6) // 12 lowercase hex characters
}

fn is_valid_worktree_id(value: &str) -> bool {
    (6..=64).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn generate_unique_branch_name(
    repo: &git2::Repository,
    initial_prompt: Option<&str>,
) -> Result<String, ManagedWorktreeError> {
    let slug = slugify_prompt(initial_prompt);
    for _ in 0..MAX_COLLISION_RETRIES {
        let short_id = random_hex(4)?; // 8 lowercase hex characters
        let candidate = if slug.is_empty() {
            format!("orkworks/{short_id}")
        } else {
            format!("orkworks/{slug}-{short_id}")
        };
        let valid = git2::Branch::name_is_valid(&candidate).unwrap_or(false);
        if !valid {
            continue;
        }
        if repo
            .find_reference(&format!("refs/heads/{candidate}"))
            .is_err()
        {
            return Ok(candidate);
        }
    }
    Err(ManagedWorktreeError::Git(
        "Could not allocate a unique Git branch name for the new worktree.".into(),
    ))
}

fn peel_direct_ref_commit(repo: &git2::Repository, full_ref: &str) -> Option<git2::Oid> {
    let reference = repo.find_reference(full_ref).ok()?;
    if reference.kind() == Some(git2::ReferenceType::Symbolic) {
        return None;
    }
    reference.peel_to_commit().ok().map(|commit| commit.id())
}

fn base_branch_not_found_err(trimmed: &str) -> ManagedWorktreeError {
    ManagedWorktreeError::BadRequest(format!(
        "Base branch \"{trimmed}\" was not found locally. Refresh branches and try again."
    ))
}

/// Resolves a user-selected local branch, remote-tracking branch, or detached
/// `HEAD` locally to an exact commit OID without running any network I/O.
pub(crate) fn resolve_local_base_ref(
    repo: &git2::Repository,
    base_ref: &str,
) -> Result<git2::Oid, ManagedWorktreeError> {
    let trimmed = base_ref.trim();
    if trimmed.is_empty()
        || trimmed != base_ref
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.chars().any(char::is_control)
    {
        return Err(ManagedWorktreeError::BadRequest(
            "Select a valid local or remote-tracking base branch.".into(),
        ));
    }
    if trimmed == "HEAD" {
        return repo
            .head()
            .and_then(|head| head.peel_to_commit())
            .map(|commit| commit.id())
            .map_err(|_| {
                ManagedWorktreeError::BadRequest(
                    "HEAD does not point to a commit in this repository.".into(),
                )
            });
    }
    // Preserve explicit ref namespaces so a local branch named `origin/main`
    // cannot shadow `refs/remotes/origin/main` when selected explicitly.
    if let Some(local_name) = trimmed.strip_prefix("refs/heads/") {
        let oid = (!local_name.is_empty())
            .then(|| peel_direct_ref_commit(repo, trimmed))
            .flatten();
        return oid.ok_or_else(|| base_branch_not_found_err(trimmed));
    }
    if let Some(remote_name) = trimmed.strip_prefix("refs/remotes/") {
        let oid = (!remote_name.is_empty() && !remote_name.ends_with("/HEAD"))
            .then(|| peel_direct_ref_commit(repo, trimmed))
            .flatten();
        return oid.ok_or_else(|| base_branch_not_found_err(trimmed));
    }
    let local_oid = repo
        .find_reference(&format!("refs/heads/{trimmed}"))
        .ok()
        .and_then(|reference| reference.peel_to_commit().ok())
        .map(|commit| commit.id());
    if let Some(oid) = local_oid {
        return Ok(oid);
    }
    let remote_oid = (!trimmed.ends_with("/HEAD"))
        .then(|| peel_direct_ref_commit(repo, &format!("refs/remotes/{trimmed}")))
        .flatten();
    remote_oid.ok_or_else(|| base_branch_not_found_err(trimmed))
}

fn ensure_not_symlink_dir(path: &Path) -> Result<(), ManagedWorktreeError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                Err(ManagedWorktreeError::Io(
                    "Managed worktree directory path is a symlink or non-directory.".into(),
                ))
            } else {
                Ok(())
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(ManagedWorktreeError::Io(err.to_string())),
    }
}

/// Ensures `~/.orkworks/worktrees/<workspace-hash>/` exists without following
/// symlinks at the workspace-hash or managed root boundary.
fn ensure_workspace_worktrees_parent(
    worktrees_base_root: &Path,
    workspace_path: &Path,
) -> Result<PathBuf, ManagedWorktreeError> {
    if !worktrees_base_root.exists() {
        fs::create_dir_all(worktrees_base_root)
            .map_err(|err| ManagedWorktreeError::Io(err.to_string()))?;
    }
    ensure_not_symlink_dir(worktrees_base_root)?;
    let canonical_base = fs::canonicalize(worktrees_base_root)
        .map_err(|err| ManagedWorktreeError::Io(err.to_string()))?;
    let parent = canonical_base.join(workspace_hash(workspace_path));
    ensure_not_symlink_dir(&parent)?;
    if !parent.exists() {
        fs::create_dir(&parent).map_err(|err| ManagedWorktreeError::Io(err.to_string()))?;
    }
    ensure_not_symlink_dir(&parent)?;
    let canonical_parent =
        fs::canonicalize(&parent).map_err(|err| ManagedWorktreeError::Io(err.to_string()))?;
    if canonical_parent.parent() != Some(canonical_base.as_path()) {
        return Err(ManagedWorktreeError::Io(
            "Managed worktree root escaped ~/.orkworks/worktrees/.".into(),
        ));
    }
    Ok(canonical_parent)
}

fn ensure_same_managed_parent(matches_expected: bool) -> Result<(), ManagedWorktreeError> {
    if matches_expected {
        Ok(())
    } else {
        Err(ManagedWorktreeError::BadRequest(
            "Worktree path is outside ~/.orkworks/worktrees/ for this workspace.".into(),
        ))
    }
}

fn verify_managed_parent_containment(
    worktrees_base_root: &Path,
    workspace_hash_dir: &str,
    candidate_parent: &Path,
) -> Result<(), ManagedWorktreeError> {
    let expected_parent = worktrees_base_root.join(workspace_hash_dir);
    if !worktrees_base_root.exists() {
        return ensure_same_managed_parent(candidate_parent == expected_parent);
    }
    ensure_not_symlink_dir(worktrees_base_root)?;
    let canonical_base = fs::canonicalize(worktrees_base_root)
        .map_err(|err| ManagedWorktreeError::Io(err.to_string()))?;
    if !expected_parent.exists() {
        let expected_under_canonical = canonical_base.join(workspace_hash_dir);
        return ensure_same_managed_parent(
            candidate_parent == expected_parent || candidate_parent == expected_under_canonical,
        );
    }
    ensure_not_symlink_dir(&expected_parent)?;
    let canonical_expected = fs::canonicalize(&expected_parent)
        .map_err(|err| ManagedWorktreeError::Io(err.to_string()))?;
    if canonical_expected.parent() != Some(canonical_base.as_path()) {
        return Err(ManagedWorktreeError::BadRequest(
            "Managed worktree parent escaped ~/.orkworks/worktrees/.".into(),
        ));
    }
    let canonical_candidate_parent = fs::canonicalize(candidate_parent)
        .map_err(|err| ManagedWorktreeError::Io(err.to_string()))?;
    ensure_same_managed_parent(canonical_candidate_parent == canonical_expected)
}

/// Checks strict lexical containment under
/// `<worktrees_base_root>/<workspace-hash>/<worktree-id>`, safe even when the
/// managed worktree directory has been deleted externally.
fn verify_managed_containment_lexical(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    candidate_root: &Path,
) -> Result<(), ManagedWorktreeError> {
    if !candidate_root.is_absolute()
        || candidate_root
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(ManagedWorktreeError::BadRequest(
            "Managed worktree path is not an absolute normalized path.".into(),
        ));
    }
    let id = candidate_root
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            ManagedWorktreeError::BadRequest("Managed worktree path has invalid identifier.".into())
        })?;
    if !is_valid_worktree_id(id) {
        return Err(ManagedWorktreeError::BadRequest(
            "Managed worktree identifier is invalid.".into(),
        ));
    }
    let candidate_parent = candidate_root.parent().ok_or_else(|| {
        ManagedWorktreeError::BadRequest("Managed worktree path has no parent directory.".into())
    })?;
    let hash_dir = workspace_hash(workspace_path);
    verify_managed_parent_containment(worktrees_base_root, &hash_dir, candidate_parent)
}

/// Checks strict canonical containment of an existing directory under
/// `<worktrees_base_root>/<workspace-hash>/<worktree-id>`, rejecting symlinks
/// and any alias of the primary checkout.
fn verify_managed_containment_existing(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    candidate_root: &Path,
) -> Result<PathBuf, ManagedWorktreeError> {
    verify_managed_containment_lexical(worktrees_base_root, workspace_path, candidate_root)?;
    let expected_parent = worktrees_base_root.join(workspace_hash(workspace_path));
    ensure_not_symlink_dir(&expected_parent)?;
    let meta = fs::symlink_metadata(candidate_root)
        .map_err(|err| ManagedWorktreeError::Io(err.to_string()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(ManagedWorktreeError::BadRequest(
            "Managed worktree path is a symlink or not a directory.".into(),
        ));
    }
    let canonical_parent = fs::canonicalize(&expected_parent)
        .map_err(|err| ManagedWorktreeError::Io(err.to_string()))?;
    let canonical_root = fs::canonicalize(candidate_root)
        .map_err(|err| ManagedWorktreeError::Io(err.to_string()))?;
    if canonical_root.parent() != Some(canonical_parent.as_path())
        || !canonical_root.starts_with(&canonical_parent)
        || canonical_root == canonical_parent
    {
        return Err(ManagedWorktreeError::BadRequest(
            "Managed worktree resolves outside ~/.orkworks/worktrees/.".into(),
        ));
    }
    if let Ok(canonical_workspace) = fs::canonicalize(workspace_path) {
        if canonical_root == canonical_workspace {
            return Err(ManagedWorktreeError::BadRequest(
                "Refusing to operate on the primary workspace checkout.".into(),
            ));
        }
    }
    Ok(canonical_root)
}

fn git_cli_path(path: &Path) -> PathBuf {
    match path.to_str() {
        Some(text) => PathBuf::from(crate::session_location::normalize_windows_path(text)),
        None => path.to_path_buf(),
    }
}

fn map_probe_error(err: ProbeError) -> ManagedWorktreeError {
    match err {
        ProbeError::Timeout => {
            ManagedWorktreeError::Git("Git command timed out while managing worktree.".into())
        }
        ProbeError::Overflow => {
            ManagedWorktreeError::Git("Git output exceeded safety limit.".into())
        }
        ProbeError::Closed => {
            ManagedWorktreeError::Git("Sidecar is shutting down; Git command aborted.".into())
        }
        other => {
            ManagedWorktreeError::Git(format!("Git command could not be executed ({other:?})."))
        }
    }
}

async fn run_git_raw(
    cwd: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<(Vec<u8>, Vec<u8>, bool), ProbeError> {
    run_git_raw_with_custody(cwd, args, timeout, None).await
}

async fn run_git_raw_with_custody(
    cwd: &Path,
    args: &[&str],
    timeout: Duration,
    custody: RemovalCustody,
) -> Result<(Vec<u8>, Vec<u8>, bool), ProbeError> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(git_cli_path(cwd))
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0");
    let (output, ok) = probe_process::run_allowing_failure_with_custody(
        &mut command,
        ProbePolicy {
            max_bytes: MAX_GIT_OUTPUT_BYTES,
            reject_overflow: true,
            require_success: false,
        },
        timeout,
        custody.map(|hold| hold as Arc<dyn probe_process::ProbeCustody>),
    )
    .await?;
    Ok((output.stdout, output.stderr, ok))
}

async fn run_git(
    cwd: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<(Vec<u8>, Vec<u8>, bool), ManagedWorktreeError> {
    run_git_raw(cwd, args, timeout)
        .await
        .map_err(map_probe_error)
}

fn is_git_error_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.starts_with("fatal:") || lower.starts_with("error:")
}

fn concise_stderr(stderr: &[u8], fallback: &str) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| is_git_error_line(line))
        .or_else(|| text.lines().map(str::trim).find(|line| !line.is_empty()))
        .unwrap_or(fallback);
    let mut summary: String = line.chars().take(240).collect();
    if summary.is_empty() {
        summary = fallback.to_owned();
    }
    summary
}

pub(crate) async fn provision_managed_worktree(
    workspace_path: &Path,
    base_ref: &str,
    initial_prompt: Option<&str>,
) -> Result<ProvisionedWorktree, ManagedWorktreeError> {
    let base_root = orkworks_worktrees_root().ok_or_else(|| {
        ManagedWorktreeError::Io("Could not resolve home directory for managed worktrees.".into())
    })?;
    provision_managed_worktree_in(&base_root, workspace_path, base_ref, initial_prompt).await
}

pub(crate) async fn provision_managed_worktree_in(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    base_ref: &str,
    initial_prompt: Option<&str>,
) -> Result<ProvisionedWorktree, ManagedWorktreeError> {
    let prep_base = worktrees_base_root.to_path_buf();
    let prep_workspace = workspace_path.to_path_buf();
    let prep_ref = base_ref.to_owned();
    let prep_prompt = initial_prompt.map(str::to_owned);
    let (base_oid_hex, branch, common_dir, target_path) = tokio::task::spawn_blocking(move || {
        let repo = git2::Repository::discover(&prep_workspace).map_err(|_| {
            ManagedWorktreeError::BadRequest(
                "Managed worktrees require a non-bare Git repository.".into(),
            )
        })?;
        if repo.is_bare() {
            return Err(ManagedWorktreeError::BadRequest(
                "Managed worktrees cannot be created from a bare Git repository.".into(),
            ));
        }
        let head = repo.head().map_err(|_| {
            ManagedWorktreeError::BadRequest(
                "Create an initial commit before launching a session in a new worktree.".into(),
            )
        })?;
        if head.peel_to_commit().is_err() {
            return Err(ManagedWorktreeError::BadRequest(
                "Create an initial commit before launching a session in a new worktree.".into(),
            ));
        }
        drop(head);

        let base_oid = resolve_local_base_ref(&repo, &prep_ref)?;
        let base_oid_hex = base_oid.to_string();
        let branch = generate_unique_branch_name(&repo, prep_prompt.as_deref())?;
        let common_dir = crate::session_location::canonical_git_path(repo.commondir())
            .map_err(|err| ManagedWorktreeError::Io(err.to_owned()))?;

        let parent_dir = ensure_workspace_worktrees_parent(&prep_base, &prep_workspace)?;
        let mut target_path = None;
        for _ in 0..MAX_COLLISION_RETRIES {
            let id = generate_worktree_id()?;
            let candidate = parent_dir.join(id);
            if !candidate.exists() {
                target_path = Some(candidate);
                break;
            }
        }
        let target_path = target_path.ok_or_else(|| {
            ManagedWorktreeError::Io(
                "Could not allocate a unique managed worktree directory.".into(),
            )
        })?;
        Ok((base_oid_hex, branch, common_dir, target_path))
    })
    .await
    .map_err(|err| ManagedWorktreeError::Io(format!("Worktree setup task failed: {err}")))??;
    let target_str = git_cli_path(&target_path).to_string_lossy().into_owned();

    let add_result = run_git(
        workspace_path,
        &[
            "worktree",
            "add",
            "-b",
            &branch,
            "--",
            &target_str,
            &base_oid_hex,
        ],
        GIT_WORKTREE_ADD_TIMEOUT,
    )
    .await;

    let add_failure = match add_result {
        Ok((_, _, true)) => None,
        Ok((_, stderr, false)) => Some(format!(
            "Failed to create Git worktree: {}",
            concise_stderr(&stderr, "git worktree add failed")
        )),
        Err(err) => Some(format!("Failed to create Git worktree: {err}")),
    };
    if let Some(mut failure_msg) = add_failure {
        let leftover = cleanup_aborted_worktree_add(
            worktrees_base_root,
            workspace_path,
            &common_dir,
            &target_path,
            &branch,
            &base_oid_hex,
        )
        .await;
        if leftover {
            failure_msg.push_str(&format!(" Leftover directory may remain at {target_str}."));
        }
        return Err(ManagedWorktreeError::Git(failure_msg));
    }

    let canonical_root = match verify_managed_containment_existing(
        worktrees_base_root,
        workspace_path,
        &target_path,
    ) {
        Ok(root) => git_cli_path(&root),
        Err(err) => {
            let _ = rollback_unused_worktree_in(
                worktrees_base_root,
                workspace_path,
                &ManagedWorktreeRecord {
                    root: target_str,
                    common_dir: common_dir.to_string_lossy().into_owned(),
                    branch,
                    base_ref: base_ref.to_owned(),
                    cleanup_status: ManagedWorktreeCleanupStatus::Active,
                    cleanup_note: None,
                    hook_note: None,
                    managed_hook_files: Vec::new(),
                },
                &base_oid_hex,
            )
            .await;
            return Err(err);
        }
    };

    Ok(ProvisionedWorktree {
        record: ManagedWorktreeRecord {
            root: canonical_root.to_string_lossy().into_owned(),
            common_dir: common_dir.to_string_lossy().into_owned(),
            branch,
            base_ref: base_ref.to_owned(),
            cleanup_status: ManagedWorktreeCleanupStatus::Active,
            cleanup_note: None,
            hook_note: None,
            managed_hook_files: Vec::new(),
        },
        base_oid: base_oid_hex,
    })
}

fn remove_aborted_worktree_dir_and_lock(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    common_dir: &Path,
    target_path: &Path,
) {
    if verify_managed_containment_lexical(worktrees_base_root, workspace_path, target_path).is_err()
    {
        return;
    }
    if fs::symlink_metadata(target_path)
        .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_dir())
    {
        let _ = fs::remove_dir_all(target_path);
    }
    // Git locks initializing worktrees with `<common_dir>/worktrees/<id>/locked`
    // containing `"initializing"`. Clear ONLY an exact `"initializing"` lock so
    // `git worktree prune` can remove the aborted registration.
    let Some(worktree_id) = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|id| is_valid_worktree_id(id))
    else {
        return;
    };
    let lock_path = common_dir
        .join("worktrees")
        .join(worktree_id)
        .join("locked");
    let Ok(meta) = fs::symlink_metadata(&lock_path) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return;
    }
    if fs::read_to_string(&lock_path).is_ok_and(|contents| contents.trim() == "initializing") {
        let _ = fs::remove_file(&lock_path);
    }
}

/// Cleans up a freshly allocated target directory, Git `initializing` worktree
/// lock/registration, and unused branch ref when `git worktree add` fails or
/// times out before any session ever enters the directory.
/// Returns `true` if `target_path` still exists on disk after best-effort cleanup.
async fn cleanup_aborted_worktree_add(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    common_dir: &Path,
    target_path: &Path,
    branch: &str,
    base_oid_hex: &str,
) -> bool {
    let base_owned = worktrees_base_root.to_path_buf();
    let ws_owned = workspace_path.to_path_buf();
    let common_owned = common_dir.to_path_buf();
    let target_owned = target_path.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || {
        remove_aborted_worktree_dir_and_lock(&base_owned, &ws_owned, &common_owned, &target_owned);
    })
    .await;

    let _ = run_git(
        workspace_path,
        &["worktree", "prune"],
        GIT_WORKTREE_CLEANUP_TIMEOUT,
    )
    .await;

    let ws_branch = workspace_path.to_path_buf();
    let branch_owned = branch.to_owned();
    let oid_owned = base_oid_hex.to_owned();
    let _ = tokio::task::spawn_blocking(move || {
        let _ = delete_unused_branch_if_at_base(&ws_branch, &branch_owned, &oid_owned);
    })
    .await;

    let target_check = target_path.to_path_buf();
    tokio::task::spawn_blocking(move || target_check.exists())
        .await
        .unwrap_or(true)
}

fn integration_relative_path(binding: &IntegrationBinding) -> Option<(&'static str, &'static str)> {
    match binding {
        IntegrationBinding::Claude => Some(("Claude Code", ".claude/settings.local.json")),
        IntegrationBinding::Codex => Some(("Codex", ".codex/hooks.json")),
        IntegrationBinding::Copilot => {
            Some(("GitHub Copilot CLI", ".github/copilot/settings.local.json"))
        }
        IntegrationBinding::OpenCode => {
            Some(("OpenCode", ".opencode/plugins/orkworks-session-reporter.js"))
        }
        IntegrationBinding::Antigravity => Some(("Antigravity CLI", ".agents/hooks.json")),
        IntegrationBinding::Gemini => Some(("Gemini CLI", ".gemini/settings.json")),
        IntegrationBinding::Aider => None,
    }
}

fn sha256_regular_file(path: &Path) -> Result<String, ManagedWorktreeError> {
    let meta =
        fs::symlink_metadata(path).map_err(|err| ManagedWorktreeError::Io(err.to_string()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(ManagedWorktreeError::Io(
            "Reconciled hook target is not a regular file.".into(),
        ));
    }
    let bytes = fs::read(path).map_err(|err| ManagedWorktreeError::Io(err.to_string()))?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

fn is_installed_orkworks_integration(status: &IntegrationStatus) -> bool {
    status.registration == IntegrationRegistration::Installed
        && status.ownership == IntegrationOwnership::OrkWorks
}

fn reconcile_tracked_hook_target(
    binding: &IntegrationBinding,
    handler: &dyn IntegrationHandler,
    worktree_ctx: &IntegrationContext<'_>,
    tool_name: &str,
    relative_path: &str,
) -> Result<WorktreeHookReconciliation, ManagedWorktreeError> {
    // Never modify a Git-tracked file inside a managed worktree.
    // Shared tracked-capable integrations (Codex, Antigravity) may
    // reuse an already-installed owned hook entry as-is.
    if matches!(
        binding,
        IntegrationBinding::Codex | IntegrationBinding::Antigravity
    ) {
        match handler.status(worktree_ctx) {
            Ok(status) if is_installed_orkworks_integration(&status) => {
                return Ok(WorktreeHookReconciliation::empty());
            }
            Err(IntegrationError::Io(err)) => {
                return Err(ManagedWorktreeError::Io(err.to_string()));
            }
            _ => {}
        }
    }
    Ok(WorktreeHookReconciliation::with_note(format!(
        "{tool_name} workspace hooks were not modified because {relative_path} is tracked on this base branch; using terminal fallback."
    )))
}

fn install_ignored_hook_target(
    handler: &dyn IntegrationHandler,
    worktree_ctx: &IntegrationContext<'_>,
    managed_worktree: &Path,
    tool_name: &str,
    relative_path: &str,
) -> Result<WorktreeHookReconciliation, ManagedWorktreeError> {
    match handler.install(worktree_ctx) {
        Ok(status) if is_installed_orkworks_integration(&status) => {
            let written_path = managed_worktree.join(relative_path);
            let sha256 = sha256_regular_file(&written_path)?;
            Ok(WorktreeHookReconciliation {
                managed_hook_files: vec![ManagedHookFileRecord {
                    relative_path: relative_path.to_owned(),
                    sha256,
                }],
                hook_note: None,
            })
        }
        Ok(_) => Ok(WorktreeHookReconciliation::with_note(format!(
            "{tool_name} workspace hooks could not be reconciled cleanly in this worktree; using terminal fallback."
        ))),
        Err(IntegrationError::Io(err)) => Err(ManagedWorktreeError::Io(err.to_string())),
        Err(IntegrationError::RevisionChanged) => Err(ManagedWorktreeError::Io(
            "Managed worktree hook file changed concurrently during provisioning.".into(),
        )),
        Err(err) => Ok(WorktreeHookReconciliation::with_note(format!(
            "{tool_name} workspace hooks were skipped ({err}); using terminal fallback."
        ))),
    }
}

/// Reconciles workspace-local hook files for `binding` inside `managed_worktree`
/// ONLY when `binding` is enabled and installed/owned in `parent_workspace`.
///
/// - Never writes unignored hook files.
/// - Never edits tracked shared hook files (`.codex/hooks.json`,
///   `.agents/hooks.json`); reuses an already-installed tracked OrkWorks entry
///   as-is or degrades gracefully with `hook_note`.
/// - Propagates hard filesystem errors (`Err`) so the caller rolls back the
///   worktree synchronously.
pub(crate) fn reconcile_worktree_hooks(
    parent_workspace: &Path,
    managed_worktree: &Path,
    binding: &IntegrationBinding,
    enabled_in_parent: bool,
    orkworks_root: &Path,
    reporter_assets: &ReporterAssetResolver,
) -> Result<WorktreeHookReconciliation, ManagedWorktreeError> {
    if !enabled_in_parent {
        return Ok(WorktreeHookReconciliation::empty());
    }
    let Some((tool_name, relative_path)) = integration_relative_path(binding) else {
        return Ok(WorktreeHookReconciliation::empty());
    };

    let handler = integration_handler(binding);
    let parent_ctx = IntegrationContext {
        workspace: parent_workspace,
        workspace_metadata: None,
        orkworks_root,
        enabled: true,
        detected_tool: None,
        reporter_assets,
    };
    let parent_status = match handler.status(&parent_ctx) {
        Ok(status) => status,
        Err(IntegrationError::Io(err)) => {
            return Err(ManagedWorktreeError::Io(err.to_string()));
        }
        Err(_) => return Ok(WorktreeHookReconciliation::empty()),
    };
    if !is_installed_orkworks_integration(&parent_status) {
        return Ok(WorktreeHookReconciliation::empty());
    }

    let target = match ValidatedWorkspaceTarget::new(managed_worktree, Path::new(relative_path)) {
        Ok(target) => target,
        Err(IntegrationError::Io(err)) => {
            return Err(ManagedWorktreeError::Io(err.to_string()));
        }
        Err(err) => {
            return Ok(WorktreeHookReconciliation::with_note(format!(
                "{tool_name} workspace hooks could not be installed in this worktree ({err}); using terminal fallback."
            )));
        }
    };

    let git_state = match target.git_target_state() {
        Ok(state) => state,
        Err(IntegrationError::Io(err)) => {
            return Err(ManagedWorktreeError::Io(err.to_string()));
        }
        Err(err) => {
            return Ok(WorktreeHookReconciliation::with_note(format!(
                "{tool_name} workspace hooks were skipped ({err}); using terminal fallback."
            )));
        }
    };

    let worktree_ctx = IntegrationContext {
        workspace: managed_worktree,
        workspace_metadata: None,
        orkworks_root,
        enabled: true,
        detected_tool: None,
        reporter_assets,
    };

    match git_state {
        GitTargetState::Tracked => reconcile_tracked_hook_target(
            binding,
            handler,
            &worktree_ctx,
            tool_name,
            relative_path,
        ),
        GitTargetState::UnignoredUntracked => Ok(WorktreeHookReconciliation::with_note(format!(
            "{tool_name} workspace hooks were skipped because {relative_path} is not gitignored on this base branch; using terminal fallback."
        ))),
        GitTargetState::IgnoredUntracked => install_ignored_hook_target(
            handler,
            &worktree_ctx,
            managed_worktree,
            tool_name,
            relative_path,
        ),
    }
}

fn is_valid_relative_hook_path(relative: &str) -> bool {
    let path = Path::new(relative);
    !relative.is_empty()
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn has_symlink_component_under(root: &Path, relative: &Path) -> Result<bool, std::io::Error> {
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(segment) = component else {
            return Ok(true);
        };
        current.push(segment);
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Ok(true);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err),
        }
    }
    Ok(false)
}

/// Returns the repository-relative allowlisted cache directory prefix (without
/// trailing `/`) if `rel_path` either IS an allowlisted cache directory (ending
/// with `/`) or is a descendant path strictly inside one.
///
/// Rejects:
/// - Regular files whose own name matches a cache dir (e.g., `target`, `scripts/dist`)
/// - `.env` / `.env.*` secret files anywhere
/// - Relative traversal components
pub(crate) fn allowlisted_cache_dir_prefix(rel_path: &str) -> Option<String> {
    let is_dir_entry = rel_path.ends_with('/');
    let trimmed = rel_path.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let segments: Vec<&str> = trimmed.split('/').collect();
    if segments.iter().any(|s| matches!(*s, "" | "." | "..")) {
        return None;
    }
    if !is_dir_entry
        && segments
            .last()
            .is_some_and(|file_name| is_protected_secret_filename(file_name))
    {
        return None;
    }

    // For a file entry, only proper ancestor directories (`len - 1`) may match
    // a cache directory name; for a directory entry (`/`), the terminal dir may match.
    let dir_segment_count = if is_dir_entry {
        segments.len()
    } else {
        segments.len().saturating_sub(1)
    };

    for i in 0..dir_segment_count {
        if DISPOSABLE_CACHE_SINGLE_DIRS.contains(&segments[i]) {
            return Some(segments[..=i].join("/"));
        }
        if i + 1 < dir_segment_count
            && DISPOSABLE_CACHE_PAIR_DIRS.contains(&(segments[i], segments[i + 1]))
        {
            return Some(segments[..=i + 1].join("/"));
        }
    }
    None
}

/// Returns `true` for explicitly protected local secret filenames (`.env` and
/// `.env.*`, case-insensitive for macOS/Windows filesystems) that must never be
/// silently deleted even when located inside an allowlisted disposable cache
/// directory.
fn is_protected_secret_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == ".env" || lower.starts_with(".env.")
}

/// Scans a verified ignored disposable cache directory on disk (without
/// following symlinks) for explicitly protected secret filenames (`.env` /
/// `.env.*`). Fails closed (`true`) on unreadable directories so cleanup never
/// deletes a cache tree it could not inspect.
fn cache_dir_contains_protected_secret_file(cache_dir_abs: &Path) -> bool {
    let mut stack = vec![cache_dir_abs.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            return true;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return true;
            };
            let name = entry.file_name();
            if is_protected_secret_filename(&name.to_string_lossy()) {
                return true;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                return true;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            }
        }
    }
    false
}

/// Checks whether `dir_rel` ends with the leading component of a paired
/// disposable cache directory (e.g. `.vitepress` for `.vitepress/cache`).
fn is_pair_cache_parent(dir_rel: &str) -> bool {
    let trimmed = dir_rel.trim_end_matches('/');
    let Some(last) = trimmed.rsplit('/').next() else {
        return false;
    };
    DISPOSABLE_CACHE_PAIR_DIRS
        .iter()
        .any(|(parent, _)| *parent == last)
}

/// Verifies on disk and against Git's ignore rules + index that `cache_dir_rel`
/// is an actual non-symlink directory that is itself gitignored (including
/// wildcard rules like `node_modules/*`), contains no tracked files in the
/// index (so ignored files inside a tracked `src/target/` directory are NEVER
/// treated as a disposable cache), and contains no protected `.env` / `.env.*`
/// secret files.
fn is_verified_ignored_cache_dir(
    canonical_root: &Path,
    repo: &git2::Repository,
    index: &git2::Index,
    cache_dir_rel: &str,
) -> bool {
    let rel_path = Path::new(cache_dir_rel);
    if !is_valid_relative_hook_path(cache_dir_rel) {
        return false;
    }
    if has_symlink_component_under(canonical_root, rel_path).unwrap_or(true) {
        return false;
    }
    let abs = canonical_root.join(rel_path);
    let Ok(meta) = fs::symlink_metadata(&abs) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    let ignored_dir = repo.is_path_ignored(rel_path).unwrap_or(false)
        || repo
            .is_path_ignored(rel_path.join("__orkworks_cache_probe"))
            .unwrap_or(false);
    if !ignored_dir {
        return false;
    }
    let tracked_prefix = format!("{cache_dir_rel}/");
    for entry in index.iter() {
        if let Ok(path_str) = std::str::from_utf8(&entry.path) {
            if path_str == cache_dir_rel || path_str.starts_with(&tracked_prefix) {
                return false;
            }
        }
    }
    if cache_dir_contains_protected_secret_file(&abs) {
        return false;
    }
    true
}

#[derive(Clone, Copy)]
struct IgnoredCacheContext<'a> {
    repo: &'a git2::Repository,
    index: &'a git2::Index,
}

enum SubdirDisposition {
    SkipVerifiedCache,
    Descend,
    Reject,
}

struct VerifiedDirWalker<'a> {
    canonical_root: &'a Path,
    verified_hooks: &'a HashSet<String>,
    ignored_cache: Option<IgnoredCacheContext<'a>>,
}

impl<'a> VerifiedDirWalker<'a> {
    fn has_verified_hook_prefix(&self, dir_rel: &str) -> bool {
        let prefix = format!("{dir_rel}/");
        self.verified_hooks
            .iter()
            .any(|hook| hook.starts_with(&prefix))
    }

    fn classify_subdir(&self, child_rel: &str) -> SubdirDisposition {
        if let Some(cache) = self.ignored_cache {
            let dir_entry = format!("{child_rel}/");
            if allowlisted_cache_dir_prefix(&dir_entry).is_some_and(|cache_dir_rel| {
                is_verified_ignored_cache_dir(
                    self.canonical_root,
                    cache.repo,
                    cache.index,
                    &cache_dir_rel,
                )
            }) {
                return SubdirDisposition::SkipVerifiedCache;
            }
            if is_pair_cache_parent(child_rel) {
                return SubdirDisposition::Descend;
            }
        }
        if self.has_verified_hook_prefix(child_rel) {
            SubdirDisposition::Descend
        } else {
            SubdirDisposition::Reject
        }
    }

    fn verify_entry(
        &self,
        current_rel: &str,
        entry: std::io::Result<fs::DirEntry>,
        stack: &mut Vec<String>,
    ) -> bool {
        let Ok(entry) = entry else {
            return false;
        };
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            return false;
        };
        let child_rel = format!("{current_rel}/{name_str}");
        let Ok(child_meta) = fs::symlink_metadata(entry.path()) else {
            return false;
        };
        if child_meta.file_type().is_symlink() {
            return false;
        }
        if child_meta.is_file() {
            return self.verified_hooks.contains(&child_rel);
        }
        if !child_meta.is_dir() {
            return false;
        }
        match self.classify_subdir(&child_rel) {
            SubdirDisposition::SkipVerifiedCache => true,
            SubdirDisposition::Descend => {
                stack.push(child_rel);
                true
            }
            SubdirDisposition::Reject => false,
        }
    }

    fn verify_dir(&self, dir_rel: &str) -> bool {
        let dir_rel_trimmed = dir_rel.trim_end_matches('/');
        let can_descend_root = self.has_verified_hook_prefix(dir_rel_trimmed)
            || (self.ignored_cache.is_some() && is_pair_cache_parent(dir_rel_trimmed));
        if !can_descend_root {
            return false;
        }
        let mut stack = vec![dir_rel_trimmed.to_owned()];
        while let Some(current_rel) = stack.pop() {
            let current_abs = self.canonical_root.join(&current_rel);
            let Ok(meta) = fs::symlink_metadata(&current_abs) else {
                return false;
            };
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return false;
            }
            let Ok(entries) = fs::read_dir(&current_abs) else {
                return false;
            };
            for entry in entries {
                if !self.verify_entry(&current_rel, entry, &mut stack) {
                    return false;
                }
            }
        }
        true
    }
}

/// Walks an untracked directory reported as `?? <dir>/` by
/// `--untracked-files=normal` to verify that every entry inside it is
/// exclusively a verified exact-matching managed hook file (never allowing
/// arbitrary untracked files or non-ignored cache directories).
fn untracked_dir_only_contains_verified_hooks(
    canonical_root: &Path,
    dir_rel: &str,
    verified_hooks: &HashSet<String>,
) -> bool {
    VerifiedDirWalker {
        canonical_root,
        verified_hooks,
        ignored_cache: None,
    }
    .verify_dir(dir_rel)
}

/// Walks an ignored directory reported as `!! <dir>/` by `--ignored=traditional`
/// to verify that every entry inside it is exclusively either a verified
/// exact-matching managed hook file or a verified allowlisted disposable cache
/// directory (without descending into verified disposable cache directories).
fn ignored_dir_only_contains_managed_hooks_or_cache(
    canonical_root: &Path,
    repo: &git2::Repository,
    index: &git2::Index,
    dir_rel: &str,
    verified_hooks: &HashSet<String>,
) -> bool {
    VerifiedDirWalker {
        canonical_root,
        verified_hooks,
        ignored_cache: Some(IgnoredCacheContext { repo, index }),
    }
    .verify_dir(dir_rel)
}

/// Returns `true` when `target_oid` is reachable from at least one durable ref
/// (`refs/heads/*`, `refs/remotes/*`, or `refs/tags/*`) in the repository, so
/// removing a detached-HEAD worktree cannot orphan commits.
fn is_commit_preserved_by_durable_ref(
    repo: &git2::Repository,
    target_oid: git2::Oid,
) -> Result<bool, git2::Error> {
    let references = repo.references()?;
    for reference in references {
        let Ok(reference) = reference else {
            continue;
        };
        let Some(name) = reference.name() else {
            continue;
        };
        if !(name.starts_with("refs/heads/")
            || name.starts_with("refs/remotes/")
            || name.starts_with("refs/tags/"))
        {
            continue;
        }
        let Ok(commit) = reference.peel_to_commit() else {
            continue;
        };
        let ref_oid = commit.id();
        if ref_oid == target_oid || repo.graph_descendant_of(ref_oid, target_oid)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Restores previously deleted exact-matching managed hook files inside
/// `canonical_root` when a subsequent cleanup step (such as `git worktree
/// remove` on a locked worktree) fails.
fn restore_removed_managed_hooks(
    canonical_root: &Path,
    removed_hooks: &[(PathBuf, Vec<u8>, fs::Permissions)],
) -> Result<(), String> {
    if !fs::symlink_metadata(canonical_root)
        .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_dir())
    {
        return Ok(());
    }
    for (hook_path, bytes, permissions) in removed_hooks {
        let rel = hook_path
            .strip_prefix(canonical_root)
            .map_err(|_| "Refused to restore managed hook outside worktree.".to_owned())?;
        if has_symlink_component_under(canonical_root, rel).unwrap_or(true) {
            return Err("Refused to restore managed hook across a symlink.".to_owned());
        }
        if let Some(parent) = hook_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("Could not recreate managed hook directory: {err}"))?;
        }
        if let Ok(meta) = fs::symlink_metadata(hook_path) {
            if meta.file_type().is_symlink() {
                return Err("Refused to overwrite symlink while restoring managed hook.".to_owned());
            }
        }
        fs::write(hook_path, bytes)
            .map_err(|err| format!("Could not restore managed hook file: {err}"))?;
        let _ = fs::set_permissions(hook_path, permissions.clone());
    }
    Ok(())
}

/// Parses `git status --porcelain=v1 --untracked-files=normal --ignored=traditional -z`
/// bytes into `(xy, path)` entries, consuming the secondary source path on
/// rename/copy records.
fn parse_porcelain_z(stdout: &[u8]) -> Result<Vec<(String, String)>, ManagedWorktreeError> {
    let mut entries = Vec::new();
    let mut parts = stdout.split(|&byte| byte == 0);
    while let Some(record) = parts.next() {
        if record.is_empty() {
            continue;
        }
        if record.len() < 4 || record[2] != b' ' {
            return Err(ManagedWorktreeError::Git(
                "Unexpected git status porcelain output.".into(),
            ));
        }
        let xy = std::str::from_utf8(&record[..2])
            .map_err(|_| ManagedWorktreeError::Git("Invalid git status header.".into()))?
            .to_owned();
        let path = String::from_utf8_lossy(&record[3..]).into_owned();
        if xy.starts_with('R') || xy.starts_with('C') || xy.ends_with('R') || xy.ends_with('C') {
            // Consume original path token for rename/copy records.
            let _ = parts.next();
        }
        entries.push((xy, path));
    }
    Ok(entries)
}

/// Fail-closed clean-only worktree inspection and removal (ADR 0125).
///
/// Caller MUST already have verified:
/// - Session `(sessionId, createdAt)` ownership in `OrganizationStore` v2.
/// - Closed session runtime (no live PTY/PID).
/// - No other live non-terminal session in the workspace referencing this path.
pub(crate) async fn inspect_and_remove_managed_worktree(
    workspace_path: &Path,
    record: &ManagedWorktreeRecord,
    custody: Arc<crate::git_changes_owner::ManagedRemovalGuard>,
) -> CleanupOutcome {
    let Some(base_root) = orkworks_worktrees_root() else {
        return CleanupOutcome::RemovalFailed {
            note: "Could not resolve home directory for managed worktree cleanup.".into(),
        };
    };
    inspect_and_remove_managed_worktree_with_custody(
        &base_root,
        workspace_path,
        record,
        Some(custody),
    )
    .await
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CleanupSubstage {
    #[default]
    NotStarted,
    PreStatusCheck,
    GitWorktreePrune,
    GitStatus,
    ParseStatus,
    DirtyClassification,
    DeleteManagedHooks,
    GitWorktreeRemove,
    ParentDirCleanup,
    Completed,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GitCommandOutcome {
    ExitedZero,
    ExitedNonZero,
    Probe(ProbeError),
}

#[cfg(test)]
fn git_command_outcome_from_raw(
    result: &Result<(Vec<u8>, Vec<u8>, bool), ProbeError>,
) -> GitCommandOutcome {
    match result {
        Ok((_, _, true)) => GitCommandOutcome::ExitedZero,
        Ok((_, _, false)) => GitCommandOutcome::ExitedNonZero,
        Err(err) => GitCommandOutcome::Probe(*err),
    }
}

#[cfg(test)]
fn elapsed_ms(started: std::time::Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CleanupDiagnosticTrace {
    stage: CleanupSubstage,
    pre_status_ms: Option<u64>,
    git_prune_ms: Option<u64>,
    git_prune_outcome: Option<GitCommandOutcome>,
    git_status_ms: Option<u64>,
    git_status_outcome: Option<GitCommandOutcome>,
    status_entries_count: Option<usize>,
    dirty_classification_ms: Option<u64>,
    dirty_count: Option<usize>,
    delete_hooks_ms: Option<u64>,
    git_remove_ms: Option<u64>,
    git_remove_outcome: Option<GitCommandOutcome>,
    restore_hooks_ms: Option<u64>,
    restore_hooks_ok: Option<bool>,
    total_ms: u64,
}

#[cfg(test)]
impl CleanupDiagnosticTrace {
    fn set_stage(trace: &mut Option<&mut Self>, stage: CleanupSubstage) {
        if let Some(t) = trace.as_deref_mut() {
            t.stage = stage;
        }
    }

    fn enter_stage(trace: &mut Option<&mut Self>, stage: CleanupSubstage) -> std::time::Instant {
        Self::set_stage(trace, stage);
        std::time::Instant::now()
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CleanupGitRemoveBehavior {
    Real,
    InjectProbeError(ProbeError),
}

pub(crate) async fn inspect_and_remove_managed_worktree_in(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    record: &ManagedWorktreeRecord,
) -> CleanupOutcome {
    inspect_and_remove_managed_worktree_with_custody(
        worktrees_base_root,
        workspace_path,
        record,
        None,
    )
    .await
}

async fn inspect_and_remove_managed_worktree_with_custody(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    record: &ManagedWorktreeRecord,
    custody: RemovalCustody,
) -> CleanupOutcome {
    inspect_and_remove_managed_worktree_in_impl(
        worktrees_base_root,
        workspace_path,
        record,
        custody,
        #[cfg(test)]
        None,
        #[cfg(test)]
        CleanupGitRemoveBehavior::Real,
    )
    .await
}

async fn inspect_and_remove_managed_worktree_in_impl(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    record: &ManagedWorktreeRecord,
    custody: RemovalCustody,
    #[cfg(test)] mut trace: Option<&mut CleanupDiagnosticTrace>,
    #[cfg(test)] git_remove_behavior: CleanupGitRemoveBehavior,
) -> CleanupOutcome {
    #[cfg(test)]
    let total_started = std::time::Instant::now();
    let outcome = inspect_and_remove_managed_worktree_in_body(
        worktrees_base_root,
        workspace_path,
        record,
        custody,
        #[cfg(test)]
        trace.as_deref_mut(),
        #[cfg(test)]
        git_remove_behavior,
    )
    .await;
    #[cfg(test)]
    if let Some(trace) = trace.as_deref_mut() {
        trace.total_ms = elapsed_ms(total_started);
    }
    outcome
}

type RemovedManagedHook = (PathBuf, Vec<u8>, fs::Permissions);

struct VerifiedManagedHooks {
    verified_hooks: HashSet<String>,
    hooks_to_delete: Vec<(PathBuf, String)>,
}

enum PreStatusCheck {
    NeedPrune,
    Ready {
        canonical_root: PathBuf,
        hooks: VerifiedManagedHooks,
    },
    EarlyOutcome(CleanupOutcome),
}

fn verify_detached_head_preserved(worktree_repo: &git2::Repository) -> Result<(), CleanupOutcome> {
    let detached = worktree_repo
        .head_detached()
        .map_err(|err| CleanupOutcome::RemovalFailed {
            note: format!("Could not inspect managed worktree HEAD state: {err}"),
        })?;
    if !detached {
        return Ok(());
    }
    let head_oid = worktree_repo
        .head()
        .and_then(|head| head.peel_to_commit())
        .map(|commit| commit.id())
        .map_err(|err| CleanupOutcome::RemovalFailed {
            note: format!("Could not inspect detached HEAD in managed worktree: {err}"),
        })?;
    match is_commit_preserved_by_durable_ref(worktree_repo, head_oid) {
        Ok(true) => Ok(()),
        Ok(false) => Err(CleanupOutcome::RetainedDirty {
            note: "Worktree has detached HEAD commit(s) not referenced by any branch or tag; left intact on disk.".into(),
        }),
        Err(err) => Err(CleanupOutcome::RemovalFailed {
            note: format!("Could not verify detached HEAD commit reachability: {err}"),
        }),
    }
}

fn verify_worktree_repo_ownership_and_head(
    canonical_root: &Path,
    recorded_common_dir: &str,
) -> Result<git2::Repository, CleanupOutcome> {
    let worktree_repo =
        git2::Repository::open(canonical_root).map_err(|err| CleanupOutcome::RemovalFailed {
            note: format!("Managed worktree is not a valid Git worktree: {err}"),
        })?;
    if !worktree_repo.is_worktree() {
        return Err(CleanupOutcome::RemovalFailed {
            note: "Refusing to remove a primary Git checkout.".into(),
        });
    }
    let actual_common_dir = fs::canonicalize(worktree_repo.commondir()).map_err(|err| {
        CleanupOutcome::RemovalFailed {
            note: format!("Could not resolve worktree Git common dir: {err}"),
        }
    })?;
    let expected_common_dir =
        fs::canonicalize(recorded_common_dir).map_err(|err| CleanupOutcome::RemovalFailed {
            note: format!("Could not resolve recorded Git common dir: {err}"),
        })?;
    if actual_common_dir != expected_common_dir {
        return Err(CleanupOutcome::RemovalFailed {
            note: "Managed worktree Git repository does not match the owning workspace.".into(),
        });
    }
    // Step 6a-bis: Preserve detached HEAD commits unless demonstrably
    // reachable from a durable branch or tag ref.
    verify_detached_head_preserved(&worktree_repo)?;
    Ok(worktree_repo)
}

fn verify_single_managed_hook(
    canonical_root: &Path,
    worktree_index: &git2::Index,
    entry: &ManagedHookFileRecord,
) -> Result<Option<(String, PathBuf)>, CleanupOutcome> {
    if !is_valid_relative_hook_path(&entry.relative_path) {
        return Err(CleanupOutcome::RemovalFailed {
            note: "Recorded managed hook file path is invalid.".into(),
        });
    }
    let rel_path = Path::new(&entry.relative_path);
    let normalized_rel = entry.relative_path.replace('\\', "/");
    if worktree_index
        .get_path(Path::new(&normalized_rel), 0)
        .is_some()
    {
        return Ok(None);
    }
    let has_symlink = has_symlink_component_under(canonical_root, rel_path).map_err(|err| {
        CleanupOutcome::RemovalFailed {
            note: format!("Could not inspect managed hook file: {err}"),
        }
    })?;
    if has_symlink {
        return Err(CleanupOutcome::RetainedDirty {
            note: format!(
                "Managed hook file {} was replaced with a symlink; worktree kept intact.",
                entry.relative_path
            ),
        });
    }
    let full_path = canonical_root.join(rel_path);
    let meta = match fs::symlink_metadata(&full_path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(CleanupOutcome::RemovalFailed {
                note: format!("Could not inspect managed hook file: {err}"),
            });
        }
        Ok(meta) => meta,
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(CleanupOutcome::RetainedDirty {
            note: format!(
                "Managed hook file {} was modified; worktree kept intact.",
                entry.relative_path
            ),
        });
    }
    let Ok(canonical_hook) = fs::canonicalize(&full_path) else {
        return Err(CleanupOutcome::RemovalFailed {
            note: "Could not canonicalize managed hook file.".into(),
        });
    };
    if !canonical_hook.starts_with(canonical_root) {
        return Err(CleanupOutcome::RetainedDirty {
            note: format!(
                "Managed hook file {} points outside the worktree; worktree kept intact.",
                entry.relative_path
            ),
        });
    }
    let bytes = fs::read(&full_path).map_err(|err| CleanupOutcome::RemovalFailed {
        note: format!("Could not read managed hook file: {err}"),
    })?;
    if hex::encode(Sha256::digest(&bytes)) != entry.sha256 {
        return Err(CleanupOutcome::RetainedDirty {
            note: format!(
                "Managed hook file {} has local edits; worktree kept intact.",
                entry.relative_path
            ),
        });
    }
    Ok(Some((normalized_rel, full_path)))
}

fn verify_recorded_managed_hooks(
    canonical_root: &Path,
    worktree_index: &git2::Index,
    entries: &[ManagedHookFileRecord],
) -> Result<VerifiedManagedHooks, CleanupOutcome> {
    // Step 6b: Explicit on-disk SHA-256 verification of every managedHookFiles entry.
    // Skip entries that are now tracked in the Git index (e.g., force-committed by
    // the user) so we never delete a tracked file before `git worktree remove`.
    let mut verified_hooks: HashSet<String> = HashSet::new();
    let mut hooks_to_delete: Vec<(PathBuf, String)> = Vec::new();
    for entry in entries {
        if let Some((normalized_rel, full_path)) =
            verify_single_managed_hook(canonical_root, worktree_index, entry)?
        {
            verified_hooks.insert(normalized_rel);
            hooks_to_delete.push((full_path, entry.sha256.clone()));
        }
    }
    Ok(VerifiedManagedHooks {
        verified_hooks,
        hooks_to_delete,
    })
}

fn run_pre_status_check(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    record: &ManagedWorktreeRecord,
) -> PreStatusCheck {
    let candidate_root = Path::new(&record.root);
    if let Err(err) =
        verify_managed_containment_lexical(worktrees_base_root, workspace_path, candidate_root)
    {
        return PreStatusCheck::EarlyOutcome(CleanupOutcome::RemovalFailed {
            note: err.to_string(),
        });
    }

    // Step 5: If directory no longer exists on disk, prune Git's worktree
    // registration and transition to Removed.
    match fs::symlink_metadata(candidate_root) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return PreStatusCheck::NeedPrune;
        }
        Err(err) => {
            return PreStatusCheck::EarlyOutcome(CleanupOutcome::RemovalFailed {
                note: format!("Could not inspect managed worktree: {err}"),
            });
        }
        Ok(_) => {}
    }

    // Step 3: Strict canonical containment of existing directory.
    let canonical_root = match verify_managed_containment_existing(
        worktrees_base_root,
        workspace_path,
        candidate_root,
    ) {
        Ok(root) => root,
        Err(err) => {
            return PreStatusCheck::EarlyOutcome(CleanupOutcome::RemovalFailed {
                note: err.to_string(),
            });
        }
    };

    // Step 6a: Verify linked worktree sharing record.common_dir (never primary).
    let worktree_repo =
        match verify_worktree_repo_ownership_and_head(&canonical_root, &record.common_dir) {
            Ok(repo) => repo,
            Err(outcome) => return PreStatusCheck::EarlyOutcome(outcome),
        };
    let worktree_index = match worktree_repo.index() {
        Ok(index) => index,
        Err(err) => {
            return PreStatusCheck::EarlyOutcome(CleanupOutcome::RemovalFailed {
                note: format!("Could not inspect worktree Git index: {err}"),
            });
        }
    };

    let hooks = match verify_recorded_managed_hooks(
        &canonical_root,
        &worktree_index,
        &record.managed_hook_files,
    ) {
        Ok(verified) => verified,
        Err(outcome) => return PreStatusCheck::EarlyOutcome(outcome),
    };

    PreStatusCheck::Ready {
        canonical_root,
        hooks,
    }
}

async fn prune_missing_managed_worktree(
    workspace_path: &Path,
    custody: RemovalCustody,
    #[cfg(test)] trace: &mut Option<&mut CleanupDiagnosticTrace>,
) -> CleanupOutcome {
    #[cfg(test)]
    let prune_started =
        CleanupDiagnosticTrace::enter_stage(trace, CleanupSubstage::GitWorktreePrune);
    let prune_raw = run_git_raw_with_custody(
        workspace_path,
        &["worktree", "prune"],
        GIT_WORKTREE_CLEANUP_TIMEOUT,
        custody,
    )
    .await;
    #[cfg(test)]
    if let Some(trace) = trace.as_deref_mut() {
        trace.git_prune_ms = Some(elapsed_ms(prune_started));
        trace.git_prune_outcome = Some(git_command_outcome_from_raw(&prune_raw));
    }
    match prune_raw.map_err(map_probe_error) {
        Ok((_, _, true)) => {
            #[cfg(test)]
            CleanupDiagnosticTrace::set_stage(trace, CleanupSubstage::Completed);
            CleanupOutcome::Removed
        }
        Ok((_, stderr, false)) => CleanupOutcome::RemovalFailed {
            note: format!(
                "Managed worktree directory is gone, but git worktree prune failed: {}",
                concise_stderr(&stderr, "git worktree prune failed")
            ),
        },
        Err(err) => CleanupOutcome::RemovalFailed {
            note: format!(
                "Managed worktree directory is gone, but git worktree prune failed: {err}"
            ),
        },
    }
}

async fn capture_worktree_status_entries(
    canonical_root: &Path,
    custody: RemovalCustody,
    #[cfg(test)] trace: &mut Option<&mut CleanupDiagnosticTrace>,
) -> Result<Vec<(String, String)>, CleanupOutcome> {
    // Step 6c: git status covering tracked, untracked, AND ignored files.
    // Use `--untracked-files=normal` with `--ignored=traditional` so ignored
    // disposable cache directories (e.g. `node_modules/` with 14,000+ files)
    // collapse to a single `!! <dir>/` entry instead of exhausting the 1 MiB
    // subprocess output cap before allowlist classification runs.
    #[cfg(test)]
    let status_started = CleanupDiagnosticTrace::enter_stage(trace, CleanupSubstage::GitStatus);
    let status_raw = run_git_raw_with_custody(
        canonical_root,
        &[
            "status",
            "--porcelain=v1",
            "--untracked-files=normal",
            "--ignored=traditional",
            "-z",
        ],
        GIT_STATUS_TIMEOUT,
        custody,
    )
    .await;
    #[cfg(test)]
    if let Some(trace) = trace.as_deref_mut() {
        trace.git_status_ms = Some(elapsed_ms(status_started));
        trace.git_status_outcome = Some(git_command_outcome_from_raw(&status_raw));
    }
    let (stdout, stderr, ok) =
        status_raw
            .map_err(map_probe_error)
            .map_err(|err| CleanupOutcome::RemovalFailed {
                note: format!("Could not inspect worktree cleanliness: {err}"),
            })?;
    if !ok {
        return Err(CleanupOutcome::RemovalFailed {
            note: format!(
                "Could not inspect worktree cleanliness: {}",
                concise_stderr(&stderr, "git status failed")
            ),
        });
    }
    #[cfg(test)]
    CleanupDiagnosticTrace::set_stage(trace, CleanupSubstage::ParseStatus);
    let entries = parse_porcelain_z(&stdout).map_err(|err| CleanupOutcome::RemovalFailed {
        note: err.to_string(),
    })?;
    #[cfg(test)]
    if let Some(trace) = trace.as_deref_mut() {
        trace.status_entries_count = Some(entries.len());
    }
    Ok(entries)
}

struct DirtyEntryClassifier<'a> {
    canonical_root: &'a Path,
    repo: &'a git2::Repository,
    index: &'a git2::Index,
    verified_hooks: &'a HashSet<String>,
    verified_cache_dirs: std::collections::HashMap<String, bool>,
}

impl<'a> DirtyEntryClassifier<'a> {
    fn is_ignored_entry_clean(&mut self, path: &str) -> bool {
        if self.verified_hooks.contains(path) {
            return true;
        }
        if let Some(cache_dir_rel) = allowlisted_cache_dir_prefix(path) {
            let allowed = *self
                .verified_cache_dirs
                .entry(cache_dir_rel.clone())
                .or_insert_with(|| {
                    is_verified_ignored_cache_dir(
                        self.canonical_root,
                        self.repo,
                        self.index,
                        &cache_dir_rel,
                    )
                });
            if allowed {
                return true;
            }
        }
        path.ends_with('/')
            && ignored_dir_only_contains_managed_hooks_or_cache(
                self.canonical_root,
                self.repo,
                self.index,
                path,
                self.verified_hooks,
            )
    }

    fn is_dirty(&mut self, xy: &str, raw_path: &str) -> bool {
        let path = raw_path.replace('\\', "/");
        match xy {
            "??" => {
                !(self.verified_hooks.contains(&path)
                    || (path.ends_with('/')
                        && untracked_dir_only_contains_verified_hooks(
                            self.canonical_root,
                            &path,
                            self.verified_hooks,
                        )))
            }
            "!!" => !self.is_ignored_entry_clean(&path),
            // Any tracked modification (M, A, D, R, C, U, etc.) is always dirty.
            _ => true,
        }
    }
}

fn count_dirty_worktree_entries(
    canonical_root: &Path,
    entries: &[(String, String)],
    verified_hooks: &HashSet<String>,
) -> Result<usize, String> {
    let repo = git2::Repository::open(canonical_root)
        .map_err(|err| format!("Could not open managed worktree repository: {err}"))?;
    let index = repo
        .index()
        .map_err(|err| format!("Could not open managed worktree Git index: {err}"))?;
    let mut classifier = DirtyEntryClassifier {
        canonical_root,
        repo: &repo,
        index: &index,
        verified_hooks,
        verified_cache_dirs: std::collections::HashMap::new(),
    };
    let dirty_count = entries
        .iter()
        .filter(|(xy, raw_path)| classifier.is_dirty(xy, raw_path))
        .count();
    Ok(dirty_count)
}

fn remove_one_verified_hook(
    hook_path: PathBuf,
    expected_sha: &str,
) -> Result<Option<RemovedManagedHook>, CleanupOutcome> {
    let Ok(meta) = fs::symlink_metadata(&hook_path) else {
        return Ok(None);
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(CleanupOutcome::RetainedDirty {
            note: "Managed hook file changed before removal; worktree kept intact.".into(),
        });
    }
    let permissions = meta.permissions();
    let bytes = fs::read(&hook_path).map_err(|_| CleanupOutcome::RemovalFailed {
        note: "Could not re-verify managed hook file before removal.".into(),
    })?;
    if hex::encode(Sha256::digest(&bytes)) != expected_sha {
        return Err(CleanupOutcome::RetainedDirty {
            note: "Managed hook file changed before removal; worktree kept intact.".into(),
        });
    }
    match fs::remove_file(&hook_path) {
        Ok(()) => Ok(Some((hook_path, bytes, permissions))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(CleanupOutcome::RemovalFailed {
            note: format!("Could not remove managed hook file: {err}"),
        }),
    }
}

fn delete_verified_managed_hooks(
    canonical_root: &Path,
    hooks_to_delete: Vec<(PathBuf, String)>,
) -> Result<Vec<RemovedManagedHook>, CleanupOutcome> {
    let mut removed_hooks: Vec<RemovedManagedHook> = Vec::new();
    for (hook_path, expected_sha) in hooks_to_delete {
        match remove_one_verified_hook(hook_path, &expected_sha) {
            Ok(Some(removed)) => removed_hooks.push(removed),
            Ok(None) => {}
            Err(outcome) => {
                let _ = restore_removed_managed_hooks(canonical_root, &removed_hooks);
                return Err(outcome);
            }
        }
    }
    Ok(removed_hooks)
}

async fn run_git_worktree_remove(
    workspace_path: &Path,
    root_str: &str,
    custody: RemovalCustody,
    #[cfg(test)] git_remove_behavior: CleanupGitRemoveBehavior,
) -> Result<(Vec<u8>, Vec<u8>, bool), ProbeError> {
    #[cfg(test)]
    {
        match git_remove_behavior {
            CleanupGitRemoveBehavior::Real => {
                run_git_raw_with_custody(
                    workspace_path,
                    &["worktree", "remove", "--", root_str],
                    GIT_WORKTREE_CLEANUP_TIMEOUT,
                    custody,
                )
                .await
            }
            CleanupGitRemoveBehavior::InjectProbeError(err) => Err(err),
        }
    }
    #[cfg(not(test))]
    {
        run_git_raw_with_custody(
            workspace_path,
            &["worktree", "remove", "--", root_str],
            GIT_WORKTREE_CLEANUP_TIMEOUT,
            custody,
        )
        .await
    }
}

fn format_git_worktree_remove_failure(
    git_remove_raw: Result<(Vec<u8>, Vec<u8>, bool), ProbeError>,
) -> Option<String> {
    match git_remove_raw.map_err(map_probe_error) {
        Ok((_, _, true)) => None,
        Ok((_, stderr, false)) => Some(format!(
            "Failed to remove managed worktree: {}",
            concise_stderr(&stderr, "git worktree remove failed")
        )),
        Err(err) => Some(format!("Failed to remove managed worktree: {err}")),
    }
}

async fn handle_git_worktree_remove_failure(
    canonical_root: &Path,
    mut note: String,
    removed_hooks: Vec<RemovedManagedHook>,
    custody: RemovalCustody,
    #[cfg(test)] trace: &mut Option<&mut CleanupDiagnosticTrace>,
) -> CleanupOutcome {
    if !removed_hooks.is_empty() {
        #[cfg(test)]
        let restore_hooks_started = std::time::Instant::now();
        let restore_root = canonical_root.to_path_buf();
        let restore_result = tokio::task::spawn_blocking(move || {
            let _custody = custody;
            restore_removed_managed_hooks(&restore_root, &removed_hooks)
        })
        .await;
        #[cfg(test)]
        if let Some(trace) = trace.as_deref_mut() {
            trace.restore_hooks_ms = Some(elapsed_ms(restore_hooks_started));
            trace.restore_hooks_ok = Some(matches!(restore_result, Ok(Ok(()))));
        }
        match restore_result {
            Ok(Ok(())) => {}
            Ok(Err(restore_err)) => {
                note.push_str(&format!(
                    " (additionally failed to restore managed hooks: {restore_err})"
                ));
            }
            Err(join_err) => {
                note.push_str(&format!(
                    " (additionally failed to restore managed hooks: {join_err})"
                ));
            }
        }
    }
    CleanupOutcome::RemovalFailed { note }
}

async fn run_pre_status_check_stage(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    record: &ManagedWorktreeRecord,
    #[cfg(test)] trace: &mut Option<&mut CleanupDiagnosticTrace>,
) -> PreStatusCheck {
    #[cfg(test)]
    let pre_status_started =
        CleanupDiagnosticTrace::enter_stage(trace, CleanupSubstage::PreStatusCheck);
    let check_base = worktrees_base_root.to_path_buf();
    let check_workspace = workspace_path.to_path_buf();
    let check_record = record.clone();
    let pre_check_result = tokio::task::spawn_blocking(move || {
        run_pre_status_check(&check_base, &check_workspace, &check_record)
    })
    .await;
    #[cfg(test)]
    if let Some(trace) = trace.as_deref_mut() {
        trace.pre_status_ms = Some(elapsed_ms(pre_status_started));
    }
    match pre_check_result {
        Ok(res) => res,
        Err(err) => PreStatusCheck::EarlyOutcome(CleanupOutcome::RemovalFailed {
            note: format!("Managed worktree inspection task failed: {err}"),
        }),
    }
}

async fn classify_dirty_worktree_entries_stage(
    canonical_root: &Path,
    entries: Vec<(String, String)>,
    verified_hooks: HashSet<String>,
    #[cfg(test)] trace: &mut Option<&mut CleanupDiagnosticTrace>,
) -> Result<(), CleanupOutcome> {
    #[cfg(test)]
    let classify_started =
        CleanupDiagnosticTrace::enter_stage(trace, CleanupSubstage::DirtyClassification);
    let classify_root = canonical_root.to_path_buf();
    let dirty_count_result = tokio::task::spawn_blocking(move || {
        count_dirty_worktree_entries(&classify_root, &entries, &verified_hooks)
    })
    .await;
    #[cfg(test)]
    if let Some(trace) = trace.as_deref_mut() {
        trace.dirty_classification_ms = Some(elapsed_ms(classify_started));
    }
    let dirty_count = match dirty_count_result {
        Ok(Ok(count)) => count,
        Ok(Err(note)) => return Err(CleanupOutcome::RemovalFailed { note }),
        Err(err) => {
            return Err(CleanupOutcome::RemovalFailed {
                note: format!("Managed worktree classification task failed: {err}"),
            });
        }
    };
    #[cfg(test)]
    if let Some(trace) = trace.as_deref_mut() {
        trace.dirty_count = Some(dirty_count);
    }
    if dirty_count > 0 {
        let noun = if dirty_count == 1 { "item" } else { "items" };
        return Err(CleanupOutcome::RetainedDirty {
            note: format!(
                "Worktree has {dirty_count} uncommitted or local {noun}; left intact on disk."
            ),
        });
    }
    Ok(())
}

async fn delete_verified_managed_hooks_stage(
    canonical_root: &Path,
    hooks_to_delete: Vec<(PathBuf, String)>,
    custody: RemovalCustody,
    #[cfg(test)] trace: &mut Option<&mut CleanupDiagnosticTrace>,
) -> Result<Vec<RemovedManagedHook>, CleanupOutcome> {
    // Clean: delete exact-matching managedHookFiles after final SHA-256 check,
    // retaining their verified bytes so they are restored intact if
    // `git worktree remove` fails (e.g., on a locked worktree).
    #[cfg(test)]
    let delete_hooks_started =
        CleanupDiagnosticTrace::enter_stage(trace, CleanupSubstage::DeleteManagedHooks);
    let delete_root = canonical_root.to_path_buf();
    let delete_outcome = tokio::task::spawn_blocking(move || {
        let _custody = custody;
        delete_verified_managed_hooks(&delete_root, hooks_to_delete)
    })
    .await;
    #[cfg(test)]
    if let Some(trace) = trace.as_deref_mut() {
        trace.delete_hooks_ms = Some(elapsed_ms(delete_hooks_started));
    }
    match delete_outcome {
        Ok(Ok(removed)) => Ok(removed),
        Ok(Err(early)) => Err(early),
        Err(err) => Err(CleanupOutcome::RemovalFailed {
            note: format!("Hook cleanup task failed: {err}"),
        }),
    }
}

async fn inspect_and_remove_managed_worktree_in_body(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    record: &ManagedWorktreeRecord,
    custody: RemovalCustody,
    #[cfg(test)] mut trace: Option<&mut CleanupDiagnosticTrace>,
    #[cfg(test)] git_remove_behavior: CleanupGitRemoveBehavior,
) -> CleanupOutcome {
    if record.cleanup_status == ManagedWorktreeCleanupStatus::Removed {
        #[cfg(test)]
        CleanupDiagnosticTrace::set_stage(&mut trace, CleanupSubstage::Completed);
        return CleanupOutcome::Removed;
    }

    let pre_check = run_pre_status_check_stage(
        worktrees_base_root,
        workspace_path,
        record,
        #[cfg(test)]
        &mut trace,
    )
    .await;

    let (canonical_root, hooks) = match pre_check {
        PreStatusCheck::EarlyOutcome(outcome) => return outcome,
        PreStatusCheck::NeedPrune => {
            return prune_missing_managed_worktree(
                workspace_path,
                custody.clone(),
                #[cfg(test)]
                &mut trace,
            )
            .await;
        }
        PreStatusCheck::Ready {
            canonical_root,
            hooks,
        } => (canonical_root, hooks),
    };

    let entries = match capture_worktree_status_entries(
        &canonical_root,
        custody.clone(),
        #[cfg(test)]
        &mut trace,
    )
    .await
    {
        Ok(entries) => entries,
        Err(outcome) => return outcome,
    };

    if let Err(outcome) = classify_dirty_worktree_entries_stage(
        &canonical_root,
        entries,
        hooks.verified_hooks,
        #[cfg(test)]
        &mut trace,
    )
    .await
    {
        return outcome;
    }

    let removed_hooks = match delete_verified_managed_hooks_stage(
        &canonical_root,
        hooks.hooks_to_delete,
        custody.clone(),
        #[cfg(test)]
        &mut trace,
    )
    .await
    {
        Ok(removed) => removed,
        Err(outcome) => return outcome,
    };

    #[cfg(test)]
    let git_remove_started =
        CleanupDiagnosticTrace::enter_stage(&mut trace, CleanupSubstage::GitWorktreeRemove);
    let root_str = git_cli_path(&canonical_root).to_string_lossy().into_owned();
    let git_remove_raw = run_git_worktree_remove(
        workspace_path,
        &root_str,
        custody.clone(),
        #[cfg(test)]
        git_remove_behavior,
    )
    .await;
    #[cfg(test)]
    if let Some(trace) = trace.as_deref_mut() {
        trace.git_remove_ms = Some(elapsed_ms(git_remove_started));
        trace.git_remove_outcome = Some(git_command_outcome_from_raw(&git_remove_raw));
    }
    if let Some(note) = format_git_worktree_remove_failure(git_remove_raw) {
        return handle_git_worktree_remove_failure(
            &canonical_root,
            note,
            removed_hooks,
            custody.clone(),
            #[cfg(test)]
            &mut trace,
        )
        .await;
    }

    // Best-effort cleanup of empty <workspace-hash> parent directory.
    #[cfg(test)]
    CleanupDiagnosticTrace::set_stage(&mut trace, CleanupSubstage::ParentDirCleanup);
    if let Some(parent) = canonical_root.parent() {
        let _ = fs::remove_dir(parent);
    }

    #[cfg(test)]
    CleanupDiagnosticTrace::set_stage(&mut trace, CleanupSubstage::Completed);
    CleanupOutcome::Removed
}

/// Clean-only rollback used ONLY on synchronous pre-record failure or
/// asynchronous `publish_startup_failure`. Removes the worktree cleanly and
/// deletes `record.branch` ONLY if `refs/heads/<branch>` still points to
/// `base_oid` and is not checked out in the primary workspace.
pub(crate) async fn rollback_unused_worktree(
    workspace_path: &Path,
    record: &ManagedWorktreeRecord,
    base_oid: &str,
    custody: Arc<crate::git_changes_owner::ManagedRemovalGuard>,
) -> CleanupOutcome {
    let Some(base_root) = orkworks_worktrees_root() else {
        return CleanupOutcome::RemovalFailed {
            note: "Could not resolve home directory for managed worktree rollback.".into(),
        };
    };
    rollback_unused_worktree_with_custody(
        &base_root,
        workspace_path,
        record,
        base_oid,
        Some(custody),
    )
    .await
}

pub(crate) async fn rollback_unused_worktree_in(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    record: &ManagedWorktreeRecord,
    base_oid: &str,
) -> CleanupOutcome {
    rollback_unused_worktree_with_custody(
        worktrees_base_root,
        workspace_path,
        record,
        base_oid,
        None,
    )
    .await
}

async fn rollback_unused_worktree_with_custody(
    worktrees_base_root: &Path,
    workspace_path: &Path,
    record: &ManagedWorktreeRecord,
    base_oid: &str,
    custody: RemovalCustody,
) -> CleanupOutcome {
    let outcome = inspect_and_remove_managed_worktree_with_custody(
        worktrees_base_root,
        workspace_path,
        record,
        custody.clone(),
    )
    .await;
    if outcome == CleanupOutcome::Removed {
        let ws = workspace_path.to_path_buf();
        let branch = record.branch.clone();
        let oid = base_oid.to_owned();
        let _ = tokio::task::spawn_blocking(move || {
            let _custody = custody;
            delete_unused_branch_if_at_base(&ws, &branch, &oid)
        })
        .await;
    }
    outcome
}

fn delete_unused_branch_if_at_base(
    workspace_path: &Path,
    branch_name: &str,
    base_oid_hex: &str,
) -> Result<(), ManagedWorktreeError> {
    let expected_oid = git2::Oid::from_str(base_oid_hex)
        .map_err(|_| ManagedWorktreeError::BadRequest("Invalid base OID.".into()))?;
    let repo = git2::Repository::discover(workspace_path)
        .map_err(|err| ManagedWorktreeError::Git(err.to_string()))?;
    let full_ref = format!("refs/heads/{branch_name}");
    if repo
        .head()
        .ok()
        .and_then(|head| head.name().map(str::to_owned))
        .as_deref()
        == Some(full_ref.as_str())
    {
        return Ok(());
    }
    let Ok(mut branch) = repo.find_branch(branch_name, git2::BranchType::Local) else {
        return Ok(());
    };
    if branch.get().peel_to_commit().ok().map(|commit| commit.id()) == Some(expected_oid) {
        let _ = branch.delete();
    }
    Ok(())
}

/// Checks whether a candidate path is equal to or nested inside `managed_root`.
pub(crate) fn path_inside_managed_root(candidate: &Path, managed_root: &Path) -> bool {
    if candidate == managed_root || candidate.starts_with(managed_root) {
        return true;
    }
    if let (Ok(c_cand), Ok(c_root)) = (fs::canonicalize(candidate), fs::canonicalize(managed_root))
    {
        return c_cand == c_root || c_cand.starts_with(&c_root);
    }
    false
}

/// Returns `true` if any other live non-terminal session in `sessions` /
/// `session_pids` has its launch `cwd`, reported `cwd`, or
/// `worktreeBinding.root` pointing inside `managed_root`.
pub(crate) fn other_live_session_uses_worktree(
    exclude_session_id: &str,
    managed_root: &Path,
    sessions: &std::collections::HashMap<String, crate::SessionHandle>,
    session_pids: &std::collections::HashMap<String, u32>,
    reported_cwds: &std::collections::HashMap<String, String>,
) -> bool {
    for (other_id, handle) in sessions {
        if other_id == exclude_session_id {
            continue;
        }
        let other_closed = crate::session_application::session_actions::runtime_closed(
            Some(handle),
            session_pids.contains_key(other_id),
        );
        if other_closed {
            continue;
        }
        let binding_root = handle
            .info
            .worktree_binding
            .as_ref()
            .map(|binding| binding.root.as_str());
        let reported_cwd = reported_cwds.get(other_id).map(String::as_str);
        if [Some(handle.info.cwd.as_str()), binding_root, reported_cwd]
            .into_iter()
            .flatten()
            .any(|candidate| path_inside_managed_root(Path::new(candidate), managed_root))
        {
            return true;
        }
    }
    false
}

// Bound once, only by the exact high-level integration fixture's child.
// Never change the OS home resolver or share a root across ordinary tests.
#[cfg(test)]
static MANAGED_FIXTURE_HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

#[cfg(test)]
pub(crate) fn managed_fixture_home() -> Option<&'static Path> {
    MANAGED_FIXTURE_HOME.get().map(PathBuf::as_path)
}

#[cfg(test)]
/// Run only this fixture in an exact-test process with private Git and
/// HOME state. Its synthetic repository and reporter roots are never
/// resolved through the installation's managed-worktree directory.
async fn isolated_managed_fixture_root(test: &str, integration: bool) -> Option<PathBuf> {
    use crate::test_support::FakeHome;

    let module = if integration {
        "managed_worktree::integration_tests"
    } else {
        "managed_worktree::tests"
    };
    let name = format!("{module}::{test}");
    const CHILD: &str = "ORKWORKS_MANAGED_HOOK_FIXTURE_CHILD";
    const RESTORED: &str = "managed worktree fixture home restored";
    const PREFIX: &str = "orkworks-managed-hook-";
    if let Some(child_test) = std::env::var_os(CHILD) {
        assert_eq!(child_test, name.as_str());
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(home.parent(), Some(std::env::temp_dir().as_path()));
        assert!(home
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(PREFIX));
        let unrelated = tempfile::tempdir().unwrap();
        let failure = std::panic::catch_unwind(|| {
            let _home = FakeHome::set(unrelated.path());
            panic!("intentional unrelated managed hook fixture failure");
        });
        assert_eq!(
            failure.unwrap_err().downcast_ref::<&str>().copied(),
            Some("intentional unrelated managed hook fixture failure")
        );
        assert_eq!(std::env::var_os("HOME").as_deref(), Some(home.as_os_str()));

        // libgit2 does not honor all Git CLI configuration variables.
        // SAFETY: this exact-test child has no other tests or Git callers;
        // this runs before opening a repository or starting Git work.
        for level in [
            git2::ConfigLevel::System,
            git2::ConfigLevel::Global,
            git2::ConfigLevel::XDG,
            git2::ConfigLevel::ProgramData,
        ] {
            unsafe { git2::opts::set_search_path(level, &home.join("empty-git")) }.unwrap();
        }
        // Scope the root binding to these exact high-level test children.
        // The low-level cases continue to pass their explicit roots directly.
        if integration {
            MANAGED_FIXTURE_HOME.set(home.clone()).unwrap();
            assert_eq!(
                crate::workspace_runtime::orkworks_worktrees_root(),
                Some(home.join(".orkworks/worktrees"))
            );
            let reporters = crate::harness_integration_application::reporter_assets().unwrap();
            assert_eq!(reporters.stable_dir, home.join(".orkworks/hook-scripts"));
            assert_eq!(
                crate::harness::integration::default_reporter_path(),
                Some(
                    reporters.stable_dir.join(
                        crate::harness::integrations::ReporterPlatform::current().asset_name()
                    )
                )
            );
        }
        println!("{RESTORED}");
        return Some(home);
    }

    let home = tempfile::Builder::new().prefix(PREFIX).tempdir().unwrap();
    let empty = home.path().join("empty-git");
    fs::create_dir(&empty).unwrap();
    let config = home.path().join("empty.gitconfig");
    fs::write(&config, "").unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    // No inherited repository routing, Git config overrides or hooks.
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            command.env_remove(key);
        }
    }
    command
        .args(["--exact", &name, "--nocapture"])
        .current_dir(home.path())
        .env(CHILD, &name)
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join("xdg"))
        .env("GIT_CONFIG_GLOBAL", &config)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TEMPLATE_DIR", &empty)
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "core.hooksPath")
        .env("GIT_CONFIG_VALUE_0", &empty);
    #[cfg(windows)]
    command
        .env("USERPROFILE", home.path())
        .env("APPDATA", home.path().join("appdata"))
        .env("LOCALAPPDATA", home.path().join("localappdata"))
        .env_remove("HOMEDRIVE")
        .env_remove("HOMEPATH");

    // The outer deadline bounds the fixture process. On Unix, inner Git
    // probes use their own process groups and deadlines; an abrupt outer
    // termination cannot guarantee cleanup of those separate groups.
    let service = probe_process::ProbeService::new().unwrap();
    let (output, ok) = service
        .run_allowing_failure(
            &mut command,
            ProbePolicy {
                max_bytes: MAX_GIT_OUTPUT_BYTES,
                reject_overflow: true,
                require_success: false,
            },
            Duration::from_secs(180),
        )
        .await
        .expect("bounded exact managed worktree child");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let restored = stdout.contains(RESTORED);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let poisoned = stderr.contains("PoisonError");
    // Keep only a numeric source location, never raw child stderr or paths.
    let fixture_line = stderr
        .lines()
        .filter_map(|line| {
            let (_, location) = line.rsplit_once("managed_worktree_tests.rs:")?;
            location.split(':').next()?.parse::<u32>().ok()
        })
        .last();
    assert!(
        ok && restored && stdout.contains("test result: ok. 1 passed; 0 failed;"),
        "isolated managed worktree fixture {test} failed (home restored: {restored}, poison error: {poisoned}, fixture line: {fixture_line:?})"
    );
    None
}

#[cfg(test)]
#[path = "managed_worktree_tests.rs"]
mod integration_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::integrations::ReporterPlatform;

    fn init_git_repo_with_commit(dir: &Path, initial_branch: &str) -> git2::Oid {
        let repo = git2::Repository::init(dir).unwrap();
        let mut config = repo.config().unwrap();
        config.set_str("user.name", "OrkWorks Test").unwrap();
        config
            .set_str("user.email", "test@example.invalid")
            .unwrap();
        // Isolate test repos from any host-level `~/.config/git/ignore` cached by libgit2.
        let empty_excludes = repo.path().join("empty-excludes");
        fs::write(&empty_excludes, "").unwrap();
        config
            .set_str("core.excludesFile", &empty_excludes.to_string_lossy())
            .unwrap();
        fs::write(dir.join("README.md"), "# Test repo\n").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("README.md")).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
        let oid = repo
            .commit(
                Some(&format!("refs/heads/{initial_branch}")),
                &sig,
                &sig,
                "initial commit",
                &tree,
                &[],
            )
            .unwrap();
        repo.set_head(&format!("refs/heads/{initial_branch}"))
            .unwrap();
        oid
    }

    fn make_reporter_assets(root: &Path) -> ReporterAssetResolver {
        let source_dir = root.join("source-scripts");
        let stable_dir = root.join(".orkworks").join("hook-scripts");
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(
            source_dir.join(ReporterPlatform::Posix.asset_name()),
            "#!/bin/sh\nexit 0\n",
        )
        .unwrap();
        fs::write(
            source_dir.join(ReporterPlatform::WindowsPowerShell.asset_name()),
            "exit 0\n",
        )
        .unwrap();
        fs::write(
            source_dir.join("session-metadata.py"),
            include_bytes!("../scripts/session-metadata.py"),
        )
        .unwrap();
        ReporterAssetResolver {
            source_dir,
            stable_dir,
        }
    }

    #[test]
    fn list_workspace_branches_classifies_non_git_bare_and_unborn() {
        let non_git = tempfile::tempdir().unwrap();
        let resp = list_workspace_branches(non_git.path());
        assert!(!resp.eligible);
        assert_eq!(
            resp.reason,
            Some(WorkspaceGitBranchIneligibleReason::NonGit)
        );
        assert!(resp.refs.is_empty());

        let bare = tempfile::tempdir().unwrap();
        git2::Repository::init_bare(bare.path()).unwrap();
        let resp = list_workspace_branches(bare.path());
        assert!(!resp.eligible);
        assert_eq!(resp.reason, Some(WorkspaceGitBranchIneligibleReason::Bare));

        let unborn = tempfile::tempdir().unwrap();
        git2::Repository::init(unborn.path()).unwrap();
        let resp = list_workspace_branches(unborn.path());
        assert!(!resp.eligible);
        assert_eq!(
            resp.reason,
            Some(WorkspaceGitBranchIneligibleReason::Unborn)
        );
    }

    #[test]
    fn list_workspace_branches_excludes_symbolic_remote_head_and_follows_default_precedence() {
        let dir = tempfile::tempdir().unwrap();
        let oid = init_git_repo_with_commit(dir.path(), "feature");
        let repo = git2::Repository::open(dir.path()).unwrap();
        let commit = repo.find_commit(oid).unwrap();

        // Only `feature` exists -> current branch wins.
        let resp = list_workspace_branches(dir.path());
        assert!(resp.eligible);
        assert_eq!(resp.default_ref.as_deref(), Some("feature"));

        // Add local `master` -> local master wins over current `feature`.
        repo.branch("master", &commit, false).unwrap();
        let resp = list_workspace_branches(dir.path());
        assert_eq!(resp.default_ref.as_deref(), Some("master"));

        // Add local `main` -> local main wins over local master.
        repo.branch("main", &commit, false).unwrap();
        let resp = list_workspace_branches(dir.path());
        assert_eq!(resp.default_ref.as_deref(), Some("main"));

        // Add remote `origin/master` -> wins over local `main`.
        repo.reference("refs/remotes/origin/master", oid, true, "test")
            .unwrap();
        let resp = list_workspace_branches(dir.path());
        assert_eq!(resp.default_ref.as_deref(), Some("origin/master"));

        // Add remote `origin/main` -> wins over `origin/master`.
        repo.reference("refs/remotes/origin/main", oid, true, "test")
            .unwrap();
        let resp = list_workspace_branches(dir.path());
        assert_eq!(resp.default_ref.as_deref(), Some("origin/main"));

        // Add remote `origin/trunk` + symbolic `refs/remotes/origin/HEAD` -> wins over all,
        // and `origin/HEAD` is excluded from refs!
        repo.reference("refs/remotes/origin/trunk", oid, true, "test")
            .unwrap();
        repo.reference_symbolic(
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/trunk",
            true,
            "test",
        )
        .unwrap();
        let resp = list_workspace_branches(dir.path());
        assert_eq!(resp.default_ref.as_deref(), Some("origin/trunk"));
        assert!(
            !resp.refs.iter().any(|r| r.name == "origin/HEAD"),
            "symbolic origin/HEAD must be excluded"
        );
        assert!(resp
            .refs
            .iter()
            .any(|r| r.name == "origin/trunk" && r.kind == WorkspaceGitRefKind::Remote));

        // Detached HEAD is listed when detached.
        repo.set_head_detached(oid).unwrap();
        let resp = list_workspace_branches(dir.path());
        assert!(resp
            .refs
            .iter()
            .any(|r| r.name == "HEAD" && r.kind == WorkspaceGitRefKind::DetachedHead));
    }

    #[test]
    fn slugify_prompt_caps_length_and_sanitizes_characters() {
        assert_eq!(slugify_prompt(None), "");
        assert_eq!(slugify_prompt(Some("   !!!   ")), "");
        assert_eq!(
            slugify_prompt(Some("Fix Login Bug (#123) in Auth!")),
            "fix-login-bug-123-in-auth"
        );
        let long = slugify_prompt(Some(
            "implement a very long prompt description that exceeds thirty two characters easily",
        ));
        assert!(long.len() <= MAX_SLUG_LEN);
        assert!(!long.ends_with('-'));
    }

    #[tokio::test]
    async fn provision_creates_isolated_worktree_from_local_and_remote_refs_and_rolls_back() {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.path().join("worktrees");
        let oid = init_git_repo_with_commit(&workspace, "main");
        let repo = git2::Repository::open(&workspace).unwrap();
        repo.reference("refs/remotes/origin/main", oid, true, "test")
            .unwrap();

        let provisioned = provision_managed_worktree_in(
            &worktrees_root,
            &workspace,
            "origin/main",
            Some("Fix login flow"),
        )
        .await
        .unwrap();
        assert!(provisioned
            .record
            .branch
            .starts_with("orkworks/fix-login-flow-"));
        assert_eq!(provisioned.record.base_ref, "origin/main");
        assert_eq!(provisioned.base_oid, oid.to_string());
        let wt_root = PathBuf::from(&provisioned.record.root);
        assert!(wt_root.is_dir());
        assert!(wt_root.starts_with(git_cli_path(&fs::canonicalize(&worktrees_root).unwrap())));
        // Primary checkout remains untouched on `main`.
        assert_eq!(
            repo.head().unwrap().shorthand(),
            Some("main"),
            "primary checkout must stay on main"
        );

        // Rollback removes both the unused worktree and the unused branch ref.
        let rolled = rollback_unused_worktree_in(
            &worktrees_root,
            &workspace,
            &provisioned.record,
            &provisioned.base_oid,
        )
        .await;
        assert_eq!(rolled, CleanupOutcome::Removed);
        assert!(!wt_root.exists());
        assert!(repo
            .find_branch(&provisioned.record.branch, git2::BranchType::Local)
            .is_err());
    }

    #[tokio::test]
    async fn hook_reconciliation_installs_ignored_hooks_and_degrades_on_unignored_or_tracked() {
        let Some(tmp) = isolated_managed_fixture_root(
            "hook_reconciliation_installs_ignored_hooks_and_degrades_on_unignored_or_tracked",
            false,
        )
        .await
        else {
            return;
        };
        let workspace = tmp.as_path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.as_path().join("worktrees");
        let assets = make_reporter_assets(tmp.as_path());

        // Commit `.gitignore` ignoring `.claude/settings.local.json`.
        init_git_repo_with_commit(&workspace, "main");
        let repo = git2::Repository::open(&workspace).unwrap();
        fs::write(
            workspace.join(".gitignore"),
            ".claude/settings.local.json\n",
        )
        .unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(".gitignore")).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let head_commit = repo.head().unwrap().peel_to_commit().unwrap();
        let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
        let ignored_oid = repo
            .commit(
                Some("refs/heads/main"),
                &sig,
                &sig,
                "ignore claude local settings",
                &tree,
                &[&head_commit],
            )
            .unwrap();

        // Also create a second branch `no-ignore` without `.gitignore` ignoring Claude settings.
        repo.branch("no-ignore", &head_commit, false).unwrap();

        // Install Claude hook in parent workspace.
        let parent_ctx = IntegrationContext {
            workspace: &workspace,
            workspace_metadata: None,
            orkworks_root: &tmp.as_path().join(".orkworks"),
            enabled: true,
            detected_tool: None,
            reporter_assets: &assets,
        };
        integration_handler(&IntegrationBinding::Claude)
            .install(&parent_ctx)
            .unwrap();

        // 1) Branch WITH gitignore -> reconciles cleanly and records SHA-256.
        let provisioned =
            provision_managed_worktree_in(&worktrees_root, &workspace, "main", Some("claude task"))
                .await
                .unwrap();
        assert_eq!(provisioned.base_oid, ignored_oid.to_string());
        let wt_path = PathBuf::from(&provisioned.record.root);
        let reconciled = reconcile_worktree_hooks(
            &workspace,
            &wt_path,
            &IntegrationBinding::Claude,
            true,
            &tmp.as_path().join(".orkworks"),
            &assets,
        )
        .unwrap();
        assert!(reconciled.hook_note.is_none());
        assert_eq!(reconciled.managed_hook_files.len(), 1);
        assert_eq!(
            reconciled.managed_hook_files[0].relative_path,
            ".claude/settings.local.json"
        );
        assert!(wt_path.join(".claude/settings.local.json").is_file());

        // Cleanup treats exact-matching managed hook file as clean and removes the worktree!
        let mut rec = provisioned.record.clone();
        rec.managed_hook_files = reconciled.managed_hook_files.clone();
        assert_eq!(
            inspect_and_remove_managed_worktree_in(&worktrees_root, &workspace, &rec).await,
            CleanupOutcome::Removed
        );
        assert!(!wt_path.exists());
        // Archive cleanup preserves the branch!
        assert!(repo
            .find_branch(&rec.branch, git2::BranchType::Local)
            .is_ok());

        // 2) Branch WITHOUT gitignore -> degrades gracefully with hook_note and writes NOTHING.
        let prov_no_ignore = provision_managed_worktree_in(
            &worktrees_root,
            &workspace,
            "no-ignore",
            Some("degraded task"),
        )
        .await
        .unwrap();
        let wt2 = PathBuf::from(&prov_no_ignore.record.root);
        let degraded = reconcile_worktree_hooks(
            &workspace,
            &wt2,
            &IntegrationBinding::Claude,
            true,
            &tmp.as_path().join(".orkworks"),
            &assets,
        )
        .unwrap();
        assert!(degraded.managed_hook_files.is_empty());
        assert!(degraded.hook_note.is_some());
        assert!(!wt2.join(".claude/settings.local.json").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tracked_codex_hook_is_reused_when_owned_and_degraded_without_editing_when_foreign() {
        let Some(tmp) = isolated_managed_fixture_root(
            "tracked_codex_hook_is_reused_when_owned_and_degraded_without_editing_when_foreign",
            false,
        )
        .await
        else {
            return;
        };
        let workspace = tmp.as_path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.as_path().join("worktrees");
        let assets = make_reporter_assets(tmp.as_path());

        init_git_repo_with_commit(&workspace, "main");
        let repo = git2::Repository::open(&workspace).unwrap();

        // Install Codex hook into tracked `.codex/hooks.json` on `main`.
        fs::create_dir_all(workspace.join(".codex")).unwrap();
        fs::write(workspace.join(".codex/hooks.json"), "{}\n").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(".codex/hooks.json")).unwrap();
        index.write().unwrap();

        let parent_ctx = IntegrationContext {
            workspace: &workspace,
            workspace_metadata: None,
            orkworks_root: &tmp.as_path().join(".orkworks"),
            enabled: true,
            detected_tool: None,
            reporter_assets: &assets,
        };
        integration_handler(&IntegrationBinding::Codex)
            .install(&parent_ctx)
            .unwrap();

        // Commit the OrkWorks-owned `.codex/hooks.json` on `main`.
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(".codex/hooks.json")).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
        let owned_oid = repo
            .commit(
                Some("refs/heads/main"),
                &sig,
                &sig,
                "commit owned codex hooks",
                &tree,
                &[&head],
            )
            .unwrap();

        // Create branch `foreign-hooks` where `.codex/hooks.json` is tracked WITHOUT OrkWorks entry.
        let foreign_blob = repo
            .blob(br#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo hi"}]}]}}"#)
            .unwrap();
        let mut codex_tb = repo.treebuilder(None).unwrap();
        codex_tb
            .insert("hooks.json", foreign_blob, 0o100644)
            .unwrap();
        let codex_tree_oid = codex_tb.write().unwrap();
        let mut root_tb = repo.treebuilder(Some(&head.tree().unwrap())).unwrap();
        root_tb.insert(".codex", codex_tree_oid, 0o040000).unwrap();
        let foreign_tree = repo.find_tree(root_tb.write().unwrap()).unwrap();
        let foreign_oid = repo
            .commit(
                Some("refs/heads/foreign-hooks"),
                &sig,
                &sig,
                "commit foreign codex hooks",
                &foreign_tree,
                &[&head],
            )
            .unwrap();
        assert_ne!(owned_oid, foreign_oid);

        // 1) Branch with tracked OrkWorks entry -> reused as-is, zero managedHookFiles, no hookNote.
        let prov1 =
            provision_managed_worktree_in(&worktrees_root, &workspace, "main", Some("codex"))
                .await
                .unwrap();
        let wt1 = PathBuf::from(&prov1.record.root);
        let rec1 = reconcile_worktree_hooks(
            &workspace,
            &wt1,
            &IntegrationBinding::Codex,
            true,
            &tmp.as_path().join(".orkworks"),
            &assets,
        )
        .unwrap();
        assert!(rec1.managed_hook_files.is_empty());
        assert!(rec1.hook_note.is_none());

        // 2) Branch with foreign tracked `.codex/hooks.json` -> NEVER edited, degrades with hookNote.
        let prov2 = provision_managed_worktree_in(
            &worktrees_root,
            &workspace,
            "foreign-hooks",
            Some("codex foreign"),
        )
        .await
        .unwrap();
        let wt2 = PathBuf::from(&prov2.record.root);
        let before = fs::read_to_string(wt2.join(".codex/hooks.json")).unwrap();
        let rec2 = reconcile_worktree_hooks(
            &workspace,
            &wt2,
            &IntegrationBinding::Codex,
            true,
            &tmp.as_path().join(".orkworks"),
            &assets,
        )
        .unwrap();
        assert!(rec2.managed_hook_files.is_empty());
        assert!(rec2.hook_note.is_some());
        assert_eq!(
            fs::read_to_string(wt2.join(".codex/hooks.json")).unwrap(),
            before,
            "tracked shared hooks file must never be mutated"
        );
    }

    #[tokio::test]
    async fn cleanup_protects_env_and_edited_hooks_but_allows_disposable_caches_and_prunes_missing()
    {
        let Some(tmp) = isolated_managed_fixture_root(
            "cleanup_protects_env_and_edited_hooks_but_allows_disposable_caches_and_prunes_missing",
            false,
        )
        .await
        else {
            return;
        };
        let workspace = tmp.as_path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.as_path().join("worktrees");
        let assets = make_reporter_assets(tmp.as_path());

        init_git_repo_with_commit(&workspace, "main");
        let repo = git2::Repository::open(&workspace).unwrap();
        fs::write(
            workspace.join(".gitignore"),
            ".claude/\n.env\nnode_modules/\ntarget/\n.vitepress/cache/\n",
        )
        .unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new(".gitignore")).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
        repo.commit(
            Some("refs/heads/main"),
            &sig,
            &sig,
            "gitignore rules",
            &tree,
            &[&head],
        )
        .unwrap();

        let parent_ctx = IntegrationContext {
            workspace: &workspace,
            workspace_metadata: None,
            orkworks_root: &tmp.as_path().join(".orkworks"),
            enabled: true,
            detected_tool: None,
            reporter_assets: &assets,
        };
        integration_handler(&IntegrationBinding::Claude)
            .install(&parent_ctx)
            .unwrap();

        let prov =
            provision_managed_worktree_in(&worktrees_root, &workspace, "main", Some("clean"))
                .await
                .unwrap();
        let wt = PathBuf::from(&prov.record.root);
        let reconciled = reconcile_worktree_hooks(
            &workspace,
            &wt,
            &IntegrationBinding::Claude,
            true,
            &tmp.as_path().join(".orkworks"),
            &assets,
        )
        .unwrap();
        let mut record = prov.record.clone();
        record.managed_hook_files = reconciled.managed_hook_files;

        // 1) Ignored `.env` MUST mark the worktree dirty!
        fs::write(wt.join(".env"), "SECRET=1\n").unwrap();
        assert!(matches!(
            inspect_and_remove_managed_worktree_in(&worktrees_root, &workspace, &record).await,
            CleanupOutcome::RetainedDirty { .. }
        ));
        assert!(wt.join(".env").is_file());
        fs::remove_file(wt.join(".env")).unwrap();

        // 2) Modified ignored hook file MUST mark the worktree dirty!
        let hook_file = wt.join(".claude/settings.local.json");
        let original_hook = fs::read(&hook_file).unwrap();
        fs::write(&hook_file, "{ \"custom\": true }\n").unwrap();
        assert!(matches!(
            inspect_and_remove_managed_worktree_in(&worktrees_root, &workspace, &record).await,
            CleanupOutcome::RetainedDirty { .. }
        ));
        fs::write(&hook_file, original_hook).unwrap();

        // 3) Extra ignored file inside ignored `.claude/` dir MUST mark the worktree dirty!
        fs::write(wt.join(".claude/notes.txt"), "private\n").unwrap();
        assert!(matches!(
            inspect_and_remove_managed_worktree_in(&worktrees_root, &workspace, &record).await,
            CleanupOutcome::RetainedDirty { .. }
        ));
        fs::remove_file(wt.join(".claude/notes.txt")).unwrap();

        // 4) Allowlisted disposable cache dirs (`node_modules/`, `target/`, `.vitepress/cache/`)
        //    plus exact-matching managed hook file MUST be classified clean and removed!
        fs::create_dir_all(wt.join("node_modules/pkg")).unwrap();
        fs::write(
            wt.join("node_modules/pkg/index.js"),
            "module.exports = 1;\n",
        )
        .unwrap();
        fs::create_dir_all(wt.join("target/debug")).unwrap();
        fs::write(wt.join("target/debug/bin"), "x").unwrap();
        fs::create_dir_all(wt.join(".vitepress/cache")).unwrap();
        fs::write(wt.join(".vitepress/cache/a"), "x").unwrap();

        assert_eq!(
            inspect_and_remove_managed_worktree_in(&worktrees_root, &workspace, &record).await,
            CleanupOutcome::Removed
        );
        assert!(!wt.exists());

        // 5) External deletion -> pruned and transitions to Removed.
        let prov2 =
            provision_managed_worktree_in(&worktrees_root, &workspace, "main", Some("external"))
                .await
                .unwrap();
        let wt2 = PathBuf::from(&prov2.record.root);
        fs::remove_dir_all(&wt2).unwrap();
        assert_eq!(
            inspect_and_remove_managed_worktree_in(&worktrees_root, &workspace, &prov2.record)
                .await,
            CleanupOutcome::Removed
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cleanup_refuses_symlink_escape_outside_managed_root() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.path().join("worktrees");
        init_git_repo_with_commit(&workspace, "main");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();

        let parent = worktrees_root.join(workspace_hash(&workspace));
        fs::create_dir_all(&parent).unwrap();
        let escaped_link = parent.join("abcdef123456");
        symlink(&outside, &escaped_link).unwrap();

        let forged = ManagedWorktreeRecord {
            root: escaped_link.to_string_lossy().into_owned(),
            common_dir: workspace.join(".git").to_string_lossy().into_owned(),
            branch: "orkworks/forged".into(),
            base_ref: "main".into(),
            cleanup_status: ManagedWorktreeCleanupStatus::Active,
            cleanup_note: None,
            hook_note: None,
            managed_hook_files: Vec::new(),
        };
        let outcome =
            inspect_and_remove_managed_worktree_in(&worktrees_root, &workspace, &forged).await;
        assert!(matches!(outcome, CleanupOutcome::RemovalFailed { .. }));
        assert!(outside.is_dir());
    }

    #[test]
    fn allowlisted_cache_path_only_matches_terminal_ignored_directories() {
        assert_eq!(
            allowlisted_cache_dir_prefix("target/").as_deref(),
            Some("target")
        );
        assert_eq!(
            allowlisted_cache_dir_prefix("crates/foo/target/debug/bin").as_deref(),
            Some("crates/foo/target")
        );
        assert_eq!(
            allowlisted_cache_dir_prefix("apps/desktop/node_modules/pkg/index.js").as_deref(),
            Some("apps/desktop/node_modules")
        );
        assert_eq!(
            allowlisted_cache_dir_prefix("docs/.vitepress/cache/a").as_deref(),
            Some("docs/.vitepress/cache")
        );
        assert_eq!(allowlisted_cache_dir_prefix("target"), None);
        assert_eq!(allowlisted_cache_dir_prefix("scripts/dist"), None);
        assert_eq!(allowlisted_cache_dir_prefix("src/target/.env"), None);
        assert_eq!(allowlisted_cache_dir_prefix("target/.env.local"), None);
        assert_eq!(allowlisted_cache_dir_prefix(".env"), None);
    }

    #[tokio::test]
    async fn cleanup_protects_ignored_file_named_target_and_ignored_file_inside_tracked_target_dir()
    {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.path().join("worktrees");
        init_git_repo_with_commit(&workspace, "main");
        fs::create_dir_all(workspace.join("src/target")).unwrap();
        fs::write(workspace.join("src/target/mod.rs"), "pub fn ok() {}\n").unwrap();
        fs::write(workspace.join(".gitignore"), "scripts/dist\n*.secret\n").unwrap();
        {
            let repo = git2::Repository::open(&workspace).unwrap();
            let mut index = repo.index().unwrap();
            index.add_path(Path::new("src/target/mod.rs")).unwrap();
            index.add_path(Path::new(".gitignore")).unwrap();
            index.write().unwrap();
            let tree_id = index.write_tree().unwrap();
            let tree = repo.find_tree(tree_id).unwrap();
            let head = repo.head().unwrap().peel_to_commit().unwrap();
            let sig = git2::Signature::now("Test", "test@example.com").unwrap();
            repo.commit(
                Some("HEAD"),
                &sig,
                &sig,
                "track src/target",
                &tree,
                &[&head],
            )
            .unwrap();
        }

        let provisioned =
            provision_managed_worktree_in(&worktrees_root, &workspace, "main", Some("tracked dir"))
                .await
                .unwrap();
        let wt = PathBuf::from(&provisioned.record.root);

        // 1) Ignored regular file named `dist` under `scripts/` must retain worktree as dirty.
        fs::create_dir_all(wt.join("scripts")).unwrap();
        fs::write(wt.join("scripts/dist"), "not a cache dir\n").unwrap();
        assert!(matches!(
            inspect_and_remove_managed_worktree_in(
                &worktrees_root,
                &workspace,
                &provisioned.record
            )
            .await,
            CleanupOutcome::RetainedDirty { .. }
        ));
        fs::remove_file(wt.join("scripts/dist")).unwrap();

        // 2) Ignored file inside a TRACKED `src/target/` directory must retain worktree as dirty.
        fs::write(wt.join("src/target/local.secret"), "secret\n").unwrap();
        assert!(matches!(
            inspect_and_remove_managed_worktree_in(
                &worktrees_root,
                &workspace,
                &provisioned.record
            )
            .await,
            CleanupOutcome::RetainedDirty { .. }
        ));
        fs::remove_file(wt.join("src/target/local.secret")).unwrap();

        assert_eq!(
            inspect_and_remove_managed_worktree_in(
                &worktrees_root,
                &workspace,
                &provisioned.record
            )
            .await,
            CleanupOutcome::Removed
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cleanup_refuses_symlinked_worktrees_base_root() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        init_git_repo_with_commit(&workspace, "main");
        let real_base = tmp.path().join("real-worktrees");
        fs::create_dir_all(&real_base).unwrap();
        let symlink_base = tmp.path().join("symlink-worktrees");
        symlink(&real_base, &symlink_base).unwrap();

        let provisioned =
            provision_managed_worktree_in(&real_base, &workspace, "main", Some("symlink base"))
                .await
                .unwrap();
        let outcome =
            inspect_and_remove_managed_worktree_in(&symlink_base, &workspace, &provisioned.record)
                .await;
        assert!(matches!(outcome, CleanupOutcome::RemovalFailed { .. }));
        assert!(Path::new(&provisioned.record.root).is_dir());
    }

    #[tokio::test]
    async fn cleanup_does_not_delete_force_committed_managed_hook_file() {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.path().join("worktrees");
        init_git_repo_with_commit(&workspace, "main");
        fs::write(
            workspace.join(".gitignore"),
            ".claude/settings.local.json\n",
        )
        .unwrap();
        {
            let repo = git2::Repository::open(&workspace).unwrap();
            let mut index = repo.index().unwrap();
            index.add_path(Path::new(".gitignore")).unwrap();
            index.write().unwrap();
            let tree_id = index.write_tree().unwrap();
            let tree = repo.find_tree(tree_id).unwrap();
            let head = repo.head().unwrap().peel_to_commit().unwrap();
            let sig = git2::Signature::now("Test", "test@example.com").unwrap();
            repo.commit(Some("HEAD"), &sig, &sig, "ignore hook", &tree, &[&head])
                .unwrap();
        }

        let provisioned =
            provision_managed_worktree_in(&worktrees_root, &workspace, "main", Some("committed"))
                .await
                .unwrap();
        let wt = PathBuf::from(&provisioned.record.root);
        fs::create_dir_all(wt.join(".claude")).unwrap();
        let hook_bytes = br#"{"hooks":{}}"#;
        fs::write(wt.join(".claude/settings.local.json"), hook_bytes).unwrap();
        let hook_sha = hex::encode(Sha256::digest(hook_bytes));

        // Force-add and commit the managed hook file in the worktree.
        let repo = git2::Repository::open(&wt).unwrap();
        let mut index = repo.index().unwrap();
        index
            .add_path(Path::new(".claude/settings.local.json"))
            .unwrap();
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "commit hook", &tree, &[&head])
            .unwrap();
        drop(tree);
        drop(head);
        drop(repo);

        let mut record = provisioned.record.clone();
        record.managed_hook_files = vec![ManagedHookFileRecord {
            relative_path: ".claude/settings.local.json".into(),
            sha256: hook_sha,
        }];
        assert_eq!(
            inspect_and_remove_managed_worktree_in(&worktrees_root, &workspace, &record).await,
            CleanupOutcome::Removed
        );
        assert!(!wt.exists());
    }

    #[test]
    fn resolve_local_base_ref_preserves_namespace_when_local_and_remote_share_name() {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let commit_a = init_git_repo_with_commit(&workspace, "main");
        let repo = git2::Repository::open(&workspace).unwrap();

        // Create a second commit B for refs/remotes/origin/main.
        fs::write(workspace.join("README.md"), "# Remote tip\n").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("README.md")).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
        let commit_b = repo
            .commit(None, &sig, &sig, "remote tip", &tree, &[&head])
            .unwrap();

        // Local branch literally named `origin/main` points to commit A, while
        // remote-tracking `refs/remotes/origin/main` points to commit B.
        repo.reference(
            "refs/heads/origin/main",
            commit_a,
            true,
            "local origin/main",
        )
        .unwrap();
        repo.reference(
            "refs/remotes/origin/main",
            commit_b,
            true,
            "remote origin/main",
        )
        .unwrap();

        let catalog = list_workspace_branches(&workspace);
        assert!(catalog.eligible);
        assert_eq!(
            catalog.default_full_ref.as_deref(),
            Some("refs/remotes/origin/main")
        );
        assert!(catalog.refs.iter().any(|r| {
            r.name == "origin/main"
                && r.full_ref == "refs/heads/origin/main"
                && r.kind == WorkspaceGitRefKind::Local
        }));
        assert!(catalog.refs.iter().any(|r| {
            r.name == "origin/main"
                && r.full_ref == "refs/remotes/origin/main"
                && r.kind == WorkspaceGitRefKind::Remote
        }));

        assert_eq!(
            resolve_local_base_ref(&repo, "refs/remotes/origin/main").unwrap(),
            commit_b
        );
        assert_eq!(
            resolve_local_base_ref(&repo, "refs/heads/origin/main").unwrap(),
            commit_a
        );
    }

    #[tokio::test]
    async fn cleanup_aborted_worktree_add_removes_initializing_lock_dir_and_unused_branch() {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.path().join("worktrees");
        let base_oid = init_git_repo_with_commit(&workspace, "main");
        let common_dir =
            crate::session_location::canonical_git_path(&workspace.join(".git")).unwrap();
        let parent = ensure_workspace_worktrees_parent(&worktrees_root, &workspace).unwrap();
        let wt_id = "abcdef123456";
        let target_path = parent.join(wt_id);
        fs::create_dir_all(&target_path).unwrap();
        fs::write(target_path.join("partial.txt"), "partial\n").unwrap();

        // Simulate Git's initializing worktree registration & unused branch at base_oid.
        let git_wt_dir = common_dir.join("worktrees").join(wt_id);
        fs::create_dir_all(&git_wt_dir).unwrap();
        fs::write(
            git_wt_dir.join("gitdir"),
            format!("{}/.git\n", target_path.display()),
        )
        .unwrap();
        fs::write(git_wt_dir.join("locked"), "initializing\n").unwrap();
        {
            let repo = git2::Repository::open(&workspace).unwrap();
            let commit = repo.find_commit(base_oid).unwrap();
            repo.branch("orkworks/aborted-123456", &commit, false)
                .unwrap();
        }

        let leftover = cleanup_aborted_worktree_add(
            &worktrees_root,
            &workspace,
            &common_dir,
            &target_path,
            "orkworks/aborted-123456",
            &base_oid.to_string(),
        )
        .await;
        assert!(!leftover);
        assert!(!target_path.exists());
        assert!(!git_wt_dir.exists());
        let repo = git2::Repository::open(&workspace).unwrap();
        assert!(repo
            .find_branch("orkworks/aborted-123456", git2::BranchType::Local)
            .is_err());
    }

    #[tokio::test]
    async fn cleanup_retains_worktree_with_unreachable_detached_head_commit_and_removes_once_referenced(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.path().join("worktrees");
        init_git_repo_with_commit(&workspace, "main");

        let provisioned = provision_managed_worktree_in(
            &worktrees_root,
            &workspace,
            "main",
            Some("detached commit"),
        )
        .await
        .unwrap();
        let wt = PathBuf::from(&provisioned.record.root);

        // Detach HEAD in the worktree and record a clean commit reachable only
        // from the worktree's detached HEAD.
        let detached_oid = {
            let wt_repo = git2::Repository::open(&wt).unwrap();
            let head_commit = wt_repo.head().unwrap().peel_to_commit().unwrap();
            wt_repo.set_head_detached(head_commit.id()).unwrap();
            fs::write(wt.join("detached.txt"), "valuable work\n").unwrap();
            let mut index = wt_repo.index().unwrap();
            index.add_path(Path::new("detached.txt")).unwrap();
            index.write().unwrap();
            let tree = wt_repo.find_tree(index.write_tree().unwrap()).unwrap();
            let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
            let new_oid = wt_repo
                .commit(None, &sig, &sig, "detached work", &tree, &[&head_commit])
                .unwrap();
            wt_repo.set_head_detached(new_oid).unwrap();
            new_oid
        };

        // Even though working tree is clean, detached HEAD commit is unreachable
        // from any branch or tag -> MUST retain worktree as dirty.
        let outcome = inspect_and_remove_managed_worktree_in(
            &worktrees_root,
            &workspace,
            &provisioned.record,
        )
        .await;
        assert!(
            matches!(outcome, CleanupOutcome::RetainedDirty { ref note } if note.contains("detached HEAD")),
            "expected RetainedDirty for unreachable detached HEAD commit, got {outcome:?}"
        );
        assert!(wt.is_dir(), "worktree must remain on disk");

        // Once preserved by a durable branch ref, cleanup succeeds cleanly and
        // the commit remains reachable.
        {
            let repo = git2::Repository::open(&workspace).unwrap();
            let commit = repo.find_commit(detached_oid).unwrap();
            repo.branch("saved-detached-work", &commit, false).unwrap();
        }
        assert_eq!(
            inspect_and_remove_managed_worktree_in(
                &worktrees_root,
                &workspace,
                &provisioned.record,
            )
            .await,
            CleanupOutcome::Removed
        );
        assert!(!wt.exists());
        let repo = git2::Repository::open(&workspace).unwrap();
        assert_eq!(
            repo.find_branch("saved-detached-work", git2::BranchType::Local)
                .unwrap()
                .get()
                .peel_to_commit()
                .unwrap()
                .id(),
            detached_oid
        );
    }

    #[tokio::test]
    async fn cleanup_restores_managed_hooks_when_locked_worktree_removal_fails() {
        let Some(tmp) = isolated_managed_fixture_root(
            "cleanup_restores_managed_hooks_when_locked_worktree_removal_fails",
            false,
        )
        .await
        else {
            return;
        };
        let workspace = tmp.as_path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.as_path().join("worktrees");
        let assets = make_reporter_assets(tmp.as_path());

        init_git_repo_with_commit(&workspace, "main");
        {
            let repo = git2::Repository::open(&workspace).unwrap();
            fs::write(workspace.join(".gitignore"), ".claude/\n").unwrap();
            let mut index = repo.index().unwrap();
            index.add_path(Path::new(".gitignore")).unwrap();
            index.write().unwrap();
            let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
            let head = repo.head().unwrap().peel_to_commit().unwrap();
            let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
            repo.commit(
                Some("refs/heads/main"),
                &sig,
                &sig,
                "ignore claude hooks",
                &tree,
                &[&head],
            )
            .unwrap();
        }

        let parent_ctx = IntegrationContext {
            workspace: &workspace,
            workspace_metadata: None,
            orkworks_root: &tmp.as_path().join(".orkworks"),
            enabled: true,
            detected_tool: None,
            reporter_assets: &assets,
        };
        integration_handler(&IntegrationBinding::Claude)
            .install(&parent_ctx)
            .unwrap();

        let provisioned =
            provision_managed_worktree_in(&worktrees_root, &workspace, "main", Some("locked"))
                .await
                .unwrap();
        let wt = PathBuf::from(&provisioned.record.root);
        let reconciled = reconcile_worktree_hooks(
            &workspace,
            &wt,
            &IntegrationBinding::Claude,
            true,
            &tmp.as_path().join(".orkworks"),
            &assets,
        )
        .unwrap();
        assert_eq!(reconciled.managed_hook_files.len(), 1);
        let mut record = provisioned.record.clone();
        record.managed_hook_files = reconciled.managed_hook_files;
        let hook_path = wt.join(".claude/settings.local.json");
        let original_hook_bytes = fs::read(&hook_path).unwrap();

        // Lock the worktree so non-forced `git worktree remove` fails.
        let wt_str = wt.to_string_lossy().into_owned();
        let (_, _, locked) = run_git(
            &workspace,
            &["worktree", "lock", "--", &wt_str],
            GIT_WORKTREE_CLEANUP_TIMEOUT,
        )
        .await
        .unwrap();
        assert!(locked);

        let failed =
            inspect_and_remove_managed_worktree_in(&worktrees_root, &workspace, &record).await;
        assert!(
            matches!(failed, CleanupOutcome::RemovalFailed { .. }),
            "expected RemovalFailed for locked worktree, got {failed:?}"
        );
        assert!(wt.is_dir(), "locked worktree must remain on disk");
        assert_eq!(
            fs::read(&hook_path).unwrap(),
            original_hook_bytes,
            "managed hook file must be restored intact when worktree removal fails"
        );

        // Unlock and confirm retry removes the worktree cleanly.
        let (_, _, unlocked) = run_git(
            &workspace,
            &["worktree", "unlock", "--", &wt_str],
            GIT_WORKTREE_CLEANUP_TIMEOUT,
        )
        .await
        .unwrap();
        assert!(unlocked);
        assert_eq!(
            inspect_and_remove_managed_worktree_in(&worktrees_root, &workspace, &record).await,
            CleanupOutcome::Removed
        );
        assert!(!wt.exists());
    }

    #[tokio::test]
    async fn cleanup_removes_clean_worktree_with_large_ignored_node_modules_exceeding_1mib_expanded(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.path().join("worktrees");
        init_git_repo_with_commit(&workspace, "main");
        {
            let repo = git2::Repository::open(&workspace).unwrap();
            fs::write(
                workspace.join(".gitignore"),
                "node_modules/\n.vitepress/cache/\n",
            )
            .unwrap();
            let mut index = repo.index().unwrap();
            index.add_path(Path::new(".gitignore")).unwrap();
            index.write().unwrap();
            let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
            let head = repo.head().unwrap().peel_to_commit().unwrap();
            let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
            repo.commit(
                Some("refs/heads/main"),
                &sig,
                &sig,
                "ignore caches",
                &tree,
                &[&head],
            )
            .unwrap();
        }

        let provisioned =
            provision_managed_worktree_in(&worktrees_root, &workspace, "main", Some("big cache"))
                .await
                .unwrap();
        let wt = PathBuf::from(&provisioned.record.root);

        // Populate enough ignored files inside `node_modules/` that expanding
        // every file with `--untracked-files=all --ignored=traditional -z`
        // would exceed the 1 MiB `MAX_GIT_OUTPUT_BYTES` cap (~1.12 MiB).
        let mut expanded_bytes: usize = 0;
        for group in 0..100usize {
            let dir = wt.join(format!(
                "node_modules/dependency-group-{group:02}/module-segment-{group:02}"
            ));
            fs::create_dir_all(&dir).unwrap();
            for idx in 0..135usize {
                let file_name = format!("generated-module-entry-file-{idx:04}.js");
                fs::write(dir.join(&file_name), "").unwrap();
                // `"!! "` + relative path + `"\0"`
                expanded_bytes += 3 + 52 + 1 + file_name.len() + 1;
            }
        }
        assert!(
            expanded_bytes > MAX_GIT_OUTPUT_BYTES,
            "test fixture must exceed MAX_GIT_OUTPUT_BYTES ({expanded_bytes} <= {MAX_GIT_OUTPUT_BYTES})"
        );

        // Ensure protected `.env` / `.env.*` secret files inside a collapsed
        // allowlisted cache directory STILL retain the worktree as dirty.
        let secret_in_cache = wt.join("node_modules/private-package/.env.local");
        fs::create_dir_all(secret_in_cache.parent().unwrap()).unwrap();
        fs::write(&secret_in_cache, "API_KEY=secret\n").unwrap();
        let mut protected_trace = CleanupDiagnosticTrace::default();
        let protected_outcome = inspect_and_remove_managed_worktree_in_traced(
            &worktrees_root,
            &workspace,
            &provisioned.record,
            Some(&mut protected_trace),
            CleanupGitRemoveBehavior::Real,
        )
        .await;
        confirm_large_cache_cleanup_retained_dirty(
            "protected_env_retained",
            &workspace,
            &wt,
            &protected_outcome,
            &protected_trace,
        );
        assert!(secret_in_cache.is_file());
        fs::remove_file(&secret_in_cache).unwrap();

        // Also ensure an extra non-cache file inside `.vitepress/` alongside
        // `.vitepress/cache/` still causes RetainedDirty, and removing it
        // allows clean removal.
        fs::create_dir_all(wt.join(".vitepress/cache")).unwrap();
        fs::write(wt.join(".vitepress/cache/chunk.js"), "x").unwrap();
        fs::write(wt.join(".vitepress/notes.txt"), "keep me").unwrap();
        let mut non_cache_trace = CleanupDiagnosticTrace::default();
        let non_cache_outcome = inspect_and_remove_managed_worktree_in_traced(
            &worktrees_root,
            &workspace,
            &provisioned.record,
            Some(&mut non_cache_trace),
            CleanupGitRemoveBehavior::Real,
        )
        .await;
        confirm_large_cache_cleanup_retained_dirty(
            "non_cache_file_retained",
            &workspace,
            &wt,
            &non_cache_outcome,
            &non_cache_trace,
        );
        fs::remove_file(wt.join(".vitepress/notes.txt")).unwrap();

        let mut remove_trace = CleanupDiagnosticTrace::default();
        let remove_outcome = inspect_and_remove_managed_worktree_in_traced(
            &worktrees_root,
            &workspace,
            &provisioned.record,
            Some(&mut remove_trace),
            CleanupGitRemoveBehavior::Real,
        )
        .await;
        confirm_large_cache_cleanup_removed(&workspace, &wt, &remove_outcome, &remove_trace);
        assert!(!wt.exists());
    }

    #[tokio::test]
    async fn cleanup_handles_collapsed_untracked_directory_containing_only_verified_managed_hooks()
    {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.path().join("worktrees");
        init_git_repo_with_commit(&workspace, "main");

        let provisioned =
            provision_managed_worktree_in(&worktrees_root, &workspace, "main", Some("untracked"))
                .await
                .unwrap();
        let wt = PathBuf::from(&provisioned.record.root);

        // Simulate a verified managed hook file whose directory is now
        // untracked (`?? .claude/` under `--untracked-files=normal`).
        fs::create_dir_all(wt.join(".claude")).unwrap();
        let hook_bytes = br#"{"hooks":{"managed":true}}"#;
        let hook_path = wt.join(".claude/settings.local.json");
        fs::write(&hook_path, hook_bytes).unwrap();
        let hook_sha = hex::encode(Sha256::digest(hook_bytes));

        let mut record = provisioned.record.clone();
        record.managed_hook_files = vec![ManagedHookFileRecord {
            relative_path: ".claude/settings.local.json".into(),
            sha256: hook_sha,
        }];

        // With an extra untracked file alongside the hook, MUST retain dirty.
        fs::write(wt.join(".claude/notes.txt"), "user note\n").unwrap();
        assert!(matches!(
            inspect_and_remove_managed_worktree_in(&worktrees_root, &workspace, &record).await,
            CleanupOutcome::RetainedDirty { .. }
        ));
        fs::remove_file(wt.join(".claude/notes.txt")).unwrap();

        // With ONLY the verified managed hook file in `?? .claude/`, MUST remove cleanly.
        assert_eq!(
            inspect_and_remove_managed_worktree_in(&worktrees_root, &workspace, &record).await,
            CleanupOutcome::Removed
        );
        assert!(!wt.exists());
    }

    const MAX_CLEANUP_PROGRESS_SCAN_ENTRIES: usize = 20_000;
    const MAX_ADMIN_WORKTREE_SCAN_ENTRIES: usize = 256;

    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    struct WorktreeCleanupProgress {
        worktree_exists: bool,
        admin_worktree_entries: Option<usize>,
        node_modules_exists: bool,
        remaining_node_modules_groups: usize,
        remaining_node_modules_files: usize,
        scan_capped: bool,
    }

    async fn inspect_and_remove_managed_worktree_in_traced(
        worktrees_base_root: &Path,
        workspace_path: &Path,
        record: &ManagedWorktreeRecord,
        trace: Option<&mut CleanupDiagnosticTrace>,
        git_remove_behavior: CleanupGitRemoveBehavior,
    ) -> CleanupOutcome {
        inspect_and_remove_managed_worktree_in_impl(
            worktrees_base_root,
            workspace_path,
            record,
            None,
            trace,
            git_remove_behavior,
        )
        .await
    }

    fn record_node_modules_entry(
        entry: fs::DirEntry,
        is_root: bool,
        remaining_groups: &mut usize,
        remaining_files: &mut usize,
        pending_dirs: &mut Vec<(PathBuf, bool)>,
    ) {
        let Ok(file_type) = entry.file_type() else {
            return;
        };
        if file_type.is_symlink() {
            return;
        }
        if file_type.is_dir() {
            if is_root {
                *remaining_groups += 1;
            }
            pending_dirs.push((entry.path(), false));
        } else if file_type.is_file() {
            *remaining_files += 1;
        }
    }

    fn scan_node_modules_progress(
        node_modules: PathBuf,
        max_entries: usize,
    ) -> (usize, usize, bool) {
        let mut remaining_groups = 0usize;
        let mut remaining_files = 0usize;
        let mut visited_entries = 0usize;
        let mut pending_dirs = vec![(node_modules, true)];
        while let Some((dir, is_root)) = pending_dirs.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                if visited_entries >= max_entries {
                    return (remaining_groups, remaining_files, true);
                }
                visited_entries += 1;
                record_node_modules_entry(
                    entry,
                    is_root,
                    &mut remaining_groups,
                    &mut remaining_files,
                    &mut pending_dirs,
                );
            }
        }
        (remaining_groups, remaining_files, false)
    }

    fn snapshot_worktree_cleanup_progress(
        workspace: &Path,
        worktree: &Path,
        max_entries: usize,
    ) -> WorktreeCleanupProgress {
        let worktree_exists = fs::symlink_metadata(worktree).is_ok();
        let admin_worktree_entries = fs::read_dir(workspace.join(".git").join("worktrees"))
            .ok()
            .map(|entries| {
                entries
                    .take(MAX_ADMIN_WORKTREE_SCAN_ENTRIES)
                    .filter_map(Result::ok)
                    .count()
            });
        let node_modules = worktree.join("node_modules");
        let node_modules_meta = fs::symlink_metadata(&node_modules).ok();
        let node_modules_exists = node_modules_meta.is_some();
        let (remaining_node_modules_groups, remaining_node_modules_files, scan_capped) =
            if node_modules_meta
                .as_ref()
                .is_some_and(|meta| !meta.file_type().is_symlink() && meta.is_dir())
            {
                scan_node_modules_progress(node_modules, max_entries)
            } else {
                (0, 0, false)
            };

        WorktreeCleanupProgress {
            worktree_exists,
            admin_worktree_entries,
            node_modules_exists,
            remaining_node_modules_groups,
            remaining_node_modules_files,
            scan_capped,
        }
    }

    fn format_cleanup_failure_diagnostic(
        phase: &'static str,
        outcome: &CleanupOutcome,
        trace: &CleanupDiagnosticTrace,
        progress: &WorktreeCleanupProgress,
    ) -> String {
        // Fixed stage/outcome enums, elapsed ms, and bounded filesystem counts only;
        // never emit worktree file contents, paths, raw stderr, or credentials.
        let outcome_label = match outcome {
            CleanupOutcome::Removed => "Removed",
            CleanupOutcome::RetainedDirty { .. } => "RetainedDirty",
            CleanupOutcome::RemovalFailed { .. } => "RemovalFailed",
        };
        format!("phase={phase} outcome={outcome_label} trace={trace:?} progress={progress:?}")
    }

    fn confirm_large_cache_cleanup_retained_dirty(
        phase: &'static str,
        workspace: &Path,
        worktree: &Path,
        outcome: &CleanupOutcome,
        trace: &CleanupDiagnosticTrace,
    ) {
        if !matches!(outcome, CleanupOutcome::RetainedDirty { .. }) {
            let progress = snapshot_worktree_cleanup_progress(
                workspace,
                worktree,
                MAX_CLEANUP_PROGRESS_SCAN_ENTRIES,
            );
            panic!(
                "managed worktree cleanup did not retain dirty worktree: {}",
                format_cleanup_failure_diagnostic(phase, outcome, trace, &progress)
            );
        }
    }

    fn confirm_large_cache_cleanup_removed(
        workspace: &Path,
        worktree: &Path,
        outcome: &CleanupOutcome,
        trace: &CleanupDiagnosticTrace,
    ) {
        if *outcome != CleanupOutcome::Removed {
            let progress = snapshot_worktree_cleanup_progress(
                workspace,
                worktree,
                MAX_CLEANUP_PROGRESS_SCAN_ENTRIES,
            );
            panic!(
                "managed worktree clean removal did not succeed: {}",
                format_cleanup_failure_diagnostic("clean_removal", outcome, trace, &progress)
            );
        }
    }

    fn create_plain_managed_worktree_for_diagnostic_test(
        worktrees_root: &Path,
        workspace: &Path,
        branch: &str,
    ) -> (PathBuf, ManagedWorktreeRecord) {
        let parent_dir = worktrees_root.join(workspace_hash(workspace));
        fs::create_dir_all(&parent_dir).unwrap();
        let wt_path = parent_dir.join(generate_worktree_id().unwrap());
        let status = Command::new("git")
            .arg("-C")
            .arg(workspace)
            .args(["worktree", "add", "-b", branch, "--"])
            .arg(&wt_path)
            .arg("HEAD")
            .env("GIT_TERMINAL_PROMPT", "0")
            .status()
            .unwrap();
        assert!(status.success(), "git worktree add failed: {status}");
        let canonical_root = fs::canonicalize(&wt_path).unwrap();
        let repo = git2::Repository::open(&canonical_root).unwrap();
        let common_dir = crate::session_location::canonical_git_path(repo.commondir()).unwrap();
        let record = ManagedWorktreeRecord {
            root: canonical_root.to_string_lossy().into_owned(),
            common_dir: common_dir.to_string_lossy().into_owned(),
            branch: branch.to_owned(),
            base_ref: "main".to_owned(),
            cleanup_status: ManagedWorktreeCleanupStatus::Active,
            cleanup_note: None,
            hook_note: None,
            managed_hook_files: Vec::new(),
        };
        (wt_path, record)
    }

    #[tokio::test]
    async fn cleanup_timeout_diagnostic_records_substage_outcome_and_bounded_progress_without_leaking_contents(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let worktrees_root = tmp.path().join("worktrees");
        init_git_repo_with_commit(&workspace, "main");
        {
            let repo = git2::Repository::open(&workspace).unwrap();
            fs::write(workspace.join(".gitignore"), "node_modules/\n").unwrap();
            let mut index = repo.index().unwrap();
            index.add_path(Path::new(".gitignore")).unwrap();
            index.write().unwrap();
            let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
            let head = repo.head().unwrap().peel_to_commit().unwrap();
            let sig = git2::Signature::now("OrkWorks Test", "test@example.invalid").unwrap();
            repo.commit(
                Some("refs/heads/main"),
                &sig,
                &sig,
                "ignore node_modules",
                &tree,
                &[&head],
            )
            .unwrap();
        }

        let (wt, mut record) = create_plain_managed_worktree_for_diagnostic_test(
            &worktrees_root,
            &workspace,
            "orkworks/diag-timeout-test",
        );

        for group in 0..2usize {
            let dir = wt.join(format!(
                "node_modules/dependency-group-{group:02}/module-segment-{group:02}"
            ));
            fs::create_dir_all(&dir).unwrap();
            for idx in 0..2usize {
                fs::write(
                    dir.join(format!("generated-module-entry-file-{idx:04}.js")),
                    "CANARY_SECRET_CREDENTIAL_VALUE\n",
                )
                .unwrap();
            }
        }

        fs::create_dir_all(wt.join(".claude")).unwrap();
        let hook_bytes = br#"{"hooks":{"managed":true}}"#;
        let hook_path = wt.join(".claude/settings.local.json");
        fs::write(&hook_path, hook_bytes).unwrap();
        record.managed_hook_files = vec![ManagedHookFileRecord {
            relative_path: ".claude/settings.local.json".into(),
            sha256: hex::encode(Sha256::digest(hook_bytes)),
        }];

        let mut trace = CleanupDiagnosticTrace::default();
        let outcome = inspect_and_remove_managed_worktree_in_traced(
            &worktrees_root,
            &workspace,
            &record,
            Some(&mut trace),
            CleanupGitRemoveBehavior::InjectProbeError(ProbeError::Timeout),
        )
        .await;

        assert_eq!(
            outcome,
            CleanupOutcome::RemovalFailed {
                note: "Failed to remove managed worktree: Git command timed out while managing worktree."
                    .into(),
            }
        );
        assert_eq!(fs::read(&hook_path).unwrap(), hook_bytes);
        assert_eq!(trace.stage, CleanupSubstage::GitWorktreeRemove);
        assert_eq!(
            trace.git_status_outcome,
            Some(GitCommandOutcome::ExitedZero)
        );
        assert_eq!(
            trace.git_remove_outcome,
            Some(GitCommandOutcome::Probe(ProbeError::Timeout))
        );
        assert!(trace.pre_status_ms.is_some());
        assert!(trace.git_status_ms.is_some());
        assert!(trace.dirty_classification_ms.is_some());
        assert_eq!(trace.dirty_count, Some(0));
        assert!(trace.delete_hooks_ms.is_some());
        assert!(trace.git_remove_ms.is_some());
        assert!(trace.restore_hooks_ms.is_some());
        assert_eq!(trace.restore_hooks_ok, Some(true));

        let progress =
            snapshot_worktree_cleanup_progress(&workspace, &wt, MAX_CLEANUP_PROGRESS_SCAN_ENTRIES);
        assert_eq!(
            progress,
            WorktreeCleanupProgress {
                worktree_exists: true,
                admin_worktree_entries: Some(1),
                node_modules_exists: true,
                remaining_node_modules_groups: 2,
                remaining_node_modules_files: 4,
                scan_capped: false,
            }
        );

        let formatted =
            format_cleanup_failure_diagnostic("clean_removal", &outcome, &trace, &progress);
        for expected in [
            "phase=clean_removal",
            "outcome=RemovalFailed",
            "stage: GitWorktreeRemove",
            "git_status_outcome: Some(ExitedZero)",
            "git_remove_outcome: Some(Probe(Timeout))",
            "restore_hooks_ok: Some(true)",
            "worktree_exists: true",
            "admin_worktree_entries: Some(1)",
            "node_modules_exists: true",
            "remaining_node_modules_groups: 2",
            "remaining_node_modules_files: 4",
            "scan_capped: false",
        ] {
            assert!(
                formatted.contains(expected),
                "expected `{expected}` in `{formatted}`"
            );
        }
        for forbidden in [
            "CANARY_SECRET_CREDENTIAL_VALUE",
            "dependency-group-00",
            "generated-module-entry-file",
            &wt.to_string_lossy().into_owned(),
        ] {
            assert!(
                !formatted.contains(forbidden),
                "diagnostic leaked `{forbidden}` in `{formatted}`"
            );
        }
    }

    #[test]
    fn cleanup_progress_snapshot_enforces_entry_cap_and_handles_absent_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        fs::create_dir_all(&workspace).unwrap();
        let missing = tmp.path().join("missing-worktree");
        assert_eq!(
            snapshot_worktree_cleanup_progress(&workspace, &missing, 10),
            WorktreeCleanupProgress::default()
        );

        let wt = tmp.path().join("wt");
        for group in 0..2usize {
            let dir = wt.join(format!("node_modules/group-{group:02}"));
            fs::create_dir_all(&dir).unwrap();
            for idx in 0..3usize {
                fs::write(dir.join(format!("file-{idx}.js")), "x").unwrap();
            }
        }
        let capped = snapshot_worktree_cleanup_progress(&workspace, &wt, 3);
        assert!(capped.worktree_exists);
        assert!(capped.node_modules_exists);
        assert!(capped.scan_capped);
        assert!(capped.remaining_node_modules_files <= 3);
    }

    #[test]
    #[should_panic(expected = "stage: GitWorktreeRemove")]
    fn confirm_large_cache_cleanup_removed_panics_with_sanitized_diagnostic_on_timeout() {
        let tmp = tempfile::tempdir().unwrap();
        let workspace = tmp.path().join("repo");
        let wt = tmp.path().join("wt");
        let trace = CleanupDiagnosticTrace {
            stage: CleanupSubstage::GitWorktreeRemove,
            git_status_outcome: Some(GitCommandOutcome::ExitedZero),
            git_remove_outcome: Some(GitCommandOutcome::Probe(ProbeError::Timeout)),
            git_remove_ms: Some(20_000),
            total_ms: 20_100,
            ..CleanupDiagnosticTrace::default()
        };
        let outcome = CleanupOutcome::RemovalFailed {
            note:
                "Failed to remove managed worktree: Git command timed out while managing worktree."
                    .into(),
        };
        confirm_large_cache_cleanup_removed(&workspace, &wt, &outcome, &trace);
    }

    #[test]
    fn git_cli_path_strips_windows_verbatim_and_unc_prefixes() {
        assert_eq!(
            git_cli_path(Path::new(r"\\?\C:\Users\dev\.orkworks\worktrees\abc\def")),
            PathBuf::from(r"C:\Users\dev\.orkworks\worktrees\abc\def")
        );
        assert_eq!(
            git_cli_path(Path::new(r"\\?\UNC\server\share\repo")),
            PathBuf::from(r"\\server\share\repo")
        );
        assert_eq!(
            git_cli_path(Path::new("/tmp/orkworks/wt")),
            PathBuf::from("/tmp/orkworks/wt")
        );
    }

    #[test]
    fn concise_stderr_prefers_fatal_or_error_line_over_progress_output() {
        let stderr = b"Preparing worktree (new branch 'orkworks/task-1234')\nfatal: could not create leading directories: Invalid argument\n";
        assert_eq!(
            concise_stderr(stderr, "fallback"),
            "fatal: could not create leading directories: Invalid argument"
        );
        let error_stderr = b"Checking out files: 100%\nERROR: pathspec did not match\n";
        assert_eq!(
            concise_stderr(error_stderr, "fallback"),
            "ERROR: pathspec did not match"
        );
        assert_eq!(
            concise_stderr(b"\n  plain diagnostic line  \n", "fallback"),
            "plain diagnostic line"
        );
        assert_eq!(concise_stderr(b"   \n\t ", "fallback"), "fallback");
    }
}
