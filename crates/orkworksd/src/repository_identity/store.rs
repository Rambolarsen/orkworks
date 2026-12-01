//! Bounded installation-local Git repository identity registry (ADR 0080 / #810 Task 3).
//!
//! Persists v1 repository registrations at
//! `~/.orkworks/repository-identities/v1/registry.json` protected by a retained
//! `registry.lock` advisory lock. Never holds the lock across Git discovery,
//! process launch, workspace leases, or model calls, and never mutates Git
//! repositories, worktrees, or branches.

use super::discovery::{discover_worktree, DiscoveredWorktree};
use super::platform::{open_directory_identity, publish_registry_bytes, RetainedRegistryLock};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use super::records::MAX_REGISTRY_BYTES;
use super::records::{
    generate_registry_epoch, generate_repository_id, RegistrationState, RegistryDocument,
    RepositoryBinding, RepositoryRegistration, ResolvedWorktree, MAX_REGISTRATIONS,
    SCHEMA_VERSION_V1,
};
use super::{RepositoryIdentityError, DISCOVERY_TIMEOUT, REGISTRY_LOCK_TIMEOUT};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::fs;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

const REGISTRY_FILE_NAME: &str = "registry.json";
const LOCK_FILE_NAME: &str = "registry.lock";

/// Internal authorization witness proving enrollment was requested through
/// Electron-authorized run preparation after displaying the local repository
/// locator (ADR 0080). No HTTP route, child/parent report, or ordinary session
/// code path constructs this witness in #810.
#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct ElectronRunPreparationEnrollmentAuthority {
    _private: (),
}

impl ElectronRunPreparationEnrollmentAuthority {
    #[cfg(test)]
    pub(crate) fn for_tests() -> Self {
        Self { _private: () }
    }
}

/// Installation-local repository identity registry store.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct RepositoryIdentityStore {
    registry_dir: PathBuf,
    registry_path: PathBuf,
    lock_path: PathBuf,
    lock_timeout: Duration,
}

#[allow(dead_code)]
impl RepositoryIdentityStore {
    pub(crate) fn default_registry_dir() -> Result<PathBuf, RepositoryIdentityError> {
        let home = dirs::home_dir().ok_or_else(|| RepositoryIdentityError::Invalid {
            reason: "cannot determine user home directory for repository identity registry".into(),
        })?;
        Ok(home
            .join(".orkworks")
            .join("repository-identities")
            .join("v1"))
    }

