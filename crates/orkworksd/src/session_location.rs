//! Explicit task-worktree identity, independent of launch/resume CWD.
use crate::session_application::saved_record::SavedRecord;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorktreeBinding {
    pub root: String,
    pub common_dir: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GitLocationSource {
    Agent,
    Harness,
    Process,
    Launch,
}

#[cfg(test)]
thread_local! {
    pub(crate) static BINDING_VALIDATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl WorktreeBinding {
    pub fn resolve(launch: &str, path: &str) -> Result<Self, &'static str> {
        if path.len() > 4096
            || path.chars().any(char::is_control)
            || !Path::new(path).is_absolute()
            || !Path::new(path).is_dir()
        {
            return Err("invalid worktree path");
        }
        let launch =
            git2::Repository::discover(launch).map_err(|_| "launch repository unavailable")?;
        let repo = git2::Repository::discover(path).map_err(|_| "worktree unavailable")?;
        let root = canonical_git_path(repo.workdir().ok_or("bare repository")?)?;
        let common = canonical_git_path(repo.commondir())?;
        if launch.is_bare() || canonical_git_path(launch.commondir()).ok().as_ref() != Some(&common)
        {
            return Err("worktree belongs to another repository");
        }
        Ok(Self {
            root: root.to_str().ok_or("unsupported path")?.into(),
            common_dir: common.to_str().ok_or("unsupported path")?.into(),
        })
    }

    pub fn validate(&self) -> Result<PathBuf, &'static str> {
        self.validate_with_identity().map(|(root, _)| root)
    }

    pub(crate) fn validate_with_identity(
        &self,
    ) -> Result<(PathBuf, Option<crate::branch_documents::Identity>), &'static str> {
        #[cfg(test)]
        BINDING_VALIDATIONS.with(|count| count.set(count.get() + 1));
        let root = canonical_git_path(Path::new(&self.root))
            .map_err(|_| "Reported task worktree unavailable.")?;
        let repo =
            git2::Repository::open(&root).map_err(|_| "Reported task worktree unavailable.")?;
        if repo
            .workdir()
            .and_then(|p| canonical_git_path(p).ok())
            .as_ref()
            != Some(&root)
            || canonical_git_path(repo.commondir()).ok().as_deref()
                != Some(Path::new(&self.common_dir))
        {
            return Err("Reported task worktree unavailable; repository changed.");
        }
        let identity = crate::branch_documents::identity_in_repository(&repo).ok();
        let canonical = root
            .canonicalize()
            .map_err(|_| "Reported task worktree unavailable.")?;
        Ok((canonical, identity))
    }
}

// libgit2 expects ordinary Windows paths, while canonicalize returns verbatim paths.
pub(crate) fn canonical_git_path(path: &Path) -> Result<PathBuf, &'static str> {
    let path = path.canonicalize().map_err(|_| "directory unavailable")?;
    let text = path.to_str().ok_or("unsupported path")?;
    Ok(PathBuf::from(normalize_windows_path(text)))
}

pub(crate) fn normalize_windows_path(text: &str) -> String {
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        text.strip_prefix(r"\\?\").unwrap_or(text).to_owned()
    }
}

/// Reads the store in a SQL workspace, so only for a blocking thread that holds no
/// application guard.
pub(crate) fn subject(
    state: &Arc<crate::AppState>,
    id: &str,
) -> Result<(PathBuf, crate::session_location::GitLocationSource), String> {
    let saved = SavedRecord::read(state, id)?;
    subject_with(state, id, saved.as_ref())
}

/// As `subject`, with the record already read from the store.
pub(crate) fn subject_with(
    state: &crate::AppState,
    id: &str,
    saved: Option<&SavedRecord>,
) -> Result<(PathBuf, crate::session_location::GitLocationSource), String> {
    let remembered = saved.map(SavedRecord::info);
    let info = subject_info(state, id, remembered.as_ref())?;
    match saved {
        Some(saved) => ensure_saved_worktree_not_removed(saved)?,
        None => ensure_managed_worktree_not_removed(state, id, &info.created_at)?,
    }
    worktree_of(state, &info)
}

fn ensure_saved_worktree_not_removed(saved: &SavedRecord) -> Result<(), String> {
    saved
        .removed_worktree()
        .map_or(Ok(()), |wt| Err(removed_worktree(&wt.branch)))
}

fn removed_worktree(branch: &str) -> String {
    format!(
        "This session's managed worktree was removed on archive. Its Git branch \"{branch}\" is preserved in the repository."
    )
}

/// The Git worktree a session works in. The caller has made sure that OrkWorks
/// did not remove it.
pub(crate) fn worktree_of(
    state: &crate::AppState,
    info: &crate::session_types::SessionInfo,
) -> Result<(PathBuf, GitLocationSource), String> {
    let (cwd, source) = effective_directory(state, info)?;
    git_changes_root(&cwd).map(|root| (root, source))
}

fn ensure_managed_worktree_not_removed_in(
    org: &crate::session_archive::OrganizationStore,
    id: &str,
    created_at: &str,
) -> Result<(), String> {
    match org.removed_managed_worktree(id, created_at) {
        Ok(Some(wt)) => Err(removed_worktree(&wt.branch)),
        Ok(None) => Ok(()),
        Err(_) => Err("Session organization state is unavailable.".into()),
    }
}

