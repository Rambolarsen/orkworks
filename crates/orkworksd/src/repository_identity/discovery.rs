//! Explicit-CWD `git2` worktree discovery and bounded linkage verification
//! (ADR 0080 / #810 Task 2).
//!
//! Discovers only from the explicitly supplied existing working directory,
//! ignores inherited `GIT_*` routing variables (`RepositoryOpenFlags::empty()`),
//! rejects bare/non-Git directories, verifies `.git` / `commondir` /
//! linked-worktree / separate-Git-dir linkage within the 32-link and 64 KiB
//! traversal budget, and binds every directory to an opened native handle.

use super::platform::{open_directory_identity, OpenedDirectoryIdentity};
use super::records::{RepositoryBinding, ResolvedWorktree, WorktreeKind};
use super::{RepositoryIdentityError, DISCOVERY_TIMEOUT};
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(crate) const MAX_ADMIN_LINKS: usize = 32;
pub(crate) const MAX_ADMIN_LINK_BYTES: usize = 64 * 1024;

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct DiscoveredWorktree {
    pub(crate) root: OpenedDirectoryIdentity,
    pub(crate) private_git_dir: OpenedDirectoryIdentity,
    pub(crate) common_git_dir: OpenedDirectoryIdentity,
    pub(crate) kind: WorktreeKind,
}

#[allow(dead_code)]
impl DiscoveredWorktree {
    pub(crate) fn verify_handles_live(&self) -> Result<(), RepositoryIdentityError> {
        self.root.verify_handle_live()?;
        self.private_git_dir.verify_handle_live()?;
        self.common_git_dir.verify_handle_live()?;
        Ok(())
    }

    pub(crate) fn into_resolved_worktree(
        &self,
        repository_binding: RepositoryBinding,
    ) -> Result<ResolvedWorktree, RepositoryIdentityError> {
        ResolvedWorktree::new(
            repository_binding,
            self.root.path_identity().clone(),
            self.root.object_identity().clone(),
            self.private_git_dir.path_identity().clone(),
            self.private_git_dir.object_identity().clone(),
            self.kind,
        )
    }
}

struct TraversalBudget {
    links_used: usize,
    bytes_used: usize,
}

impl TraversalBudget {
    fn new() -> Self {
        Self {
            links_used: 0,
            bytes_used: 0,
        }
    }

    fn read_admin_file(&mut self, path: &Path) -> Result<Vec<u8>, RepositoryIdentityError> {
        self.links_used = self.links_used.saturating_add(1);
        if self.links_used > MAX_ADMIN_LINKS {
            return Err(RepositoryIdentityError::Invalid {
                reason: format!(
                    "Git administrative linkage exceeded {MAX_ADMIN_LINKS}-link traversal bound"
                ),
            });
        }
        let remaining = MAX_ADMIN_LINK_BYTES.saturating_sub(self.bytes_used);
        let file = {
            let mut opts = fs::OpenOptions::new();
            opts.read(true);
            #[cfg(unix)]
            opts.custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC);
            opts.open(path)
                .map_err(|source| RepositoryIdentityError::Io {
                    operation: "open_git_admin_link",
                    source,
                })?
        };
        let meta = file
            .metadata()
            .map_err(|source| RepositoryIdentityError::Io {
                operation: "stat_git_admin_link",
                source,
            })?;
        if !meta.is_file() {
            return Err(RepositoryIdentityError::Invalid {
                reason: "Git administrative link path is not a regular file".into(),
            });
        }
        let mut buf = Vec::new();
        file.take((remaining as u64).saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|source| RepositoryIdentityError::Io {
                operation: "read_git_admin_link",
                source,
            })?;
        if buf.len() > remaining {
            return Err(RepositoryIdentityError::Invalid {
                reason: format!(
                    "Git administrative linkage exceeded {MAX_ADMIN_LINK_BYTES}-byte traversal bound"
                ),
            });
        }
        self.bytes_used += buf.len();
        Ok(buf)
    }
}