    pub(crate) fn new(registry_dir: impl Into<PathBuf>) -> Self {
        let registry_dir = registry_dir.into();
        let registry_path = registry_dir.join(REGISTRY_FILE_NAME);
        let lock_path = registry_dir.join(LOCK_FILE_NAME);
        Self {
            registry_dir,
            registry_path,
            lock_path,
            lock_timeout: REGISTRY_LOCK_TIMEOUT,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_lock_timeout(mut self, timeout: Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }

    pub(crate) fn registry_path(&self) -> &Path {
        &self.registry_path
    }

    pub(crate) fn lock_path(&self) -> &Path {
        &self.lock_path
    }

    /// Resolves an already-registered non-bare worktree from `cwd`.
    /// Never creates registry files/directories or mutates Git state.
    pub(crate) fn resolve_existing(
        &self,
        cwd: &Path,
    ) -> Result<ResolvedWorktree, RepositoryIdentityError> {
        // Run Git discovery strictly outside the registry lock.
        let discovered = discover_worktree(cwd)?;

        let Some(_lock) = self.acquire_existing_dir_lock()? else {
            return Err(RepositoryIdentityError::Unregistered {
                reason: "repository identity registry is not initialized".into(),
            });
        };

        discovered.verify_handles_live()?;
        let Some(doc) = self.load_document_under_lock()? else {
            return Err(RepositoryIdentityError::Unregistered {
                reason: "repository identity registry file does not exist".into(),
            });
        };

        let binding = match_active_registration(&doc, &discovered)?.ok_or_else(|| {
            RepositoryIdentityError::Unregistered {
                reason: "repository is not enrolled in the local identity registry".into(),
            }
        })?;
        discovered.into_resolved_worktree(binding)
    }

    /// Enrolls a non-bare repository family through the internal
    /// Electron-authorized run preparation boundary. Concurrent enrollments of
    /// the same canonical locator and native object serialize under the lock
    /// and return the same `RepositoryBinding`.
    pub(crate) fn enroll(
        &self,
        cwd: &Path,
        _authority: &ElectronRunPreparationEnrollmentAuthority,
    ) -> Result<ResolvedWorktree, RepositoryIdentityError> {
        // Run Git discovery strictly outside the registry lock.
        let discovered = discover_worktree(cwd)?;

        self.ensure_registry_dir()?;
        let _lock = RetainedRegistryLock::acquire(&self.lock_path, self.lock_timeout)?;

        discovered.verify_handles_live()?;
        let mut doc = match self.load_document_under_lock()? {
            Some(existing) => existing,
            None => RegistryDocument {
                schema_version: SCHEMA_VERSION_V1,
                registry_epoch: generate_registry_epoch()?,
                registrations: Vec::new(),
            },
        };

        if let Some(existing_binding) = match_active_registration(&doc, &discovered)? {
            return discovered.into_resolved_worktree(existing_binding);
        }

        if doc.registrations.len() >= MAX_REGISTRATIONS {
            return Err(RepositoryIdentityError::CapacityExceeded {
                reason: format!(
                    "repository identity registry reached its {MAX_REGISTRATIONS}-record limit"
                ),
            });
        }

        let repository_id = generate_repository_id()?;
        if doc
            .registrations
            .iter()
            .any(|reg| reg.repository_id == repository_id)
        {
            return Err(RepositoryIdentityError::Ambiguous {
                reason: "generated repositoryId collided with an existing registration".into(),
            });
        }

        let registration = RepositoryRegistration {
            schema_version: SCHEMA_VERSION_V1,
            registry_epoch: doc.registry_epoch.clone(),
            repository_id,
            canonical_common_directory: discovered.common_git_dir.path_identity().clone(),
            common_directory_object: discovered.common_git_dir.object_identity().clone(),
            state: RegistrationState::Active,
        };
        let binding = registration.to_binding()?;
        doc.registrations.push(registration);
        let encoded = doc.validate_and_encode()?;

        publish_registry_bytes(&self.registry_path, &encoded)?;
        discovered.into_resolved_worktree(binding)
    }

    /// Explicitly retires an active registration matching `expected_binding`.
    /// Retirement fences later revalidation even if the object moves away and
    /// back, and never deletes any repository, worktree, or branch.
    pub(crate) fn retire(
        &self,
        expected_binding: &RepositoryBinding,
    ) -> Result<RepositoryRegistration, RepositoryIdentityError> {
        expected_binding.validate()?;

        let Some(_lock) = self.acquire_existing_dir_lock()? else {
            return Err(RepositoryIdentityError::Unregistered {
                reason: "repository identity registry is not initialized".into(),
            });
        };

        let mut doc = self.load_document_under_lock()?.ok_or_else(|| {
            RepositoryIdentityError::Unregistered {
                reason: "repository identity registry file does not exist".into(),
            }
        })?;

        if doc.registry_epoch != expected_binding.registry_epoch {
            return Err(RepositoryIdentityError::Drift {
                reason: "expected binding belongs to a different registry epoch".into(),
                existing_binding: None,
            });
        }

        let reg = doc
            .registrations
            .iter_mut()
            .find(|reg| reg.repository_id == expected_binding.repository_id)
            .ok_or_else(|| RepositoryIdentityError::Unregistered {
                reason: format!(
                    "repositoryId {} is not present in the registry",
                    expected_binding.repository_id
                ),
            })?;

        let current_binding = reg.to_binding()?;
        if current_binding != *expected_binding {
            return Err(RepositoryIdentityError::Drift {
                reason: "registration fields do not match the expected binding to retire".into(),
                existing_binding: Some(Box::new(current_binding)),
            });
        }

        if reg.state == RegistrationState::Retired {
            return Err(RepositoryIdentityError::Retired {
                reason: format!(
                    "repositoryId {} is already retired",
                    expected_binding.repository_id
                ),
                binding: Box::new(current_binding),
            });
        }

        reg.state = RegistrationState::Retired;
        let retired_snapshot = reg.clone();
        let encoded = doc.validate_and_encode()?;
        publish_registry_bytes(&self.registry_path, &encoded)?;
        Ok(retired_snapshot)
    }

    /// Freshly rediscovers `cwd` outside the lock and verifies that the
    /// registration is still active in the same epoch and that every repository
    /// and source-worktree snapshot field matches `expected_worktree`.
    pub(crate) fn revalidate(
        &self,
        expected_worktree: &ResolvedWorktree,
        cwd: &Path,
    ) -> Result<ResolvedWorktree, RepositoryIdentityError> {
        let started = Instant::now();
        expected_worktree.validate()?;
        let discovered = discover_worktree(cwd)?;

        let Some(_lock) = self.acquire_existing_dir_lock()? else {
            return Err(RepositoryIdentityError::Unregistered {
                reason: "repository identity registry is not initialized".into(),
            });
        };

        discovered.verify_handles_live()?;
        let Some(doc) = self.load_document_under_lock()? else {
            return Err(RepositoryIdentityError::Unregistered {
                reason: "repository identity registry file does not exist".into(),
            });
        };

        let expected_repo = &expected_worktree.repository_binding;
        if doc.registry_epoch != expected_repo.registry_epoch {
            return Err(RepositoryIdentityError::Drift {
                reason: "expected worktree binding belongs to a prior registry epoch".into(),
                existing_binding: None,
            });
        }

        let reg = doc
            .registrations
            .iter()
            .find(|reg| reg.repository_id == expected_repo.repository_id)
            .ok_or_else(|| RepositoryIdentityError::Unregistered {
                reason: format!(
                    "repositoryId {} is not present in the registry",
                    expected_repo.repository_id
                ),
            })?;

        let current_binding = reg.to_binding()?;
        if reg.state == RegistrationState::Retired {
            return Err(RepositoryIdentityError::Retired {
                reason: format!(
                    "repositoryId {} has been retired and cannot be revalidated",
                    expected_repo.repository_id
                ),
                binding: Box::new(current_binding),
            });
        }

        if current_binding != *expected_repo {
            return Err(RepositoryIdentityError::Drift {
                reason: "registered repository binding differs from expected binding".into(),
                existing_binding: Some(Box::new(current_binding)),
            });
        }

        if discovered.common_git_dir.path_identity() != &expected_repo.canonical_common_directory
            || discovered.common_git_dir.object_identity() != &expected_repo.common_directory_object
        {
            return Err(RepositoryIdentityError::Drift {
                reason: "discovered common Git directory drifted from expected repository binding"
                    .into(),
                existing_binding: Some(Box::new(current_binding)),
            });
        }

        let fresh_worktree = discovered.into_resolved_worktree(current_binding.clone())?;
        if fresh_worktree != *expected_worktree {
            return Err(RepositoryIdentityError::Drift {
                reason: "discovered worktree root, private Git directory, or kind drifted from expected snapshot"
                    .into(),
                existing_binding: Some(Box::new(current_binding)),
            });
        }

        if started.elapsed() > DISCOVERY_TIMEOUT {
            return Err(RepositoryIdentityError::Invalid {
                reason: format!(
                    "repository revalidation exceeded {}-second attempt budget",
                    DISCOVERY_TIMEOUT.as_secs()
                ),
            });
        }

        Ok(fresh_worktree)
    }

    /// Explicit recovery reset: publishes a fresh random registry epoch with no
    /// registrations, invalidating all former bindings without removing any
    /// repositories, worktrees, or learning/evidence files.
    pub(crate) fn reset(&self) -> Result<String, RepositoryIdentityError> {
        self.reset_avoiding_epochs(&[])
    }

    /// Supported restoration of an archived/copied registry validates the
    /// archive bytes strictly and publishes a fresh random epoch distinct from
    /// the archive's epoch so old registration IDs and approvals are never
    /// replayed.
    pub(crate) fn restore_as_new_epoch(
        &self,
        archived_bytes: &[u8],
    ) -> Result<String, RepositoryIdentityError> {
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = archived_bytes;
            return Err(RepositoryIdentityError::Unsupported {
                reason: "repository identity registry is unsupported on this platform".into(),
            });
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let archived = RegistryDocument::parse_strict(archived_bytes)?;
            self.reset_avoiding_epochs(&[archived.registry_epoch.as_str()])
        }
    }

    fn reset_avoiding_epochs(&self, avoid: &[&str]) -> Result<String, RepositoryIdentityError> {
        self.ensure_registry_dir()?;
        let _lock = RetainedRegistryLock::acquire(&self.lock_path, self.lock_timeout)?;

        let existing_epoch = self
            .load_document_under_lock()
            .ok()
            .flatten()
            .map(|doc| doc.registry_epoch);

        let mut new_epoch = generate_registry_epoch()?;
        if existing_epoch.as_deref() == Some(new_epoch.as_str())
            || avoid.contains(&new_epoch.as_str())
        {
            new_epoch = generate_registry_epoch()?;
            if existing_epoch.as_deref() == Some(new_epoch.as_str())
                || avoid.contains(&new_epoch.as_str())
            {
                return Err(RepositoryIdentityError::Ambiguous {
                    reason: "failed to generate a distinct new registry epoch".into(),
                });
            }
        }

        let fresh = RegistryDocument {
            schema_version: SCHEMA_VERSION_V1,
            registry_epoch: new_epoch.clone(),
            registrations: Vec::new(),
        };
        let encoded = fresh.validate_and_encode()?;
        publish_registry_bytes(&self.registry_path, &encoded)?;
        Ok(new_epoch)
    }

    fn ensure_registry_dir(&self) -> Result<(), RepositoryIdentityError> {
        if !self.registry_dir.exists() {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            {
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&self.registry_dir)
                    .map_err(|source| RepositoryIdentityError::Io {
                        operation: "create_registry_dir",
                        source,
                    })?;
            }
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            {
                return Err(RepositoryIdentityError::Unsupported {
                    reason: "repository identity registry is unsupported on this platform".into(),
                });
            }
        }
        // Confirm the registry directory sits on a qualified local filesystem.
        let _ = open_directory_identity(&self.registry_dir)?;
        Ok(())
    }

