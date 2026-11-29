use super::*;
use crate::repository_identity::{
    PathEncoding, MAX_NATIVE_PATH_BYTES, MAX_OBJECT_FIELD_BYTES, MAX_SAFE_JSON_INTEGER,
};

#[test]
fn path_and_object_identity_validation_enforces_contract_bounds() {
    let valid_unix = PathIdentity::from_unix_bytes(b"/fixture/main/.git").unwrap();
    assert_eq!(valid_unix.base64, "L2ZpeHR1cmUvbWFpbi8uZ2l0");

    assert_eq!(
        PathIdentity::from_unix_bytes(b"relative/path")
            .unwrap_err()
            .code(),
        "identity_invalid"
    );
    assert_eq!(
        PathIdentity::from_unix_bytes(b"/has\0nul")
            .unwrap_err()
            .code(),
        "identity_invalid"
    );
    let oversized_path = vec![b'/'; MAX_NATIVE_PATH_BYTES + 1];
    assert_eq!(
        PathIdentity::from_unix_bytes(&oversized_path)
            .unwrap_err()
            .code(),
        "identity_invalid"
    );

    let unpadded = PathIdentity {
        encoding: PathEncoding::UnixBytes,
        base64: "L2E".into(), // missing '=' padding for "/a"
    };
    assert_eq!(unpadded.validate().unwrap_err().code(), "identity_invalid");

    let valid_obj = DirectoryObjectIdentity::new("unix", 1, "7", "42").unwrap();
    assert_eq!(valid_obj.platform, "unix");
    assert_eq!(
        DirectoryObjectIdentity::new("unix", 0, "7", "42")
            .unwrap_err()
            .code(),
        "identity_invalid"
    );
    assert_eq!(
        DirectoryObjectIdentity::new("unix", MAX_SAFE_JSON_INTEGER + 1, "7", "42")
            .unwrap_err()
            .code(),
        "identity_invalid"
    );
    let oversized_field = "a".repeat(MAX_OBJECT_FIELD_BYTES + 1);
    assert_eq!(
        DirectoryObjectIdentity::new("unix", 1, oversized_field, "42")
            .unwrap_err()
            .code(),
        "identity_invalid"
    );
    assert_eq!(
        DirectoryObjectIdentity::new("unix", 1, "7\n", "42")
            .unwrap_err()
            .code(),
        "identity_invalid"
    );
}

