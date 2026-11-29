---
type: Validation Evidence
title: Repository identity platform qualification
description: Handle-backed canonical path, directory-object identity, durable publication, retained locking, and git2 layout evidence for ADR 0080 and #810 Task 1.
tags: [orkworks, repository-identity, validation, sidecar]
status: stable
---

# Repository identity platform qualification

Tracks Task 1 of [Repository Identity Runtime Implementation Plan](../superpowers/plans/2026-10-10-repository-identity-runtime.md)
under [ADR 0080](../adr/0080-repository-identity-across-worktrees.md) and
[#810](https://github.com/Rambolarsen/orkworks/issues/810).

This record establishes only the native handle-backed identity, durable atomic
publication, retained advisory lock, and `git2` layout discovery primitives in
`crates/orkworksd/src/repository_identity/platform.rs`. It does **not** wire
registry persistence, HTTP endpoints, orchestration admission, or child launch.

## Qualified and unsupported platform matrix

| Platform / filesystem | Mechanism | Handle-backed canonical path | Directory object ID | Durable publication & lock | Status |
| --- | --- | --- | --- | --- | --- |
| macOS (`arm64`) / local `apfs` | `O_RDONLY \| O_DIRECTORY \| O_CLOEXEC`, `fstat`, `fstatfs` (`MNT_LOCAL` + `apfs`), `fcntl(F_GETPATH)`, `O_NOFOLLOW` re-check | `unix-bytes` (`F_GETPATH`; normalizes symlinks and case-insensitive APFS aliases) | `platform: "unix"`, `mechanismVersion: 1`, `volumeId: st_dev`, `fileId: st_ino` | Canonical parent handle + temp file (`0o600`, `O_NOFOLLOW \| O_CLOEXEC`) + `sync_all` (`F_FULLFSYNC`) + `rename` + retained parent handle `sync_all`; retained `O_NOFOLLOW` `fs2` lock inode with post-lock inode verification | **Qualified (local macOS APFS verified)** |
| Linux (`x86_64`) / local `ext4` | `O_RDONLY \| O_DIRECTORY \| O_CLOEXEC`, `fstat`, `fstatfs` (`EXT4_SUPER_MAGIC`) + `/proc/self/fdinfo/<fd>` (`mnt_id`) & `/proc/self/mountinfo` (`major:minor`, `fstype == "ext4"`), `readlink("/proc/self/fd/<fd>")`, `O_NOFOLLOW` re-check | `unix-bytes` (`/proc/self/fd/<fd>` verified live against `(st_dev, st_ino)`) | `platform: "unix"`, `mechanismVersion: 1`, `volumeId: st_dev`, `fileId: st_ino` | Canonical parent handle + temp file (`0o600`, `O_NOFOLLOW \| O_CLOEXEC`) + `sync_all` (`fsync`) + `rename` + retained parent handle `sync_all`; retained `O_NOFOLLOW` `fs2` lock inode with post-lock inode verification | **Pending Linux PR CI verification (no local Linux probe yet)** |
| macOS other local or network FS (`hfs`, `smbfs`, `nfs`, `webdav`, `afpfs`, `msdos`, `exfat`, `fuse*`, `devfs`, `autofs`) | `fstatfs` allowlist | Rejected | Rejected | Rejected | **Unsupported (`identity_unsupported`)** |
| Linux other local, volatile, or network/overlay FS (`ext2`, `ext3`, `xfs`, `btrfs`, `tmpfs`, `nfs`, `smb2`, `cifs`, `fuse`, `overlayfs`, `msdos`) | `fstatfs` magic + `mountinfo` `fstype` allowlist | Rejected | Rejected | Rejected | **Unsupported (`identity_unsupported`)** |
| Windows (all filesystems) | Fail-closed compile-time stub | Rejected | Rejected | Rejected | **Unsupported (`identity_unsupported`) until dedicated Windows-host qualification** |
| Any other OS | Fail-closed compile-time stub | Rejected | Rejected | Rejected | **Unsupported (`identity_unsupported`)** |

No path-only fallback exists on any unsupported platform or filesystem.

## Observed evidence

### Local macOS APFS probe (2026-11-29)

- **Host:** macOS `26.6.2` (`25G83`), Darwin `25.6.0` (`arm64`), case-insensitive `apfs` volume.
- **Toolchain:** `rustc 1.96.0 (ac68faa20 2026-05-25)`, `git 2.54.0 (Apple Git-157)`, `git2 0.20` (`libgit2-sys 0.18.8+1.9.7`).
- **Reproducible command:**

```bash
cargo test --manifest-path crates/orkworksd/Cargo.toml repository_identity::platform::tests -- --nocapture
```

- **Verified behaviors:**
  - **Handle-backed path & object identity:** Symlink aliases and differently-cased APFS aliases (`mixedcasedir` vs `MixedCaseDir`) resolve to identical `PathIdentity` bytes and identical `(st_dev, st_ino)` `DirectoryObjectIdentity`.
  - **Replacement, symlink swap, unlinking, and relocation:** Moving a directory changes `PathIdentity` while preserving `DirectoryObjectIdentity`, and `verify_handle_live()` on the old retained handle fails closed with `identity_invalid`. Replacing the directory at the original path with a symlink fails closed with `identity_invalid` (`ELOOP`). Replacing it with a new directory keeps `PathIdentity` while changing `DirectoryObjectIdentity`, and `verify_handle_live()` rejects the swap. Removing a held empty directory fails closed with `identity_invalid` (on macOS APFS, Darwin retains `st_nlink > 0` on the open descriptor, so the canonical-path `O_NOFOLLOW` re-open catches `ENOENT` and maps it to `identity_invalid`). Moving away and back restores both path and object ID, confirming the ADR 0080 requirement for explicit retired-ID fencing in Task 3.
  - **Unsupported filesystems:** Non-local and non-allowlisted filesystems (`hfs`, `xfs`, `btrfs`, `tmpfs`, `smbfs`, `nfs`, `msdos`, `exfat`, `fuse`, `overlayfs`, etc.) fail closed with `identity_unsupported` in the filesystem-classifier tests. Windows and Linux runtime qualification are not exercised by this local macOS probe; Windows compile-time fail-closed behavior and Linux `ext4` qualification are verified separately in PR CI.
  - **Durable publication & crash stages:** Staging, rename, and directory sync bind to the verified canonical parent handle; new creation sets mode `0o600`, replacement atomically swaps to a new inode with zero leftover `.tmp` files, simulated failure before rename preserves prior bytes and cleans up the staging file, and simulated failure after rename leaves the newly published bytes durably on disk.
  - **Retained advisory locking:** `RetainedRegistryLock` binds to the verified canonical parent directory, preserves the exact `(st_dev, st_ino)` lock file inode across acquire/release cycles, verifies post-lock inode linkage, enforces bounded contention timeout (`identity_lock_timeout`) without breaking held locks, and rejects symlinked lock paths (`O_NOFOLLOW`, `identity_invalid`).
  - **`git2` layout discovery without suffix inference:** Using `git2::Repository::open_ext(cwd, RepositoryOpenFlags::empty(), &[])` combined with handle-backed identity verified all seven required layouts:
    1. Primary checkout, subdirectory, and symlink alias share exact `common_dir`, `private_git_dir`, and `workdir`.
    2. Linked worktree shares `common_dir` with primary while having distinct `workdir` and `private_git_dir`, with `is_worktree() == true`.
    3. Separate Git directory (`--separate-git-dir`) has a `.git` file yet `is_worktree() == false` and `private_git_dir == common_dir == external_admin`.
    4. Bare repository reports `is_bare() == true` (rejected as non-worktree); bare-backed linked worktree reports `!is_bare() && is_worktree()` and shares `common_dir` with the bare repository.
    5. Submodule reports `!is_worktree()` with its own `common_dir` under `<parent>/.git/modules/<name>`.
    6. Independent clone has a distinct `common_dir` despite matching commits and origin.
    7. Independent nested repository resolves its own `common_dir` rather than falling back to the enclosing repository.
    8. Non-Git directory fails closed, and an isolated subprocess test with poisoned `GIT_DIR`, `GIT_WORK_TREE`, and `GIT_COMMON_DIR` confirmed `open_ext` ignores inherited Git routing variables.

## Remaining explicit limits

- **Same-user TOCTOU and identifier reuse:** Opened handles and `O_NOFOLLOW` rechecks detect observable swaps, but cannot provide native filesystem confinement or prove that an unobserved same-user delete/recreate did not reuse an inode number.
- **Direct byte-for-byte registry rollback:** Durable atomic publication protects against torn writes and crash-before/after-rename inconsistency, but does not prevent a same-user filesystem copy from restoring an older `registry.json`.
- **Unverified OS/filesystem combinations remain unsupported:** `hfs`, `xfs`, `btrfs`, non-local/volatile filesystems, and Windows (handle-backed `GetFinalPathNameByHandleW`, `FileIdInfo`, NTFS/ReFS allowlisting, and `ReplaceFileW`/`MoveFileExW` durability) remain `identity_unsupported` until separately host-qualified.