    fn acquire_existing_dir_lock(
        &self,
    ) -> Result<Option<RetainedRegistryLock>, RepositoryIdentityError> {
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            return Err(RepositoryIdentityError::Unsupported {
                reason: "repository identity registry is unsupported on this platform".into(),
            });
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        match fs::symlink_metadata(&self.registry_dir) {
            Ok(_) => {
                let lock = RetainedRegistryLock::acquire(&self.lock_path, self.lock_timeout)?;
                Ok(Some(lock))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(RepositoryIdentityError::Io {
                operation: "stat_registry_dir",
                source,
            }),
        }
    }

    fn load_document_under_lock(
        &self,
    ) -> Result<Option<RegistryDocument>, RepositoryIdentityError> {
        let bytes = match read_bounded_registry_file(&self.registry_path) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Ok(None),
            Err(err) => return Err(err),
        };
        let doc = RegistryDocument::parse_strict(&bytes)?;
        Ok(Some(doc))
    }
}

fn match_active_registration(
    doc: &RegistryDocument,
    discovered: &DiscoveredWorktree,
) -> Result<Option<RepositoryBinding>, RepositoryIdentityError> {
    let target_locator = discovered.common_git_dir.path_identity();
    let target_object = discovered.common_git_dir.object_identity();

    let mut exact_match: Option<RepositoryBinding> = None;
    let mut locator_drift: Option<RepositoryBinding> = None;
    let mut object_drift: Option<RepositoryBinding> = None;

    for reg in doc
        .registrations
        .iter()
        .filter(|reg| reg.state == RegistrationState::Active)
    {
        let same_locator = &reg.canonical_common_directory == target_locator;
        let same_object = &reg.common_directory_object == target_object;
        match (same_locator, same_object) {
            (true, true) => {
                if exact_match.is_some() {
                    return Err(RepositoryIdentityError::Ambiguous {
                        reason: "multiple active registrations match locator and object".into(),
                    });
                }
                exact_match = Some(reg.to_binding()?);
            }
            (true, false) => {
                locator_drift = Some(reg.to_binding()?);
            }
            (false, true) => {
                object_drift = Some(reg.to_binding()?);
            }
            (false, false) => {}
        }
    }

    if let Some(binding) = exact_match {
        if locator_drift.is_some() || object_drift.is_some() {
            return Err(RepositoryIdentityError::Ambiguous {
                reason: "conflicting active registrations exist for locator or object".into(),
            });
        }
        return Ok(Some(binding));
    }

    if let Some(existing) = locator_drift {
        return Err(RepositoryIdentityError::Drift {
            reason:
                "registered canonical common directory now resolves to a different native object"
                    .into(),
            existing_binding: Some(Box::new(existing)),
        });
    }

    if let Some(existing) = object_drift {
        return Err(RepositoryIdentityError::Drift {
            reason: "registered native common-directory object is active at a different canonical locator"
                .into(),
            existing_binding: Some(Box::new(existing)),
        });
    }

    Ok(None)
}