/// Discovers a non-bare Git worktree from `cwd`, verifying exact `.git`,
/// `commondir`, and linked-worktree relationships with handle-backed native
/// directory identities. Never mutates Git state or scans neighboring repos.
#[allow(dead_code)]
pub(crate) fn discover_worktree(cwd: &Path) -> Result<DiscoveredWorktree, RepositoryIdentityError> {
    let started = Instant::now();
    let cwd_handle = open_directory_identity(cwd)?;

    // Open only from the explicit canonical cwd without `FROM_ENV`, ignoring
    // inherited `GIT_DIR`, `GIT_WORK_TREE`, and `GIT_COMMON_DIR`.
    let repo = git2::Repository::open_ext(
        cwd_handle.canonical_path(),
        git2::RepositoryOpenFlags::empty(),
        &[] as &[&OsStr],
    )
    .map_err(|err| RepositoryIdentityError::Invalid {
        reason: format!("no valid Git repository discovered from cwd: {err}"),
    })?;

    if repo.is_bare() {
        return Err(RepositoryIdentityError::Invalid {
            reason: "bare Git repository cannot resolve as a non-bare worktree".into(),
        });
    }
    let workdir = repo
        .workdir()
        .ok_or_else(|| RepositoryIdentityError::Invalid {
            reason: "discovered Git repository has no working tree".into(),
        })?;

    let root = open_directory_identity(workdir)?;
    let private_git_dir = open_directory_identity(repo.path())?;
    let common_git_dir = open_directory_identity(repo.commondir())?;

    if !cwd_handle
        .canonical_path()
        .starts_with(root.canonical_path())
    {
        return Err(RepositoryIdentityError::Invalid {
            reason: "explicit cwd does not reside inside discovered worktree root".into(),
        });
    }
    if cwd_handle
        .canonical_path()
        .starts_with(private_git_dir.canonical_path())
        || cwd_handle
            .canonical_path()
            .starts_with(common_git_dir.canonical_path())
    {
        return Err(RepositoryIdentityError::Invalid {
            reason: "explicit cwd inside Git administrative metadata directory is not a worktree"
                .into(),
        });
    }

    let mut budget = TraversalBudget::new();
    let kind = verify_git_linkage(&repo, &root, &private_git_dir, &common_git_dir, &mut budget)?;

    let discovered = DiscoveredWorktree {
        root,
        private_git_dir,
        common_git_dir,
        kind,
    };
    discovered.verify_handles_live()?;
    if started.elapsed() > DISCOVERY_TIMEOUT {
        return Err(RepositoryIdentityError::Invalid {
            reason: format!(
                "repository discovery exceeded {}-second attempt budget",
                DISCOVERY_TIMEOUT.as_secs()
            ),
        });
    }
    Ok(discovered)
}