fn ensure_managed_worktree_not_removed(
    state: &crate::AppState,
    id: &str,
    created_at: &str,
) -> Result<(), String> {
    let org = {
        let ws = state.workspace.lock().unwrap();
        ws.as_ref().map(|ws| ws.metadata.organization.clone())
    };
    if let Some(org) = org {
        ensure_managed_worktree_not_removed_in(&org, id, created_at)?;
    }
    Ok(())
}

/// Capture current session location inputs without opening its repository.
/// The initial projection may supply its remembered row for this session ID.
pub(crate) fn subject_info(
    state: &crate::AppState,
    id: &str,
    remembered: Option<&crate::session_types::SessionInfo>,
) -> Result<crate::session_types::SessionInfo, String> {
    if id.is_empty()
        || id.len() > 256
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
    {
        return Err("Invalid session ID.".into());
    }
    let reader = {
        let ws = state.workspace.lock().unwrap();
        let ws = ws.as_ref().ok_or("Workspace unavailable.")?;
        let live = state.sessions.lock().unwrap();
        if let Some(handle) = live.get(id) {
            return Ok(handle.info.clone());
        }
        if let Some(remembered) = remembered {
            return Ok(remembered.clone());
        }
        ws.metadata.session_reader()
    };
    reader
        .read(id)
        .map(|m| crate::session_types::SessionInfo::baseline_from_metadata(&m))
        .ok_or_else(|| "Session unavailable.".into())
}

/// Resolve without acquiring workspace/session locks, including at final admission.
pub(crate) fn effective_directory(
    state: &crate::AppState,
    info: &crate::session_types::SessionInfo,
) -> Result<(PathBuf, GitLocationSource), String> {
    effective_directory_with_probe(state, info, crate::procfs::live_cwds)
}

fn effective_directory_with_probe(
    state: &crate::AppState,
    info: &crate::session_types::SessionInfo,
    live_cwds: impl FnOnce(&[u32]) -> std::collections::HashMap<u32, String>,
) -> Result<(PathBuf, GitLocationSource), String> {
    if let Some(binding) = &info.worktree_binding {
        return binding
            .validate()
            .map(|root| (root, crate::session_location::GitLocationSource::Agent))
            .map_err(str::to_owned);
    }
    let reported_cwd: std::collections::HashMap<String, String> = state
        .peon
        .reported_cwd
        .read()
        .unwrap()
        .get(&info.id)
        .cloned()
        .into_iter()
        .map(|cwd| (info.id.clone(), cwd))
        .collect();
    let session_pids: std::collections::HashMap<String, u32> = state
        .session_pids
        .lock()
        .unwrap()
        .get(&info.id)
        .copied()
        .into_iter()
        .map(|pid| (info.id.clone(), pid))
        .collect();
    let cwds = crate::session_view::resolve_effective_locations(
        std::slice::from_ref(info),
        &reported_cwd,
        &session_pids,
        live_cwds,
    );
    let (cwd, source) = cwds.get(&info.id).ok_or("Session directory unavailable.")?;
    Ok((PathBuf::from(cwd), *source))
}

/// Resolve from metadata without acquiring `state.workspace` (callers may
/// already hold `state.workspace` while validating final admission).
pub(crate) fn subject_from_metadata(
    state: &crate::AppState,
    organization: &crate::session_archive::OrganizationStore,
    saved: Option<&SavedRecord>,
    meta: &crate::metadata::SessionMetadata,
) -> Result<PathBuf, String> {
    match saved {
        Some(saved) => ensure_saved_worktree_not_removed(saved)?,
        None => ensure_managed_worktree_not_removed_in(organization, &meta.id, &meta.created_at)?,
    }
    let (cwd, _) = effective_directory(
        state,
        &crate::session_types::SessionInfo::baseline_from_metadata(meta),
    )?;
    git_changes_root(&cwd)
}
fn git_changes_root(cwd: &std::path::Path) -> Result<PathBuf, String> {
    crate::git::worktree_root(cwd)
        .ok_or("No available Git worktree for this session.")?
        .canonicalize()
        .map_err(|_| "Worktree unavailable.".into())
}

#[cfg(all(test, unix))]
mod lifecycle_tests;

#[cfg(test)]
mod lock_order_tests {
    use super::*;

    #[test]
    fn effective_directory_releases_tracking_locks_before_procfs_probe() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let mut meta = crate::test_support::test_session_metadata(
            "lock-order-session",
            "Lock order",
            dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        let info = crate::session_types::SessionInfo::baseline_from_metadata(&meta);
        state
            .session_pids
            .lock()
            .unwrap()
            .insert(info.id.clone(), 4242);

        let probed_dir = dir.path().canonicalize().unwrap().display().to_string();
        let (cwd, source) = effective_directory_with_probe(&state, &info, |pids| {
            assert_eq!(pids, &[4242]);
            assert!(
                state.peon.reported_cwd.try_write().is_ok(),
                "peon.reported_cwd must not be held across procfs probing or session_pids locking"
            );
            assert!(
                state.session_pids.try_lock().is_ok(),
                "session_pids must not be held across procfs probing"
            );
            std::collections::HashMap::from([(4242, probed_dir.clone())])
        })
        .unwrap();

        assert_eq!(cwd, PathBuf::from(normalize_windows_path(&probed_dir)));
        assert_eq!(source, GitLocationSource::Process);
    }
}