fn read_bounded_registry_file(path: &Path) -> Result<Option<Vec<u8>>, RepositoryIdentityError> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        // Open with O_NONBLOCK so a corrupt FIFO at `registry.json` cannot
        // block open() indefinitely before the regular-file check rejects it.
        let file = match fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(path)
        {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) if err.raw_os_error() == Some(libc::ELOOP) => {
                return Err(RepositoryIdentityError::Corrupt {
                    reason: "registry file must not be a symbolic link".into(),
                });
            }
            Err(source) => {
                return Err(RepositoryIdentityError::Io {
                    operation: "open_registry_file",
                    source,
                });
            }
        };

        let meta = file
            .metadata()
            .map_err(|source| RepositoryIdentityError::Io {
                operation: "stat_registry_file",
                source,
            })?;
        if !meta.is_file() {
            return Err(RepositoryIdentityError::Corrupt {
                reason: "registry path is not a regular file".into(),
            });
        }

        let mut bytes = Vec::new();
        file.take((MAX_REGISTRY_BYTES as u64).saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|source| RepositoryIdentityError::Io {
                operation: "read_registry_file",
                source,
            })?;
        if bytes.len() > MAX_REGISTRY_BYTES {
            return Err(RepositoryIdentityError::Corrupt {
                reason: format!("registry file exceeds {MAX_REGISTRY_BYTES} byte limit"),
            });
        }
        Ok(Some(bytes))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        Err(RepositoryIdentityError::Unsupported {
            reason: "repository identity registry is unsupported on this platform".into(),
        })
    }
}