fn verify_git_linkage(
    repo: &git2::Repository,
    root: &OpenedDirectoryIdentity,
    private_git_dir: &OpenedDirectoryIdentity,
    common_git_dir: &OpenedDirectoryIdentity,
    budget: &mut TraversalBudget,
) -> Result<WorktreeKind, RepositoryIdentityError> {
    let dot_git = root.canonical_path().join(".git");
    let dot_git_meta = fs::metadata(&dot_git).map_err(|err| RepositoryIdentityError::Invalid {
        reason: format!("worktree root has no accessible .git entry: {err}"),
    })?;

    if dot_git_meta.is_dir() {
        if repo.is_worktree() {
            return Err(RepositoryIdentityError::Invalid {
                reason:
                    "contradictory layout: .git is a directory but git2 reports linked worktree"
                        .into(),
            });
        }
        let dot_git_handle = open_directory_identity(&dot_git)?;
        require_same_dir(
            &dot_git_handle,
            private_git_dir,
            ".git directory does not match git2 private Git directory",
        )?;
        require_same_dir(
            private_git_dir,
            common_git_dir,
            "primary .git directory does not match common Git directory",
        )?;
        return Ok(WorktreeKind::Primary);
    }

    if !dot_git_meta.is_file() {
        return Err(RepositoryIdentityError::Invalid {
            reason: ".git entry at worktree root must be a directory or gitfile".into(),
        });
    }

    // Follow `.git` gitfile chain (never assume `.git` file implies linked worktree!).
    let resolved_gitdir_path = follow_gitfile_chain(&dot_git, budget)?;
    let resolved_gitdir_handle = open_directory_identity(&resolved_gitdir_path)?;
    require_same_dir(
        &resolved_gitdir_handle,
        private_git_dir,
        "gitfile target does not match git2 private Git directory",
    )?;

    let commondir_file = private_git_dir.canonical_path().join("commondir");
    if repo.is_worktree() {
        if !commondir_file.is_file() {
            return Err(RepositoryIdentityError::Invalid {
                reason: "linked worktree private Git directory is missing commondir file".into(),
            });
        }
        let commondir_rel = budget.read_admin_file(&commondir_file)?;
        let commondir_target = resolve_relative_admin_path_bytes(
            private_git_dir.canonical_path(),
            trim_trailing_line_endings(&commondir_rel),
        )?;
        let commondir_handle = open_directory_identity(&commondir_target)?;
        require_same_dir(
            &commondir_handle,
            common_git_dir,
            "linked worktree commondir file does not match git2 common directory",
        )?;
        if private_git_dir.object_identity() == common_git_dir.object_identity() {
            return Err(RepositoryIdentityError::Invalid {
                reason: "linked worktree private and common Git directories must be distinct"
                    .into(),
            });
        }

        // Verify bidirectional worktree registration:
        // 1. private_git_dir sits directly under common_git_dir/worktrees/
        // 2. private_git_dir/gitdir points back to root/.git
        let expected_worktrees_parent =
            open_directory_identity(&common_git_dir.canonical_path().join("worktrees"))?;
        let actual_private_parent = private_git_dir.canonical_path().parent().ok_or_else(|| {
            RepositoryIdentityError::Invalid {
                reason: "linked worktree private Git directory has no parent".into(),
            }
        })?;
        let actual_parent_handle = open_directory_identity(actual_private_parent)?;
        require_same_dir(
            &actual_parent_handle,
            &expected_worktrees_parent,
            "linked worktree private Git directory is not registered under common/worktrees",
        )?;

        let backpointer_file = private_git_dir.canonical_path().join("gitdir");
        if !backpointer_file.is_file() {
            return Err(RepositoryIdentityError::Invalid {
                reason: "linked worktree private Git directory is missing gitdir back-pointer"
                    .into(),
            });
        }
        let backpointer_raw = budget.read_admin_file(&backpointer_file)?;
        let backpointer_target = resolve_relative_admin_path_bytes(
            private_git_dir.canonical_path(),
            trim_trailing_line_endings(&backpointer_raw),
        )?;
        let backpointer_root =
            backpointer_target
                .parent()
                .ok_or_else(|| RepositoryIdentityError::Invalid {
                    reason: "linked worktree gitdir back-pointer has no parent worktree root"
                        .into(),
                })?;
        if backpointer_target.file_name() != Some(OsStr::new(".git")) {
            return Err(RepositoryIdentityError::Invalid {
                reason: "linked worktree gitdir back-pointer must target worktree .git".into(),
            });
        }
        let backpointer_root_handle = open_directory_identity(backpointer_root)?;
        require_same_dir(
            &backpointer_root_handle,
            root,
            "linked worktree gitdir back-pointer does not match discovered worktree root",
        )?;

        return Ok(WorktreeKind::Linked);
    }

    // Non-linked `.git` file (separate Git directory or submodule):
    // A valid primary/separate-Git-dir/submodule checkout must always have
    // `private_git_dir == common_git_dir`. Any one-way `commondir` pointing to
    // a different common directory without bidirectional linked-worktree
    // registration must fail closed.
    if commondir_file.is_file() {
        let commondir_rel = budget.read_admin_file(&commondir_file)?;
        let commondir_target = resolve_relative_admin_path_bytes(
            private_git_dir.canonical_path(),
            trim_trailing_line_endings(&commondir_rel),
        )?;
        let commondir_handle = open_directory_identity(&commondir_target)?;
        require_same_dir(
            &commondir_handle,
            common_git_dir,
            "commondir file does not match git2 common directory",
        )?;
    }
    require_same_dir(
        private_git_dir,
        common_git_dir,
        "non-linked .git file private and common directories must match",
    )?;
    Ok(WorktreeKind::Primary)
}

fn follow_gitfile_chain(
    start_gitfile: &Path,
    budget: &mut TraversalBudget,
) -> Result<PathBuf, RepositoryIdentityError> {
    let mut current = start_gitfile.to_path_buf();
    loop {
        let content = budget.read_admin_file(&current)?;
        let raw_target = parse_gitdir_target_bytes(&content)?;
        let base_dir = current
            .parent()
            .ok_or_else(|| RepositoryIdentityError::Invalid {
                reason: "gitfile has no parent directory".into(),
            })?;
        let next = resolve_relative_admin_path_bytes(base_dir, raw_target)?;
        let meta = fs::metadata(&next).map_err(|err| RepositoryIdentityError::Invalid {
            reason: format!("gitfile target is inaccessible: {err}"),
        })?;
        if meta.is_dir() {
            return Ok(next);
        }
        if meta.is_file() {
            current = next;
            continue;
        }
        return Err(RepositoryIdentityError::Invalid {
            reason: "gitfile target is neither a directory nor a chained gitfile".into(),
        });
    }
}