#[test]
fn unsupported_filesystems_fail_closed_without_path_only_fallback() {
    #[cfg(target_os = "macos")]
    const MNT_LOCAL: u32 = libc::MNT_LOCAL as u32;
    #[cfg(not(target_os = "macos"))]
    const MNT_LOCAL: u32 = 0x0000_1000;

    assert_eq!(
        validate_macos_filesystem(MNT_LOCAL, "apfs").unwrap(),
        "apfs"
    );
    for (flags, fstype) in [
        (0, "apfs"),
        (0, "smbfs"),
        (0, "nfs"),
        (0, "webdav"),
        (0, "afpfs"),
        (MNT_LOCAL, "hfs"),
        (MNT_LOCAL, "msdos"),
        (MNT_LOCAL, "exfat"),
        (MNT_LOCAL, "macfuse"),
        (MNT_LOCAL, "devfs"),
        (MNT_LOCAL, "autofs"),
    ] {
        let err = validate_macos_filesystem(flags, fstype).unwrap_err();
        assert_eq!(
            err.code(),
            "identity_unsupported",
            "expected macOS ({flags:#x}, {fstype}) to fail closed"
        );
    }

    assert_eq!(
        validate_linux_filesystem(LINUX_EXT4_SUPER_MAGIC, Some("ext4")).unwrap(),
        "ext4"
    );
    for shared_magic_fs in [Some("ext2"), Some("ext3"), Some("overlay"), None] {
        let err = validate_linux_filesystem(LINUX_EXT4_SUPER_MAGIC, shared_magic_fs).unwrap_err();
        assert_eq!(
            err.code(),
            "identity_unsupported",
            "expected shared-magic Linux fstype {shared_magic_fs:?} to fail closed"
        );
    }
    for magic in [
        0x5846_5342_u64, // XFS_SUPER_MAGIC (unqualified)
        0x9123_683E_u64, // BTRFS_SUPER_MAGIC (unqualified; anon_bdev subvolumes)
        0x0102_1994_u64, // TMPFS_MAGIC
        0x0000_6969_u64, // NFS_SUPER_MAGIC
        0xFE53_4D42_u64, // SMB2_MAGIC_NUMBER
        0xFF53_4D42_u64, // CIFS_MAGIC_NUMBER
        0x6573_5546_u64, // FUSE_SUPER_MAGIC
        0x794C_7630_u64, // OVERLAYFS_SUPER_MAGIC
        0x0000_4D44_u64, // MSDOS_SUPER_MAGIC
    ] {
        let err = validate_linux_filesystem(magic, Some("ext4")).unwrap_err();
        assert_eq!(
            err.code(),
            "identity_unsupported",
            "expected Linux magic {magic:#x} to fail closed"
        );
    }

    let sample_fdinfo = "pos:\t0\nflags:\t02100000\nmnt_id:\t29\nino:\t12345\n";
    assert_eq!(parse_fdinfo_mount_id(sample_fdinfo), Some(29));
    assert_eq!(parse_fdinfo_mount_id("pos:\t0\n"), None);
    assert_eq!(parse_fdinfo_mount_id("mnt_id:\t29\nmnt_id:\t30\n"), None);

    let sample_mountinfo = "\
28 1 8:1 / /boot rw,relatime shared:1 - ext2 /dev/sda1 rw\n\
29 1 8:2 / / rw,relatime shared:2 - ext4 /dev/sda2 rw,errors=remount-ro\n\
30 29 0:31 / /tmp rw,nosuid,nodev - tmpfs tmpfs rw\n";
    assert_eq!(
        parse_mountinfo_fstype(sample_mountinfo, 29, (8, 2)),
        Some("ext4")
    );
    assert_eq!(
        parse_mountinfo_fstype(sample_mountinfo, 28, (8, 1)),
        Some("ext2")
    );
    assert_eq!(parse_mountinfo_fstype(sample_mountinfo, 29, (8, 1)), None);
    assert_eq!(parse_mountinfo_fstype(sample_mountinfo, 99, (8, 2)), None);
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[test]
fn unqualified_platform_fails_closed_without_path_only_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let err = open_directory_identity(dir.path()).unwrap_err();
    assert_eq!(err.code(), "identity_unsupported");

    let lock_err =
        RetainedRegistryLock::acquire(&dir.path().join("registry.lock"), Duration::from_millis(50))
            .unwrap_err();
    assert_eq!(lock_err.code(), "identity_unsupported");

    let pub_err = publish_registry_bytes(&dir.path().join("registry.json"), b"{}").unwrap_err();
    assert_eq!(pub_err.code(), "identity_unsupported");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) use unix_qualification::qualified_fixture_tempdir;

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod unix_qualification {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::process::Command;

    fn run_sanitized_git(cwd: &Path, args: &[&str]) {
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
            "git {:?} failed in {}:\nstdout: {}\nstderr: {}",
            args,
            cwd.display(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn init_committed_repo(dir: &Path, extra_init_args: &[&str]) {
        fs::create_dir_all(dir).unwrap();
        let mut init_args = vec!["init"];
        init_args.extend_from_slice(extra_init_args);
        run_sanitized_git(dir, &init_args);
        fs::write(dir.join("README.md"), "fixture\n").unwrap();
        run_sanitized_git(dir, &["add", "README.md"]);
        run_sanitized_git(dir, &["commit", "-m", "initial"]);
    }

    fn open_git_layout(
        cwd: &Path,
    ) -> Result<
        (
            bool,
            bool,
            Option<OpenedDirectoryIdentity>,
            OpenedDirectoryIdentity,
            OpenedDirectoryIdentity,
        ),
        String,
    > {
        let repo =
            git2::Repository::open_ext(cwd, git2::RepositoryOpenFlags::empty(), &[] as &[&OsStr])
                .map_err(|err| format!("git2 open_ext failed: {err}"))?;
        let is_bare = repo.is_bare();
        let is_worktree = repo.is_worktree();
        let workdir = match repo.workdir() {
            Some(wd) => Some(open_directory_identity(wd).map_err(|e| e.to_string())?),
            None => None,
        };
        let private_git = open_directory_identity(repo.path()).map_err(|e| e.to_string())?;
        let common_git = open_directory_identity(repo.commondir()).map_err(|e| e.to_string())?;
        Ok((is_bare, is_worktree, workdir, private_git, common_git))
    }

    /// Returns a temporary directory on a qualified local filesystem (`apfs` on
    /// macOS, `ext4` on Linux). On Linux hosts whose `/tmp` is an intentionally
    /// unsupported filesystem (such as `tmpfs` or `overlayfs`), first verifies
    /// that all primitives fail closed with `identity_unsupported` there, then
    /// falls back to the crate's `target` directory if that resides on a
    /// qualified mount. Only returns `None` on non-CI Linux hosts where no
    /// qualified mount is available; macOS, GitHub Actions CI, and runs with
    /// `ORKWORKS_REPO_IDENTITY_REQUIRE_QUALIFIED_FS` set require a qualified FS.
    pub(crate) fn qualified_fixture_tempdir() -> Option<tempfile::TempDir> {
        let default_dir = tempfile::tempdir().unwrap();
        match open_directory_identity(default_dir.path()) {
            Ok(_) => return Some(default_dir),
            Err(err) if err.code() == "identity_unsupported" => {
                assert_eq!(
                    RetainedRegistryLock::acquire(
                        &default_dir.path().join("registry.lock"),
                        Duration::from_millis(50),
                    )
                    .unwrap_err()
                    .code(),
                    "identity_unsupported"
                );
                assert_eq!(
                    publish_registry_bytes(&default_dir.path().join("registry.json"), b"{}")
                        .unwrap_err()
                        .code(),
                    "identity_unsupported"
                );
            }
            Err(other) => {
                panic!(
                    "unexpected error probing default tempdir {}: {other}",
                    default_dir.path().display()
                );
            }
        }

        let target_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        if target_root.is_dir() {
            if let Ok(target_dir) = tempfile::tempdir_in(&target_root) {
                if open_directory_identity(target_dir.path()).is_ok() {
                    return Some(target_dir);
                }
            }
        }

        let require_qualified = cfg!(target_os = "macos")
            || std::env::var_os("GITHUB_ACTIONS").is_some()
            || std::env::var_os("ORKWORKS_REPO_IDENTITY_REQUIRE_QUALIFIED_FS").is_some();
        if require_qualified {
            panic!(
                "qualified local filesystem (apfs/ext4) is required on this host, but neither {} nor {} is qualified",
                default_dir.path().display(),
                target_root.display()
            );
        }
        None
    }

    #[test]
    fn handle_identity_resolves_aliases_and_detects_replacement_and_relocation() {
        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };
        let target = root.path().join("MixedCaseDir");
        fs::create_dir(&target).unwrap();

        let direct = open_directory_identity(&target).unwrap();
        assert_eq!(direct.object_identity().platform, "unix");
        assert_eq!(
            direct.object_identity().mechanism_version,
            UNIX_MECHANISM_VERSION
        );
        assert!(
            matches!(direct.filesystem_type(), "apfs" | "ext4"),
            "unexpected qualified filesystem: {}",
            direct.filesystem_type()
        );
        direct.verify_handle_live().unwrap();

        // Symlink alias resolves to identical canonical PathIdentity and DirectoryObjectIdentity.
        let alias = root.path().join("alias-dir");
        std::os::unix::fs::symlink(&target, &alias).unwrap();
        let via_alias = open_directory_identity(&alias).unwrap();
        assert_eq!(via_alias.path_identity(), direct.path_identity());
        assert_eq!(via_alias.object_identity(), direct.object_identity());
        assert_eq!(via_alias.canonical_path(), direct.canonical_path());

        // Case alias on case-insensitive filesystems (e.g. default macOS APFS)
        // must normalize to the exact canonical on-disk path bytes.
        let lower_alias = root.path().join("mixedcasedir");
        if lower_alias.exists() {
            let via_case_alias = open_directory_identity(&lower_alias).unwrap();
            assert_eq!(via_case_alias.path_identity(), direct.path_identity());
            assert_eq!(via_case_alias.object_identity(), direct.object_identity());
        }

        // Relocation changes canonical PathIdentity while preserving DirectoryObjectIdentity.
        let moved = root.path().join("MovedDir");
        fs::rename(&target, &moved).unwrap();
        let after_move = open_directory_identity(&moved).unwrap();
        assert_ne!(after_move.path_identity(), direct.path_identity());
        assert_eq!(after_move.object_identity(), direct.object_identity());
        // The old retained handle's canonical path no longer points to the moved object.
        assert_eq!(
            direct.verify_handle_live().unwrap_err().code(),
            "identity_invalid"
        );

        // Replacing the canonical directory path with a symlink pointing to the
        // relocated directory must fail closed with `identity_invalid` (ELOOP).
        std::os::unix::fs::symlink(&moved, &target).unwrap();
        assert_eq!(
            direct.verify_handle_live().unwrap_err().code(),
            "identity_invalid"
        );
        fs::remove_file(&target).unwrap();

        // Replacement at the original path produces the same PathIdentity but a new object ID.
        fs::create_dir(&target).unwrap();
        let replaced = open_directory_identity(&target).unwrap();
        assert_eq!(replaced.path_identity(), direct.path_identity());
        assert_ne!(replaced.object_identity(), direct.object_identity());
        // The retained original handle detects that the path now points to a different inode.
        assert_eq!(
            direct.verify_handle_live().unwrap_err().code(),
            "identity_invalid"
        );

        // Removing a held directory fails live verification closed on both macOS APFS
        // (ENOENT on canonical-path re-open, since Darwin keeps st_nlink > 0 on held rmdir)
        // and Linux ext4 (st_nlink == 0).
        fs::remove_dir(&target).unwrap();
        assert_eq!(
            replaced.verify_handle_live().unwrap_err().code(),
            "identity_invalid"
        );

        // Moving away and back restores both path and object ID, confirming why
        // retired-ID fencing in the registry store cannot rely on object ID alone.
        fs::rename(&moved, &target).unwrap();
        let moved_back = open_directory_identity(&target).unwrap();
        assert_eq!(moved_back.path_identity(), direct.path_identity());
        assert_eq!(moved_back.object_identity(), direct.object_identity());

        // Non-directory, missing path, and empty path fail closed.
        let regular_file = root.path().join("not-a-dir.txt");
        fs::write(&regular_file, b"hello").unwrap();
        assert_eq!(
            open_directory_identity(&regular_file).unwrap_err().code(),
            "identity_invalid"
        );
        assert_eq!(
            open_directory_identity(&root.path().join("does-not-exist"))
                .unwrap_err()
                .code(),
            "identity_io"
        );
        assert_eq!(
            open_directory_identity(Path::new("")).unwrap_err().code(),
            "identity_invalid"
        );
    }

    #[test]
    fn durable_atomic_publication_handles_new_replace_and_crash_stages() {
        let Some(dir) = qualified_fixture_tempdir() else {
            return;
        };
        let target = dir.path().join("registry.json");

        // 1. New file creation.
        let v1 = br#"{"schemaVersion":1,"generation":1}"#;
        publish_registry_bytes(&target, v1).unwrap();
        assert_eq!(fs::read(&target).unwrap(), v1);
        let meta_v1 = fs::metadata(&target).unwrap();
        assert_eq!(meta_v1.permissions().mode() & 0o777, 0o600);
        assert_eq!(count_temp_files(dir.path()), 0);

        // 2. Replacement of an existing file publishes a new inode atomically.
        let v2 = br#"{"schemaVersion":1,"generation":2}"#;
        publish_registry_bytes(&target, v2).unwrap();
        assert_eq!(fs::read(&target).unwrap(), v2);
        let meta_v2 = fs::metadata(&target).unwrap();
        assert_ne!(meta_v2.ino(), meta_v1.ino());
        assert_eq!(count_temp_files(dir.path()), 0);

        // 3. Failure before rename preserves the prior published file and cleans up the temp file.
        let v3_aborted = br#"{"schemaVersion":1,"generation":3,"aborted":true}"#;
        let pre_err = publish_registry_bytes_with_hooks(
            &target,
            v3_aborted,
            || {
                Err(RepositoryIdentityError::Io {
                    operation: "simulated_crash_before_rename",
                    source: std::io::Error::other("crash before rename"),
                })
            },
            || Ok(()),
        )
        .unwrap_err();
        assert_eq!(pre_err.code(), "identity_io");
        assert_eq!(fs::read(&target).unwrap(), v2);
        assert_eq!(count_temp_files(dir.path()), 0);

        // 4. Failure after rename leaves the newly published file durable on disk.
        let v3 = br#"{"schemaVersion":1,"generation":3}"#;
        let post_err = publish_registry_bytes_with_hooks(
            &target,
            v3,
            || Ok(()),
            || {
                Err(RepositoryIdentityError::Io {
                    operation: "simulated_crash_after_rename",
                    source: std::io::Error::other("crash after rename"),
                })
            },
        )
        .unwrap_err();
        assert_eq!(post_err.code(), "identity_io");
        assert_eq!(fs::read(&target).unwrap(), v3);
        assert_eq!(count_temp_files(dir.path()), 0);
    }

    #[test]
    fn retained_registry_lock_preserves_inode_and_enforces_bounded_contention() {
        let Some(dir) = qualified_fixture_tempdir() else {
            return;
        };
        let lock_path = dir.path().join("registry.lock");

        let first = RetainedRegistryLock::acquire(&lock_path, Duration::from_millis(200)).unwrap();
        let (dev_first, ino_first) = first.device_and_inode();

        // While `first` holds the lock, a second acquisition times out cleanly without breaking it.
        let lock_path_for_thread = lock_path.clone();
        let contended = std::thread::spawn(move || {
            RetainedRegistryLock::acquire(&lock_path_for_thread, Duration::from_millis(60))
        })
        .join()
        .unwrap();
        assert_eq!(contended.unwrap_err().code(), "identity_lock_timeout");

        // Releasing the lock retains the lock file inode on disk.
        drop(first);
        let retained_meta = fs::metadata(&lock_path).unwrap();
        assert_eq!(retained_meta.dev(), dev_first);
        assert_eq!(retained_meta.ino(), ino_first);

        // A subsequent acquisition reuses the exact same retained inode.
        let second = RetainedRegistryLock::acquire(&lock_path, Duration::from_millis(200)).unwrap();
        assert_eq!(second.device_and_inode(), (dev_first, ino_first));
        drop(second);

        // Symlinked lock path fails closed without following the symlink.
        let symlink_lock = dir.path().join("symlink.lock");
        std::os::unix::fs::symlink(&lock_path, &symlink_lock).unwrap();
        assert_eq!(
            RetainedRegistryLock::acquire(&symlink_lock, Duration::from_millis(50))
                .unwrap_err()
                .code(),
            "identity_invalid"
        );
    }

    #[test]
    fn git2_qualifies_all_required_repository_layouts_without_suffix_inference() {
        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };

        // 1. Primary checkout + subdirectory + symlink alias.
        let primary = root.path().join("main");
        init_committed_repo(&primary, &[]);
        let subdir = primary.join("nested-dir");
        fs::create_dir(&subdir).unwrap();
        let alias = root.path().join("alias");
        std::os::unix::fs::symlink(&primary, &alias).unwrap();

        // 2. Linked worktree.
        let linked = root.path().join("linked");
        run_sanitized_git(
            &primary,
            &[
                "worktree",
                "add",
                "-b",
                "wt-branch",
                linked.to_str().unwrap(),
            ],
        );

        // 3. Separate Git directory (`.git` file, NOT a linked worktree).
        let external = root.path().join("external");
        let external_admin = root.path().join("external-admin-dir");
        init_committed_repo(
            &external,
            &["--separate-git-dir", external_admin.to_str().unwrap()],
        );
        assert!(external.join(".git").is_file());

        // 4. Bare repository + bare-backed linked worktree.
        let bare = root.path().join("bare.git");
        run_sanitized_git(
            root.path(),
            &[
                "clone",
                "--bare",
                primary.to_str().unwrap(),
                bare.to_str().unwrap(),
            ],
        );
        let bare_wt = root.path().join("bare-wt");
        run_sanitized_git(
            &bare,
            &[
                "worktree",
                "add",
                "-b",
                "bare-wt-branch",
                bare_wt.to_str().unwrap(),
            ],
        );

        // 5. Submodule inside primary.
        let sub_origin = root.path().join("sub-origin");
        init_committed_repo(&sub_origin, &[]);
        run_sanitized_git(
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
        let submodule = primary.join("submod");
        assert!(submodule.join(".git").is_file());

        // 6. Independent clone of primary.
        let clone = root.path().join("clone");
        run_sanitized_git(
            root.path(),
            &["clone", primary.to_str().unwrap(), clone.to_str().unwrap()],
        );

        // 7. Independent nested repository inside primary.
        let nested_repo = primary.join("independent-nested");
        init_committed_repo(&nested_repo, &[]);

        // 8. Non-Git directory.
        let plain = root.path().join("plain");
        fs::create_dir(&plain).unwrap();

        // Query all layouts via git2 + handle-backed native identity.
        let (p_bare, p_wt, p_wd, p_priv, p_common) = open_git_layout(&primary).unwrap();
        assert!(!p_bare && !p_wt);
        let p_wd = p_wd.unwrap();
        assert_eq!(p_priv.object_identity(), p_common.object_identity());

        // Subdirectory and symlink alias share primary root, private git dir, and common dir.
        for candidate in [&subdir, &alias] {
            let (bare_f, wt_f, wd, priv_dir, common_dir) = open_git_layout(candidate).unwrap();
            assert!(!bare_f && !wt_f);
            assert_eq!(wd.unwrap().object_identity(), p_wd.object_identity());
            assert_eq!(priv_dir.object_identity(), p_priv.object_identity());
            assert_eq!(common_dir.object_identity(), p_common.object_identity());
        }

        // Linked worktree shares common dir with primary, but has distinct root & private git dir.
        let (l_bare, l_wt, l_wd, l_priv, l_common) = open_git_layout(&linked).unwrap();
        assert!(!l_bare && l_wt);
        let l_wd = l_wd.unwrap();
        assert_eq!(l_common.object_identity(), p_common.object_identity());
        assert_eq!(l_common.path_identity(), p_common.path_identity());
        assert_ne!(l_wd.object_identity(), p_wd.object_identity());
        assert_ne!(l_priv.object_identity(), p_priv.object_identity());

        // Separate Git dir: `.git` file is NOT linked worktree; common dir is external_admin.
        let (e_bare, e_wt, e_wd, e_priv, e_common) = open_git_layout(&external).unwrap();
        let admin_id = open_directory_identity(&external_admin).unwrap();
        assert!(!e_bare && !e_wt);
        assert!(e_wd.is_some());
        assert_eq!(e_priv.object_identity(), admin_id.object_identity());
        assert_eq!(e_common.object_identity(), admin_id.object_identity());
        assert_ne!(e_common.object_identity(), p_common.object_identity());

        // Bare repository itself is marked bare (rejected for orchestrated non-bare worktrees),
        // while a worktree backed by that bare repository is non-bare and shares bare's common dir.
        let (b_bare, _, b_wd, _, b_common) = open_git_layout(&bare).unwrap();
        assert!(b_bare && b_wd.is_none());
        let (bw_bare, bw_wt, bw_wd, bw_priv, bw_common) = open_git_layout(&bare_wt).unwrap();
        assert!(!bw_bare && bw_wt && bw_wd.is_some());
        assert_eq!(bw_common.object_identity(), b_common.object_identity());
        assert_ne!(bw_priv.object_identity(), b_common.object_identity());
        assert_ne!(bw_common.object_identity(), p_common.object_identity());

        // Submodule has its own common directory under primary/.git/modules/submod.
        let (s_bare, s_wt, s_wd, s_priv, s_common) = open_git_layout(&submodule).unwrap();
        assert!(!s_bare && !s_wt && s_wd.is_some());
        assert_eq!(s_priv.object_identity(), s_common.object_identity());
        assert_ne!(s_common.object_identity(), p_common.object_identity());

        // Clone has a completely separate common directory despite identical commit/remote.
        let (c_bare, c_wt, c_wd, _, c_common) = open_git_layout(&clone).unwrap();
        assert!(!c_bare && !c_wt && c_wd.is_some());
        assert_ne!(c_common.object_identity(), p_common.object_identity());

        // Independent nested repository resolves its own common directory, never enclosing main.
        let (n_bare, n_wt, n_wd, _, n_common) = open_git_layout(&nested_repo).unwrap();
        assert!(!n_bare && !n_wt && n_wd.is_some());
        assert_ne!(n_common.object_identity(), p_common.object_identity());

        // Non-Git directory fails closed.
        assert!(open_git_layout(&plain).is_err());
    }

    #[test]
    fn git2_open_ext_ignores_inherited_git_routing_env() {
        const CHILD_FLAG: &str = "ORKWORKS_REPO_ID_GIT_ENV_FIXTURE";
        if let Ok(target) = std::env::var(CHILD_FLAG) {
            let expected_common =
                open_directory_identity(&PathBuf::from(&target).join(".git")).unwrap();
            let (is_bare, is_wt, wd, _priv_dir, common_dir) =
                open_git_layout(Path::new(&target)).unwrap();
            assert!(!is_bare && !is_wt && wd.is_some());
            assert_eq!(
                common_dir.object_identity(),
                expected_common.object_identity()
            );
            assert_eq!(common_dir.path_identity(), expected_common.path_identity());
            return;
        }

        let Some(root) = qualified_fixture_tempdir() else {
            return;
        };
        let repo_a = root.path().join("repo-a");
        let repo_b = root.path().join("repo-b");
        init_committed_repo(&repo_a, &[]);
        init_committed_repo(&repo_b, &[]);

        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "repository_identity::platform::tests::unix_qualification::git2_open_ext_ignores_inherited_git_routing_env",
                "--nocapture",
            ])
            .env(CHILD_FLAG, &repo_a)
            .env("GIT_DIR", repo_b.join(".git"))
            .env("GIT_WORK_TREE", &repo_b)
            .env("GIT_COMMON_DIR", repo_b.join(".git"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "subprocess failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn count_temp_files(dir: &Path) -> usize {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .count()
    }
}