#[cfg(test)]
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod tests {
    use super::*;
    use crate::repository_identity::platform::tests::qualified_fixture_tempdir;
    use crate::repository_identity::records::WorktreeKind;
    use crate::repository_identity::{DirectoryObjectIdentity, PathIdentity};
    use std::process::Command;
    use std::sync::{Arc, Barrier};

    fn run_git(cwd: &Path, args: &[&str]) {
        let path_env = std::env::var_os("PATH").unwrap_or_default();
        let output = Command::new("git")
            .current_dir(cwd)
            .env_clear()
            .env("PATH", path_env)
            .env("HOME", cwd)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "OrkWorks Test")
            .env("GIT_AUTHOR_EMAIL", "test@orkworks.invalid")
            .env("GIT_COMMITTER_NAME", "OrkWorks Test")
            .env("GIT_COMMITTER_EMAIL", "test@orkworks.invalid")
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn init_repo(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        run_git(dir, &["init"]);
        fs::write(dir.join("README.md"), "fixture\n").unwrap();
        run_git(dir, &["add", "README.md"]);
        run_git(dir, &["commit", "-m", "initial"]);
    }

    #[test]
    fn enroll_resolve_linked_alias_clone_and_revalidate_lifecycle() {
        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };
        let store = RepositoryIdentityStore::new(root.path().join("registry-v1"));
        let auth = ElectronRunPreparationEnrollmentAuthority::for_tests();

        let primary = root.path().join("main");
        init_repo(&primary);
        let linked = root.path().join("linked");
        run_git(
            &primary,
            &["worktree", "add", "-b", "wt", linked.to_str().unwrap()],
        );
        let alias = root.path().join("alias");
        std::os::unix::fs::symlink(&primary, &alias).unwrap();
        let clone = root.path().join("clone");
        run_git(
            root.path(),
            &["clone", primary.to_str().unwrap(), clone.to_str().unwrap()],
        );

        // Before enrollment, resolve_existing fails closed without creating registry files.
        assert_eq!(
            store.resolve_existing(&primary).unwrap_err().code(),
            "identity_unregistered"
        );
        assert!(!store.registry_path().exists());

        // Enroll primary; linked worktree and alias share repositoryBinding, with distinct worktree snapshots.
        let enrolled_primary = store.enroll(&primary, &auth).unwrap();
        assert_eq!(enrolled_primary.kind, WorktreeKind::Primary);

        let resolved_alias = store.resolve_existing(&alias).unwrap();
        assert_eq!(resolved_alias, enrolled_primary);

        let resolved_linked = store.resolve_existing(&linked).unwrap();
        assert_eq!(resolved_linked.kind, WorktreeKind::Linked);
        assert_eq!(
            resolved_linked.repository_binding,
            enrolled_primary.repository_binding
        );
        assert_ne!(
            resolved_linked.worktree_binding_digest,
            enrolled_primary.worktree_binding_digest
        );

        // Revalidating primary at linked worktree (same family, different worktree) fails with drift!
        assert_eq!(
            store
                .revalidate(&enrolled_primary, &linked)
                .unwrap_err()
                .code(),
            "identity_drift"
        );
        assert_eq!(
            store.revalidate(&enrolled_primary, &primary).unwrap(),
            enrolled_primary
        );
        assert_eq!(
            store.revalidate(&resolved_linked, &linked).unwrap(),
            resolved_linked
        );

        // Independent clone remains unregistered and gets a distinct repositoryId on enrollment.
        assert_eq!(
            store.resolve_existing(&clone).unwrap_err().code(),
            "identity_unregistered"
        );
        let enrolled_clone = store.enroll(&clone, &auth).unwrap();
        assert_ne!(
            enrolled_clone.repository_binding.repository_id,
            enrolled_primary.repository_binding.repository_id
        );
        assert_eq!(
            enrolled_clone.repository_binding.registry_epoch,
            enrolled_primary.repository_binding.registry_epoch
        );
    }

    #[test]
    fn replacement_relocation_retirement_and_move_away_and_back_fencing() {
        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };
        let store = RepositoryIdentityStore::new(root.path().join("registry-v1"));
        let auth = ElectronRunPreparationEnrollmentAuthority::for_tests();

        let repo_a = root.path().join("repo-a");
        let repo_moved = root.path().join("repo-moved");
        init_repo(&repo_a);

        let enrolled_a = store.enroll(&repo_a, &auth).unwrap();

        // 1. Relocation: moving the same common-directory object to a new path returns
        // `identity_drift` with the exact existing binding reference and blocks enrollment.
        fs::rename(&repo_a, &repo_moved).unwrap();
        let err_resolve = store.resolve_existing(&repo_moved).unwrap_err();
        assert_eq!(err_resolve.code(), "identity_drift");
        match err_resolve {
            RepositoryIdentityError::Drift {
                existing_binding, ..
            } => assert_eq!(
                existing_binding.as_deref(),
                Some(&enrolled_a.repository_binding)
            ),
            other => panic!("expected Drift, got {other:?}"),
        }
        assert_eq!(
            store.enroll(&repo_moved, &auth).unwrap_err().code(),
            "identity_drift"
        );

        // 2. Replacement at the original path (new common-directory inode at old locator)
        // also fails with `identity_drift` and blocks enrollment until explicit retirement.
        init_repo(&repo_a);
        assert_eq!(
            store.resolve_existing(&repo_a).unwrap_err().code(),
            "identity_drift"
        );
        assert_eq!(
            store.enroll(&repo_a, &auth).unwrap_err().code(),
            "identity_drift"
        );

        // 3. Explicit retirement of `enrolled_a` unblocks enrollment of the relocated repo
        // with a brand-new repositoryId, while preserving worktrees on disk.
        let retired_a = store.retire(&enrolled_a.repository_binding).unwrap();
        assert_eq!(retired_a.state, RegistrationState::Retired);
        assert!(repo_moved.exists() && repo_a.exists());

        // Re-retiring an already retired binding fails closed with `identity_retired`.
        assert_eq!(
            store
                .retire(&enrolled_a.repository_binding)
                .unwrap_err()
                .code(),
            "identity_retired"
        );

        let enrolled_moved = store.enroll(&repo_moved, &auth).unwrap();
        assert_ne!(
            enrolled_moved.repository_binding.repository_id,
            enrolled_a.repository_binding.repository_id
        );

        // 4. Moving away and back: remove replacement, move `repo_moved` back to `repo_a`.
        // Neither the original retired ID (`enrolled_a`) nor `enrolled_moved` can reactivate/validate;
        // retiring `enrolled_moved` and enrolling yields a third distinct repositoryId!
        fs::remove_dir_all(&repo_a).unwrap();
        fs::rename(&repo_moved, &repo_a).unwrap();
        assert_eq!(
            store.revalidate(&enrolled_a, &repo_a).unwrap_err().code(),
            "identity_retired"
        );
        assert_eq!(
            store
                .revalidate(&enrolled_moved, &repo_a)
                .unwrap_err()
                .code(),
            "identity_drift"
        );
        assert_eq!(
            store.enroll(&repo_a, &auth).unwrap_err().code(),
            "identity_drift"
        );

        store.retire(&enrolled_moved.repository_binding).unwrap();
        assert_eq!(
            store
                .revalidate(&enrolled_moved, &repo_a)
                .unwrap_err()
                .code(),
            "identity_retired"
        );
        let enrolled_returned = store.enroll(&repo_a, &auth).unwrap();
        assert_ne!(
            enrolled_returned.repository_binding.repository_id,
            enrolled_a.repository_binding.repository_id
        );
        assert_ne!(
            enrolled_returned.repository_binding.repository_id,
            enrolled_moved.repository_binding.repository_id
        );
        // Original retired binding still cannot revalidate even at its original path/object!
        assert_eq!(
            store.revalidate(&enrolled_a, &repo_a).unwrap_err().code(),
            "identity_retired"
        );
    }

    #[test]
    fn concurrent_enrollment_serializes_to_single_registration() {
        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };
        let store = Arc::new(RepositoryIdentityStore::new(
            root.path().join("registry-v1"),
        ));
        let repo = Arc::new(root.path().join("concurrent-repo"));
        init_repo(&repo);

        let threads = 6;
        let barrier = Arc::new(Barrier::new(threads));
        let mut handles = Vec::with_capacity(threads);
        for _ in 0..threads {
            let store = Arc::clone(&store);
            let repo = Arc::clone(&repo);
            let barrier = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                let auth = ElectronRunPreparationEnrollmentAuthority::for_tests();
                barrier.wait();
                store.enroll(&repo, &auth).unwrap()
            }));
        }

        let results: Vec<ResolvedWorktree> =
            handles.into_iter().map(|h| h.join().unwrap()).collect();
        let first = &results[0];
        for item in &results[1..] {
            assert_eq!(item, first);
        }

        let raw = fs::read(store.registry_path()).unwrap();
        let doc = RegistryDocument::parse_strict(&raw).unwrap();
        assert_eq!(doc.registrations.len(), 1);
    }

    #[test]
    fn corruption_blocks_resolution_and_enrollment_until_explicit_reset_or_restore() {
        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };
        let store = RepositoryIdentityStore::new(root.path().join("registry-v1"));
        let auth = ElectronRunPreparationEnrollmentAuthority::for_tests();

        let repo = root.path().join("repo");
        init_repo(&repo);
        let original = store.enroll(&repo, &auth).unwrap();
        let valid_archive = fs::read(store.registry_path()).unwrap();

        // Corrupt registry bytes on disk -> both resolve and enroll fail closed with `identity_corrupt`.
        fs::write(store.registry_path(), b"{not-valid-json").unwrap();
        assert_eq!(
            store.resolve_existing(&repo).unwrap_err().code(),
            "identity_corrupt"
        );
        assert_eq!(
            store.enroll(&repo, &auth).unwrap_err().code(),
            "identity_corrupt"
        );
        assert_eq!(
            store.revalidate(&original, &repo).unwrap_err().code(),
            "identity_corrupt"
        );

        // Explicit reset creates a new epoch and invalidates the old binding.
        let epoch_after_reset = store.reset().unwrap();
        assert_ne!(
            epoch_after_reset,
            original.repository_binding.registry_epoch
        );
        assert_eq!(
            store.revalidate(&original, &repo).unwrap_err().code(),
            "identity_drift"
        );
        assert_eq!(
            store.resolve_existing(&repo).unwrap_err().code(),
            "identity_unregistered"
        );

        // Supported archive restore rejects corrupt archives, and for a valid archive
        // creates a fresh distinct epoch without replaying old registrations.
        assert_eq!(
            store.restore_as_new_epoch(b"{corrupt").unwrap_err().code(),
            "identity_corrupt"
        );
        let epoch_after_restore = store.restore_as_new_epoch(&valid_archive).unwrap();
        assert_ne!(
            epoch_after_restore,
            original.repository_binding.registry_epoch
        );
        assert_ne!(epoch_after_restore, epoch_after_reset);
        assert_eq!(
            store.resolve_existing(&repo).unwrap_err().code(),
            "identity_unregistered"
        );
        // Re-enrolling under the restored epoch creates a new binding; repo files untouched.
        let re_enrolled = store.enroll(&repo, &auth).unwrap();
        assert_eq!(
            re_enrolled.repository_binding.registry_epoch,
            epoch_after_restore
        );
        assert!(repo.join("README.md").exists());

        // Symlinked registry file fails closed as `identity_corrupt` (O_NOFOLLOW).
        let decoy = root.path().join("decoy-registry.json");
        fs::write(&decoy, &valid_archive).unwrap();
        fs::remove_file(store.registry_path()).unwrap();
        std::os::unix::fs::symlink(&decoy, store.registry_path()).unwrap();
        assert_eq!(
            store.resolve_existing(&repo).unwrap_err().code(),
            "identity_corrupt"
        );
        fs::remove_file(store.registry_path()).unwrap();

        // Oversized registry file (> 8 MiB) fails closed as `identity_corrupt`.
        let oversized = vec![b' '; MAX_REGISTRY_BYTES + 1];
        fs::write(store.registry_path(), &oversized).unwrap();
        assert_eq!(
            store.resolve_existing(&repo).unwrap_err().code(),
            "identity_corrupt"
        );
        fs::remove_file(store.registry_path()).unwrap();

        // FIFO at `registry.json` must fail closed immediately as `identity_corrupt`
        // without blocking open(), and explicit `reset()` must recover cleanly.
        let fifo_c = std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(
            store.registry_path().as_os_str(),
        ))
        .unwrap();
        // SAFETY: `fifo_c` is a valid NUL-terminated path string in our tempdir.
        let mkfifo_rc = unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) };
        assert_eq!(
            mkfifo_rc,
            0,
            "mkfifo failed: {}",
            std::io::Error::last_os_error()
        );
        assert_eq!(
            store.resolve_existing(&repo).unwrap_err().code(),
            "identity_corrupt"
        );
        assert_eq!(
            store.enroll(&repo, &auth).unwrap_err().code(),
            "identity_corrupt"
        );
        let epoch_after_fifo_reset = store.reset().unwrap();
        assert_ne!(epoch_after_fifo_reset, epoch_after_restore);
        assert_eq!(
            store.resolve_existing(&repo).unwrap_err().code(),
            "identity_unregistered"
        );
    }

    #[test]
    fn capacity_exhaustion_blocks_new_enrollment_while_preserving_existing_records() {
        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };
        let store = RepositoryIdentityStore::new(root.path().join("registry-v1"));
        let auth = ElectronRunPreparationEnrollmentAuthority::for_tests();

        let existing_repo = root.path().join("existing");
        let overflow_repo = root.path().join("overflow");
        init_repo(&existing_repo);
        init_repo(&overflow_repo);

        let enrolled_existing = store.enroll(&existing_repo, &auth).unwrap();
        let mut doc =
            RegistryDocument::parse_strict(&fs::read(store.registry_path()).unwrap()).unwrap();

        // Fill remaining 1,023 slots with valid distinct retired records up to exact 1,024 cap.
        for idx in 1..MAX_REGISTRATIONS {
            doc.registrations.push(RepositoryRegistration {
                schema_version: SCHEMA_VERSION_V1,
                registry_epoch: doc.registry_epoch.clone(),
                repository_id: format!("repo-{idx:032x}"),
                canonical_common_directory: PathIdentity::from_unix_bytes(
                    format!("/synthetic/repo-{idx}/.git").as_bytes(),
                )
                .unwrap(),
                common_directory_object: DirectoryObjectIdentity::new(
                    "unix",
                    1,
                    "999999",
                    format!("{idx}"),
                )
                .unwrap(),
                state: RegistrationState::Retired,
            });
        }
        assert_eq!(doc.registrations.len(), MAX_REGISTRATIONS);
        let encoded = doc.validate_and_encode().unwrap();
        publish_registry_bytes(store.registry_path(), &encoded).unwrap();

        // New enrollment fails closed with `identity_capacity_exceeded` and never evicts.
        assert_eq!(
            store.enroll(&overflow_repo, &auth).unwrap_err().code(),
            "identity_capacity_exceeded"
        );
        // Existing active registration stays fully resolvable, idempotently enrollable, and revalidatable.
        assert_eq!(
            store.resolve_existing(&existing_repo).unwrap(),
            enrolled_existing
        );
        assert_eq!(
            store.enroll(&existing_repo, &auth).unwrap(),
            enrolled_existing
        );
        assert_eq!(
            store
                .revalidate(&enrolled_existing, &existing_repo)
                .unwrap(),
            enrolled_existing
        );
    }

    #[test]
    fn lock_contention_fails_closed_within_bounded_timeout() {
        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };
        let store = RepositoryIdentityStore::new(root.path().join("registry-v1"))
            .with_lock_timeout(Duration::from_millis(60));
        let auth = ElectronRunPreparationEnrollmentAuthority::for_tests();

        let repo = root.path().join("repo");
        init_repo(&repo);
        let _ = store.enroll(&repo, &auth).unwrap();

        // Hold the retained advisory lock externally and confirm resolve_existing times out cleanly.
        let held =
            RetainedRegistryLock::acquire(store.lock_path(), Duration::from_millis(200)).unwrap();
        assert_eq!(
            store.resolve_existing(&repo).unwrap_err().code(),
            "identity_lock_timeout"
        );
        drop(held);
        store.resolve_existing(&repo).unwrap();
    }
}