fn trim_trailing_line_endings(bytes: &[u8]) -> &[u8] {
    let mut end = bytes.len();
    while end > 0 && matches!(bytes[end - 1], b'\r' | b'\n') {
        end -= 1;
    }
    &bytes[..end]
}

fn parse_gitdir_target_bytes(content: &[u8]) -> Result<&[u8], RepositoryIdentityError> {
    let trimmed = trim_trailing_line_endings(content);
    if trimmed.is_empty() {
        return Err(RepositoryIdentityError::Invalid {
            reason: "empty .git gitfile".into(),
        });
    }
    let after_prefix =
        trimmed
            .strip_prefix(b"gitdir:")
            .ok_or_else(|| RepositoryIdentityError::Invalid {
                reason: "malformed .git gitfile: missing 'gitdir:' prefix".into(),
            })?;
    let start = after_prefix
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(after_prefix.len());
    let target = &after_prefix[start..];
    if target.is_empty() {
        return Err(RepositoryIdentityError::Invalid {
            reason: "malformed .git gitfile: empty gitdir target".into(),
        });
    }
    Ok(target)
}

fn resolve_relative_admin_path_bytes(
    base_dir: &Path,
    raw_target: &[u8],
) -> Result<PathBuf, RepositoryIdentityError> {
    if raw_target.is_empty() || raw_target.contains(&0) {
        return Err(RepositoryIdentityError::Invalid {
            reason: "Git administrative link target is empty or contains NUL".into(),
        });
    }
    #[cfg(unix)]
    let target_path = Path::new(OsStr::from_bytes(raw_target));
    #[cfg(not(unix))]
    let target_path = Path::new(std::str::from_utf8(raw_target).map_err(|_| {
        RepositoryIdentityError::Invalid {
            reason: "Git administrative link path is not valid UTF-8 on this platform".into(),
        }
    })?);
    if target_path.is_absolute() {
        Ok(target_path.to_path_buf())
    } else {
        Ok(base_dir.join(target_path))
    }
}

fn require_same_dir(
    left: &OpenedDirectoryIdentity,
    right: &OpenedDirectoryIdentity,
    reason: &'static str,
) -> Result<(), RepositoryIdentityError> {
    if left.path_identity() == right.path_identity()
        && left.object_identity() == right.object_identity()
    {
        Ok(())
    } else {
        Err(RepositoryIdentityError::Invalid {
            reason: reason.into(),
        })
    }
}

