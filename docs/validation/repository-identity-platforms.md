---
type: Validation Evidence
title: Repository identity platform qualification
description: Handle-backed canonical path, directory-object identity, durable publication, retained locking, git2 discovery, and bounded registry evidence for ADR 0080 and #810.
tags: [orkworks, repository-identity, validation, sidecar]
status: stable
---

# Repository identity platform qualification

Tracks [Repository Identity Runtime Implementation Plan](../superpowers/plans/2026-10-10-repository-identity-runtime.md)
under [ADR 0080](../adr/0080-repository-identity-across-worktrees.md) and
[#810](https://github.com/Rambolarsen/orkworks/issues/810).

This record establishes the native handle-backed identity, durable atomic
publication, retained advisory lock, explicit-CWD `git2` discovery, strict v1
records, and bounded installation-local registry substrate under
`crates/orkworksd/src/repository_identity/`. It does **not** wire HTTP
endpoints, `AppState` construction, orchestration allocation, child launch, or
resume; those consumers remain gated under `#610` and `#740`–`#742`.

## Qualified and unsupported platform matrix

| Platform / filesystem | Mechanism | Handle-backed canonical path | Directory object ID | Durable publication & lock | Status |
| --- | --- | --- | --- | --- | --- |
| macOS (`arm64`) / local `apfs` | `O_RDONLY \| O_DIRECTORY \| O_CLOEXEC`, `fstat`, `fstatfs` (`MNT_LOCAL` + `apfs`), `fcntl(F_GETPATH)`, `O_NOFOLLOW` re-check | `unix-bytes` (`F_GETPATH`; normalizes symlinks and case-insensitive APFS aliases) | `platform: "unix"`, `mechanismVersion: 1`, `volumeId: st_dev`, `fileId: st_ino` | Canonical parent handle + temp file (`0o600`, `O_NOFOLLOW \| O_CLOEXEC`) + `sync_all` (`F_FULLFSYNC`) + `rename` + retained parent handle `sync_all`; retained `O_NOFOLLOW` `fs2` lock inode with post-lock inode verification | **Qualified (local macOS APFS verified)** |
| Linux (`x86_64`) / local `ext4` | `O_RDONLY \| O_DIRECTORY \| O_CLOEXEC`, `fstat`, `fstatfs` (`EXT4_SUPER_MAGIC`) + `/proc/self/fdinfo/<fd>` (`mnt_id`) & `/proc/self/mountinfo` (`major:minor`, `fstype == "ext4"`), `readlink("/proc/self/fd/<fd>")`, `O_NOFOLLOW` re-check | `unix-bytes` (`/proc/self/fd/<fd>` verified live against `(st_dev, st_ino)`) | `platform: "unix"`, `mechanismVersion: 1`, `volumeId: st_dev`, `fileId: st_ino` | Canonical parent handle + temp file (`0o600`, `O_NOFOLLOW \| O_CLOEXEC`) + `sync_all` (`fsync`) + `rename` + retained parent handle `sync_all`; retained `O_NOFOLLOW` `fs2` lock inode with post-lock inode verification | **Qualified (GitHub Actions Linux `ext4` CI verified in #2337 / `8ff6448a`)** |
| macOS other local or network FS (`hfs`, `smbfs`, `nfs`, `webdav`, `afpfs`, `msdos`, `exfat`, `fuse*`, `devfs`, `autofs`) | `fstatfs` allowlist | Rejected | Rejected | Rejected | **Unsupported (`identity_unsupported`)** |
| Linux other local, volatile, or network/overlay FS (`ext2`, `ext3`, `xfs`, `btrfs`, `tmpfs`, `nfs`, `smb2`, `cifs`, `fuse`, `overlayfs`, `msdos`) | `fstatfs` magic + `mountinfo` `fstype` allowlist | Rejected | Rejected | Rejected | **Unsupported (`identity_unsupported`)** |
| Windows (all filesystems) | Fail-closed compile-time stub | Rejected | Rejected | Rejected | **Unsupported (`identity_unsupported`) until dedicated Windows-host qualification** |
| Any other OS | Fail-closed compile-time stub | Rejected | Rejected | Rejected | **Unsupported (`identity_unsupported`)** |

No path-only fallback exists on any unsupported platform or filesystem.

## Observed evidence

### Local macOS APFS qualification (2026-11-29)

- **Host:** macOS `26.6.2` (`25G83`), Darwin `25.6.0` (`arm64`), case-insensitive `apfs` volume.
- **Toolchain:** `rustc 1.96.0 (ac68faa20 2026-05-25)`, `git 2.54.0 (Apple Git-157)`, `git2 0.20` (`libgit2-sys 0.18.8+1.9.7`).
- **Reproducible command:**

```bash
cargo test --manifest-path crates/orkworksd/Cargo.toml repository_identity -- --nocapture
```

- **Verified behaviors:**
  - **Handle-backed path & object identity (`platform.rs`):** Symlink aliases and differently-cased APFS aliases (`mixedcasedir` vs `MixedCaseDir`) resolve to identical `PathIdentity` bytes and identical `(st_dev, st_ino)` `DirectoryObjectIdentity`.
  - **Replacement, symlink swap, unlinking, and relocation (`platform.rs`):** Moving a directory changes `PathIdentity` while preserving `DirectoryObjectIdentity`, and `verify_handle_live()` on the old retained handle fails closed with `identity_invalid`. Replacing the directory at the original path with a symlink fails closed with `identity_invalid` (`ELOOP`). Replacing it with a new directory keeps `PathIdentity` while changing `DirectoryObjectIdentity`, and `verify_handle_live()` rejects the swap. Removing a held empty directory fails closed with `identity_invalid` (on macOS APFS, Darwin retains `st_nlink > 0` on the open descriptor, so the canonical-path `O_NOFOLLOW` re-open catches `ENOENT` and maps it to `identity_invalid`).
  - **Durable publication & retained locking (`platform.rs`):** Staging, rename, and directory sync bind to the verified canonical parent handle; new creation sets mode `0o600`, replacement atomically swaps to a new inode with zero leftover `.tmp` files, simulated failure before rename preserves prior bytes and cleans up the staging file, and simulated failure after rename leaves newly published bytes durable. `RetainedRegistryLock` retains its exact `(st_dev, st_ino)` inode across cycles, verifies post-lock inode linkage, enforces bounded contention timeout (`identity_lock_timeout`), and rejects symlinked lock paths (`O_NOFOLLOW`, `identity_invalid`).
  - **Strict records & contract digest (`records.rs`):** Synthetic `RepositoryBinding` produces the exact 308-byte canonical body and digest `9031986d5ccb5052a9cc5c654980fd20c5d1f1cf0b5d03a34143705f04f21e74` specified in `docs/superpowers/specs/2026-10-04-configuration-learning-design.md`. Strict JSON parsing rejects duplicate keys, unknown fields, floating-point numbers, UTF-8 BOM, uppercase hex IDs, invalid base64, and tampered digests.
  - **Explicit-CWD `git2` discovery & linkage (`discovery.rs`):** Verified primary, subdirectory, symlink alias, linked worktree, separate Git directory (`.git` file without linked status), bare repository rejection + bare-backed linked worktree acceptance, submodule, independent clone, independent nested repository, unborn HEAD, non-Git rejection, broken `gitdir` back-pointer rejection, 32-link traversal cap enforcement, and ignored inherited `GIT_DIR`/`GIT_WORK_TREE`/`GIT_COMMON_DIR`.
  - **Bounded registry lifecycle (`store.rs`):** Verified unregistered read-only resolution without creating files, enrollment deduplication across 6 concurrent threads, linked-worktree family sharing with distinct worktree snapshots, same-family worktree-swap drift rejection on `revalidate`, replacement/relocation drift with exact existing binding reference, explicit retirement without deleting files, retired-ID fencing across move-away-and-back, corruption/symlink/oversize (> 8 MiB) blocking, explicit new-epoch `reset()` and `restore_as_new_epoch()` invalidating prior bindings, capacity exhaustion at 1,024 records preserving existing records without eviction, and bounded lock-contention timeouts.

### Linux `ext4` and Windows PR CI qualification (2026-11-29)

- **Verified merge commit:** `8ff6448a` ([PR #2337](https://github.com/Rambolarsen/orkworks/pull/2337), reviewed head `6cbfda955181777fd88272e6e1be3c59a71fea03`).
- **`PR CI / Rust` (Ubuntu Linux `x86_64`, `GITHUB_ACTIONS=true`):** Mandatory positive qualification passed on Linux `ext4` (enforcing `fstatfs` `0xEF53`, `/proc/self/fdinfo/<fd>` `mnt_id`, `/proc/self/mountinfo` `major:minor` + `fstype == "ext4"`, `/proc/self/fd/<fd>`, `O_NOFOLLOW` re-check, durable atomic publication, retained lock, and all 7 `git2` layouts).
- **`PR CI / Windows custom inference` (Windows `x86_64`):** Compiled cleanly with fail-closed `identity_unsupported` stubs; full Windows native handle/durability qualification remains deferred to a dedicated Windows-host task.

### Windows x64 NTFS component observations (2026-11-30)

[#2384](https://github.com/Rambolarsen/orkworks/pull/2384) accepted the
[drive-letter profile and qualification plan](https://github.com/Rambolarsen/orkworks/blob/79e8b5bf9aade30cd07fe6491948281cb71e272b/docs/superpowers/specs/2026-11-30-windows-repository-identity-design.md)
for [#2376](https://github.com/Rambolarsen/orkworks/issues/2376).
Non-elevated synthetic probes on Windows build 26300, with a fixed local NTFS
scratch directory, supplied initial component observations:

- A case alias returned the same normalized DOS path and complete
  `FileIdInfo` identity. The canonical path reopened with final-component
  reparse suppression and matched that identity. Separate handle observations
  distinguished a moved directory from a replacement at its former path.
- A second process received lock violation while the first held its exclusive
  one-byte `LockFileEx` lock. The exact file reopened with the same ID and
  resisted replacement while the handle denied delete sharing. A fresh
  process acquired the lock after release.
- Four synthetic writers flushed and closed a same-directory stage, then exited
  before or after `MoveFileExW` for initial creation and replacement. The move
  used `MOVEFILE_WRITE_THROUGH`, with `MOVEFILE_REPLACE_EXISTING` only for
  replacement. A completed move exposed the exact staged file ID. Under a
  fresh lock, the before-move cases had an intact stage and the expected absent
  or old target. The after-move cases had the exact new bytes and no stage.

These initial probes established writer-process recovery and local visibility
on one host.

### Repeatable Windows identity probes

Repeatable fixtures cover Git layouts, path handling, junctions, and directory
symlinks. [PR #2400](https://github.com/Rambolarsen/orkworks/pull/2400) ·
[PR #2496](https://github.com/Rambolarsen/orkworks/pull/2496)

On Windows x64 with a fixed local NTFS temporary directory and permission
to create directory symlinks, run:

```powershell
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd repository_identity::platform::windows_tests -- --include-ignored
```

The Windows CI job checks discovery and runs five probes. They use
disposable paths and native APIs to compare primary and linked Git
worktrees with a separate clone, reopen a long non-ASCII path, read a case
alias, and distinguish relocation from replacement. The fixture uses
`git2` to create and inspect the Git layouts.

The junction and directory-symlink probes resolve an ordinary alias to the
same normalized locator, volume serial, and 128-bit file ID as the target.
After relocation, they redirect the original canonical path to the retained
directory. An ordinary open still resolves to that directory. An open with
`FILE_FLAG_OPEN_REPARSE_POINT` reports the reparse point and a different file
ID at the old path.

### Registry scratch path controls

Run the local suite on non-elevated x64 Windows Python 3.13 or later from an owned
checkout on fixed local NTFS with reviewed ancestor custody and
permission to create directory and file symlinks.

```powershell
python -X dev -B scripts/qualification/ntfs_registry_durability.test.py
```

The suite checks the registry directory before lock acquisition. A retained generic-read
handle without delete sharing blocks a rename with `ERROR_SHARING_VIOLATION`.
The same rename succeeds after the handle closes. The recovery reader rejects
symlinks at either registry directory or at `registry.lock`, `registry.json`,
or `registry.pending`, even when they lead to valid synthetic fixture data.

The disposable writer and reader verify the protected owner-only ACL on
the opened registry objects. The controls refuse a protected default ACL
with multiple entries, inherited ACLs, an extra explicit allow entry, and
a replaced intermediate directory. A pre-move ACL failure preserves the
old target. A post-move ACL failure leaves publication unconfirmed. The
runner supplies the witnessed volume, ancestry and base identities. The
writer records both registry directory identities, and recovery checks
each identity before proceeding. The local harness rejects incomplete,
oversized, ambiguous or out-of-order markers and checks the marker
against the witnessed volume, native directory and lock IDs, and pinned
digests before accepting an interruption.

Production registry ACL admission, unsupported-volume refusal, other
reparse targets, full adapter recovery, and survival of an acknowledged
update across system interruption still need evidence. Windows continues
to return `identity_unsupported` under ADR 0080.

## Remaining explicit limits

- **Same-user TOCTOU and identifier reuse:** Opened handles and `O_NOFOLLOW` rechecks detect observable swaps, but cannot provide native filesystem confinement or prove that an unobserved same-user delete/recreate did not reuse an inode number.
- **Direct byte-for-byte registry rollback:** Durable atomic publication protects against torn writes and crash-before/after-rename inconsistency, but does not prevent a same-user filesystem copy from restoring an older `registry.json`.
- **Unverified OS/filesystem combinations remain unsupported:** `hfs`, `ext2`, `ext3`, `xfs`, `btrfs`, non-local/volatile filesystems, and Windows (handle-backed `GetFinalPathNameByHandleW`, `FileIdInfo`, NTFS/ReFS allowlisting, and `ReplaceFileW`/`MoveFileExW` durability) remain `identity_unsupported` until separately host-qualified.
- **Runtime activation remains gated:** Enrollment requires the crate-internal `ElectronRunPreparationEnrollmentAuthority` witness; no HTTP endpoint, `AppState` instance, or `#610` orchestration consumer is wired by `#810`.

### Hosted runner readiness for the orderly NTFS preflight

The completed AppX job used the `ubuntu-24.04` x64 label and reported runner
image `20261122.23.1`. After removing preinstalled tools, its filesystem
report for `RUNNER_TEMP` showed 115 GiB available on a 145 GiB root filesystem.
The Windows guest passed with KVM exposed inside its container. The archived
log establishes capacity after cleanup and acceleration in that container.
It leaves free space before cleanup and direct access by the runner process
unmeasured. GitHub lists 14 GB of SSD for the standard public runner label,
so use a measurement from the nominated image and workspace for the 40 GiB gate.
[Archived AppX run](https://github.com/Rambolarsen/orkworks/actions/runs/46597548530/job/142476255454) ·
[Pinned AppX workflow](https://github.com/Rambolarsen/orkworks/blob/f2096ed525c078e806c237d373f9d0f9f298cb39/.github/workflows/windows-appx-test.yml) ·
[Runner image release](https://github.com/actions/runner-images/releases/tag/ubuntu24%2F20261122.23) ·
[GitHub-hosted runner specifications](https://docs.github.com/en/actions/reference/runners/github-hosted-runners#standard-github-hosted-runners-for-public-repositories)

For a candidate runner, record the actual image version and architecture,
available bytes on `RUNNER_TEMP` before provisioning, and whether the job user
can open `/dev/kvm` for reading and writing directly. On that same image,
record the exact installable versions of `qemu-system-x86`, `ovmf`, `swtpm`,
and `xorriso` for the approval packet. Runner-label history and device presence
alone leave these inputs unresolved. The merged workflow checks the approved
revision and image, requires at least 40 GiB before installation, and requires
direct KVM access before downloading guest media. Its QEMU run verifies enabled
acceleration through QMP. Owner approval of the exact dispatch inputs and
one-job budget remains a prerequisite.
[Orderly preflight workflow](https://github.com/Rambolarsen/orkworks/blob/c003f0e984a9a5068b07726953e2ac2dba621362/.github/workflows/windows-ntfs-preflight.yml#L37-L100) ·
[QEMU acceleration check](https://github.com/Rambolarsen/orkworks/blob/c003f0e984a9a5068b07726953e2ac2dba621362/scripts/qualification/ntfs_hosted_preflight.py#L193-L196) ·
[Qualification plan](../superpowers/plans/2026-11-30-windows-repository-identity-qualification.md#hosted-kvm-preflight-proposal)

#### Direct hosted-runner readiness receipts — 2026-12-10

The read-only [runner readiness workflow](https://github.com/Rambolarsen/orkworks/blob/725120fa7807fc1ebeb6cfdeb1f06a611037fdce/.github/workflows/windows-ntfs-runner-readiness.yml)
records pre-provision capacity, the job user's direct KVM open and ioctl,
and cached host-package candidates plus an install simulation. It does not
install software or start a guest. A successful diagnostic job is not
the same as a ready runner.

The historical [2026-12-02 receipt](https://github.com/Rambolarsen/orkworks/actions/runs/46825026495/job/143267889327)
and one owner-authorized [2026-12-10 refresh](https://github.com/Rambolarsen/orkworks/actions/runs/48543336573/job/149140885795)
both completed successfully on the standard `ubuntu-24.04` X64 label;
the readiness workflow blob `de136a1fd86c0a51707921c1972d99724b9326b1`
is unchanged between the two exact dispatched revisions.

| Witness | December 2 | December 10 |
| --- | --- | --- |
| Main revision | `be8008631885bd51ca610ec582664cd37d138d00` | `725120fa7807fc1ebeb6cfdeb1f06a611037fdce` |
| Runner image | `20261122.23.1` | `20261129.29.1` |
| Architecture | X64 / x86_64 | X64 / x86_64 |
| Free bytes at RUNNER_TEMP before provisioning | 90,939,424,768 | 91,018,911,744 |
| 40 GiB capacity gate | Pass | Pass |
| Job-user direct read/write open of /dev/kvm | Denied (errno 13) | Denied (errno 13) |
| KVM API version | Unavailable | Unavailable |
| Cached package install simulation | Pass | Pass |

The cached package candidates agreed across the two observations:

| Package | Exact cached candidate |
| --- | --- |
| qemu-system-x86 | `1:8.2.2+ds-0ubuntu1.18` |
| ovmf | `2024.02-2ubuntu0.10` |
| swtpm | `0.7.3-0ubuntu5.24.04.1` |
| xorriso | `1:1.5.6-1.1ubuntu3` |

These are candidates from the cached package index and simulation, not an
installed-tool or guest-boot receipt. Both measured runner images fail the
direct KVM prerequisite despite adequate storage and the earlier AppX
container success. The December 10 diagnostic consumed its single
authorized job; no orderly-preflight workflow, privilege or group changes,
package installation, media download, container fallback, or guest
provisioning followed. No automatic retry or relaxation of the direct
access gate is justified.

**Disposition:** unarmed for the orderly trial. Keep #2376 open and Windows
repository identity at `identity_unsupported`. Resume only on an explicitly
nominated, owner-authorized runner profile with verified direct KVM
access, capacity, exact image and package inputs. An alternate
acceleration or container arrangement would need separate review of the
guest custody and isolation contract before use. The orderly reboot,
abrupt-system-loss durability, production registry admission and runtime
activation gates remain open.