#[cfg(test)]
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod unqualified_platform_tests {
    use super::*;
    use crate::repository_identity::records::WorktreeKind;
    use crate::repository_identity::{DirectoryObjectIdentity, PathIdentity};

    #[test]
    fn store_operations_fail_closed_on_unqualified_platforms() {
        let dir = tempfile::tempdir().unwrap();
        let store = RepositoryIdentityStore::new(dir.path().join("registry-v1"));
        let auth = ElectronRunPreparationEnrollmentAuthority::for_tests();
        let synthetic_binding = RepositoryBinding::new(
            "00000000000000000000000000000000".into(),
            "repo-11111111111111111111111111111111".into(),
            PathIdentity::from_unix_bytes(b"/fixture/main/.git").unwrap(),
            DirectoryObjectIdentity::new("unix", 1, "7", "42").unwrap(),
        )
        .unwrap();
        let synthetic_worktree = ResolvedWorktree::new(
            synthetic_binding.clone(),
            PathIdentity::from_unix_bytes(b"/fixture/main").unwrap(),
            DirectoryObjectIdentity::new("unix", 1, "7", "10").unwrap(),
            PathIdentity::from_unix_bytes(b"/fixture/main/.git").unwrap(),
            DirectoryObjectIdentity::new("unix", 1, "7", "42").unwrap(),
            WorktreeKind::Primary,
        )
        .unwrap();

        assert_eq!(
            store.resolve_existing(dir.path()).unwrap_err().code(),
            "identity_unsupported"
        );
        assert_eq!(
            store.enroll(dir.path(), &auth).unwrap_err().code(),
            "identity_unsupported"
        );
        assert_eq!(
            store.retire(&synthetic_binding).unwrap_err().code(),
            "identity_unsupported"
        );
        assert_eq!(
            store
                .revalidate(&synthetic_worktree, dir.path())
                .unwrap_err()
                .code(),
            "identity_unsupported"
        );
        assert_eq!(store.reset().unwrap_err().code(), "identity_unsupported");
        assert_eq!(
            store.restore_as_new_epoch(b"{}").unwrap_err().code(),
            "identity_unsupported"
        );
    }
}