#[cfg(test)]
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod tests {
    use super::*;
    use crate::repository_identity::platform::tests::qualified_fixture_tempdir;
    use std::process::Command;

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

    fn init_repo(dir: &Path, extra_init: &[&str]) {
        fs::create_dir_all(dir).unwrap();
        let mut args = vec!["init"];
        args.extend_from_slice(extra_init);
        run_git(dir, &args);
        fs::write(dir.join("README.md"), "ok\n").unwrap();
        run_git(dir, &["add", "README.md"]);
        run_git(dir, &["commit", "-m", "init"]);
    }

    #[test]
    fn discovery_distinguishes_primary_linked_separate_bare_submodule_clone_and_nested() {
        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };

        let primary = root.path().join("main");
        init_repo(&primary, &[]);
        let subdir = primary.join("sub");
        fs::create_dir(&subdir).unwrap();
        let alias = root.path().join("alias");
        std::os::unix::fs::symlink(&primary, &alias).unwrap();

        let linked = root.path().join("linked");
        run_git(
            &primary,
            &["worktree", "add", "-b", "wt", linked.to_str().unwrap()],
        );

        let separate = root.path().join("separate");
        let separate_admin = root.path().join("separate-admin");
        init_repo(
            &separate,
            &["--separate-git-dir", separate_admin.to_str().unwrap()],
        );

        let bare = root.path().join("bare.git");
        run_git(
            root.path(),
            &[
                "clone",
                "--bare",
                primary.to_str().unwrap(),
                bare.to_str().unwrap(),
            ],
        );
        let bare_wt = root.path().join("bare-wt");
        run_git(
            &bare,
            &["worktree", "add", "-b", "bwt", bare_wt.to_str().unwrap()],
        );

        let sub_origin = root.path().join("sub-origin");
        init_repo(&sub_origin, &[]);
        run_git(
            &primary,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                sub_origin.to_str().unwrap(),
                "submod",
            ],
        );

        let clone = root.path().join("clone");
        run_git(
            root.path(),
            &["clone", primary.to_str().unwrap(), clone.to_str().unwrap()],
        );

        let nested = primary.join("nested-independent");
        init_repo(&nested, &[]);

        let plain = root.path().join("plain");
        fs::create_dir(&plain).unwrap();

        // Unborn HEAD repository is also discoverable.
        let unborn = root.path().join("unborn");
        fs::create_dir(&unborn).unwrap();
        run_git(&unborn, &["init"]);

        let d_primary = discover_worktree(&primary).unwrap();
        assert_eq!(d_primary.kind, WorktreeKind::Primary);

        for equivalent in [&subdir, &alias] {
            let d = discover_worktree(equivalent).unwrap();
            assert_eq!(d.kind, WorktreeKind::Primary);
            assert_eq!(d.root.object_identity(), d_primary.root.object_identity());
            assert_eq!(
                d.common_git_dir.object_identity(),
                d_primary.common_git_dir.object_identity()
            );
        }

        let d_linked = discover_worktree(&linked).unwrap();
        assert_eq!(d_linked.kind, WorktreeKind::Linked);
        assert_eq!(
            d_linked.common_git_dir.object_identity(),
            d_primary.common_git_dir.object_identity()
        );
        assert_ne!(
            d_linked.root.object_identity(),
            d_primary.root.object_identity()
        );
        assert_ne!(
            d_linked.private_git_dir.object_identity(),
            d_primary.private_git_dir.object_identity()
        );

        // Separate Git dir: `.git` is a file, yet classified as Primary (not Linked).
        let d_separate = discover_worktree(&separate).unwrap();
        assert_eq!(d_separate.kind, WorktreeKind::Primary);
        assert_eq!(
            d_separate.private_git_dir.object_identity(),
            d_separate.common_git_dir.object_identity()
        );
        assert_ne!(
            d_separate.common_git_dir.object_identity(),
            d_primary.common_git_dir.object_identity()
        );

        // Bare repo fails closed; bare-backed worktree succeeds as Linked.
        assert_eq!(
            discover_worktree(&bare).unwrap_err().code(),
            "identity_invalid"
        );
        let d_bare_wt = discover_worktree(&bare_wt).unwrap();
        assert_eq!(d_bare_wt.kind, WorktreeKind::Linked);
        assert_ne!(
            d_bare_wt.common_git_dir.object_identity(),
            d_primary.common_git_dir.object_identity()
        );

        // Submodule, clone, nested repo, and unborn repo each have distinct common dirs.
        let d_sub = discover_worktree(&primary.join("submod")).unwrap();
        assert_eq!(d_sub.kind, WorktreeKind::Primary);
        assert_ne!(
            d_sub.common_git_dir.object_identity(),
            d_primary.common_git_dir.object_identity()
        );

        let d_clone = discover_worktree(&clone).unwrap();
        assert_ne!(
            d_clone.common_git_dir.object_identity(),
            d_primary.common_git_dir.object_identity()
        );

        let d_nested = discover_worktree(&nested).unwrap();
        assert_ne!(
            d_nested.common_git_dir.object_identity(),
            d_primary.common_git_dir.object_identity()
        );

        let d_unborn = discover_worktree(&unborn).unwrap();
        assert_eq!(d_unborn.kind, WorktreeKind::Primary);

        // Non-Git directory and .git administrative directory both fail closed.
        assert_eq!(
            discover_worktree(&plain).unwrap_err().code(),
            "identity_invalid"
        );
        assert_eq!(
            discover_worktree(&primary.join(".git")).unwrap_err().code(),
            "identity_invalid"
        );
        assert_eq!(
            discover_worktree(&primary.join(".git/objects"))
                .unwrap_err()
                .code(),
            "identity_invalid"
        );
    }

    #[test]
    fn discovery_rejects_forged_one_way_commondir_without_linked_registration() {
        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };
        let enrolled = root.path().join("enrolled");
        init_repo(&enrolled, &[]);

        // Forge a fake worktree directory whose `.git` file points to a private
        // admin dir with HEAD + a one-way `commondir` pointing at `enrolled/.git`,
        // with no registration under `enrolled/.git/worktrees/` and no back-pointer.
        let forged = root.path().join("forged");
        let forged_admin = root.path().join("forged-admin");
        fs::create_dir(&forged).unwrap();
        fs::create_dir(&forged_admin).unwrap();
        fs::write(
            forged.join(".git"),
            format!("gitdir: {}\n", forged_admin.display()),
        )
        .unwrap();
        fs::write(forged_admin.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(
            forged_admin.join("commondir"),
            format!("{}\n", enrolled.join(".git").display()),
        )
        .unwrap();

        assert_eq!(
            discover_worktree(&forged).unwrap_err().code(),
            "identity_invalid"
        );
    }

    #[test]
    fn discovery_rejects_broken_gitfile_and_corrupted_worktree_backpointer() {
        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };
        let primary = root.path().join("main");
        init_repo(&primary, &[]);
        let linked = root.path().join("linked");
        run_git(
            &primary,
            &["worktree", "add", "-b", "wt", linked.to_str().unwrap()],
        );

        // Corrupt the linked worktree's gitdir back-pointer to point to another directory.
        let decoy = root.path().join("decoy");
        fs::create_dir(&decoy).unwrap();
        let backpointer = primary.join(".git/worktrees/linked/gitdir");
        fs::write(&backpointer, format!("{}/.git\n", decoy.display())).unwrap();
        assert_eq!(
            discover_worktree(&linked).unwrap_err().code(),
            "identity_invalid"
        );

        // Exceeding 32 chained gitfiles fails closed.
        let chain_root = root.path().join("chain");
        fs::create_dir(&chain_root).unwrap();
        let mut budget = TraversalBudget::new();
        for i in 0..=MAX_ADMIN_LINKS {
            let file = chain_root.join(format!("link-{i}"));
            let next = chain_root.join(format!("link-{}", i + 1));
            fs::write(&file, format!("gitdir: {}\n", next.display())).unwrap();
        }
        assert_eq!(
            follow_gitfile_chain(&chain_root.join("link-0"), &mut budget)
                .unwrap_err()
                .code(),
            "identity_invalid"
        );
    }

    #[test]
    fn admin_link_parser_preserves_non_utf8_unix_bytes_without_utf8_round_trip() {
        let raw_gitfile = b"gitdir: /tmp/repo-\xff/.git/worktrees/wt-\xfe\n";
        let target = parse_gitdir_target_bytes(raw_gitfile).unwrap();
        assert_eq!(target, b"/tmp/repo-\xff/.git/worktrees/wt-\xfe");
        let resolved = resolve_relative_admin_path_bytes(Path::new("/base"), target).unwrap();
        assert_eq!(
            resolved.as_os_str().as_bytes(),
            b"/tmp/repo-\xff/.git/worktrees/wt-\xfe"
        );

        let relative =
            resolve_relative_admin_path_bytes(Path::new("/base"), b"../repo-\xff/.git").unwrap();
        assert_eq!(relative.as_os_str().as_bytes(), b"/base/../repo-\xff/.git");

        let embedded_newline = b"gitdir: /tmp/admin\nname\n";
        assert_eq!(
            parse_gitdir_target_bytes(embedded_newline).unwrap(),
            b"/tmp/admin\nname"
        );
    }

    #[test]
    fn discovery_preserves_embedded_newline_in_separate_git_dir_path() {
        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };
        let separate_git_dir = root.path().join("admin\nname");
        let checkout = root.path().join("checkout");
        init_repo(
            &checkout,
            &["--separate-git-dir", separate_git_dir.to_str().unwrap()],
        );

        let discovered = discover_worktree(&checkout).unwrap();
        assert_eq!(discovered.kind, WorktreeKind::Primary);
        let expected_git_dir = open_directory_identity(&separate_git_dir).unwrap();
        assert_eq!(
            discovered.common_git_dir.object_identity(),
            expected_git_dir.object_identity()
        );
        assert_eq!(
            discovered.private_git_dir.object_identity(),
            expected_git_dir.object_identity()
        );
    }
}
