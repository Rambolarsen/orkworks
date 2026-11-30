---
type: Implementation Plan
title: Qualify repository identity on Windows x64 NTFS
description: Proposed native directory identity, retained registry locking, and publication qualification for the dormant Windows repository identity adapter.
tags: [orkworks, taskmaster, repository-identity, windows]
status: draft
---

# Qualify repository identity on Windows x64 NTFS

[#2376](https://github.com/Rambolarsen/orkworks/issues/2376) is a prerequisite for
Windows support under [ADR 0080](../../adr/0080-repository-identity-across-worktrees.md).
The [configuration learning contract](../specs/2026-10-04-configuration-learning-design.md)
defines the registry and binding. The [platform record](../../validation/repository-identity-platforms.md)
documents the current Windows refusal. This proposal covers only the dormant
substrate. The owner selected this profile for qualification on 2026-11-30.
See [ADR 0127](../../adr/0127-windows-ntfs-repository-identity.md) for the proposed platform decision.

## First Windows profile

- Admit native Windows x64 on a fixed local NTFS volume with a Win32 volume GUID
  root. Keep all repository directories used by a single binding on that volume.
  Qualify the installation registry independently on fixed local NTFS. Deny remote,
  removable, other filesystems, drive substitutions, device namespaces supplied by
  callers, and paths whose volume or canonical spelling cannot be proved.
- Open the volume root, then walk one component at a time relative to retained
  handles. Refuse reparse entries at every level, including junctions, symlinks
  and mounted folders. Verify each opened directory's type and volume. Use the
  existing [Windows image storage implementation](https://github.com/Rambolarsen/orkworks/blob/674c777c/crates/orkworksd/src/image_context/storage/windows/native.rs)
  as a reference for native opens and private directory checks. Repository
  directories need ordinary read access. Registry files and directories require
  the verified current user owner and private ACL policy. [Native relative opens](https://learn.microsoft.com/en-us/windows/win32/api/winternl/nf-winternl-ntcreatefile)
- Use the normalized volume GUID path returned by the held directory handle as
  the locator, encoded as exact UTF-16LE in the existing v1 path field. The Windows
  adapter admits only that canonical namespace even though the generic decoder
  accepts a wider grammar. Record `platform: windows`, mechanism version 1, lowercase
  volume GUID paired with the 16-digit lowercase hex volume serial, and the 128-bit
  file ID as 32 lowercase hex digits in returned byte order. Drive letter and case
  aliases qualify only when they return the same locator bytes and native identity.
  Refuse inconsistent aliases. [Canonical path API](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getfinalpathnamebyhandlew),
  [native file identity](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_info)
- Keep explicit-CWD git2 discovery and the existing family and worktree binding
  checks. Reopen the canonical locator through the same verified component walk
  and compare it with the retained object at each existing revalidation point.
  A new object at the same locator or the same object at a new locator is drift.
  Keep explicit retirement and new enrollment for repository moves. Reject stale
  worktree snapshots. Preserve the current epoch, digest domains and record limits.

## Registry publication and recovery

- Protect the private registry directory and exact `registry.lock` entry with
  retained handles. Open the lock without delete sharing, verify its identity
  against a fresh relative open after acquiring a one-byte exclusive
  `LockFileEx` lock, and preserve the existing two-second contention deadline.
  Use nonblocking contention attempts under that deadline. Read or create only
  the approved single-component names relative to the verified parent and
  check file type, link count and ACL. Reject link or parent drift.
  [Windows byte range locks](https://learn.microsoft.com/en-us/windows/win32/fileio/locking-and-unlocking-byte-ranges-in-files)
- Under that lock, create a private same-directory `registry.pending` stage exclusively. Write
  bounded canonical bytes and flush the file handle. Call
  `NtSetInformationFile(FileRenameInformation)` on the held stage with the
  retained parent. Use non-replacing creation for a proven
  absent target. For replacement, require the exact previously read target and
  bytes immediately before rename. Verify the destination identity equals the
  stage identity and reread the complete strict registry before returning.
  The lock serializes cooperating processes. The target comparison does not
  make the rename an atomic comparison against a same-user writer.
  [Native rename structure](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/ns-ntifs-_file_rename_information)
- Treat failures before rename as unpublished and preserve the prior bytes.
  A failure at or after rename requires a fresh locked read. For a retained
  attempt, complete old bytes mean unpublished, complete staged bytes mean
  visible publication, and any other observation is unresolved. Across restart,
  use only the complete validated canonical registry at its normal name. Never
  promote a stage. An absent target beside a leftover stage or an invalid
  target blocks enrollment and requires the existing explicit recovery path.
  A preexisting stage blocks another publication until explicitly resolved under
  the lock. Remove only an exactly owned stage. If native interruption can make a
  previously published registry look like an untouched store, keep the adapter
  unsupported until the owner approves a separate recovery design.
- Prove durability separately from visibility. File flush covers staged file
  data. It does not by itself establish persistence of a subsequent namespace
  change. `REPLACEFILE_WRITE_THROUGH` is unsupported. The documentation for
  `MOVEFILE_WRITE_THROUGH` explicitly describes a flush for copy-and-delete,
  which is outside this design. Volume flush requires administrator privileges.
  Keep Windows enrollment unsupported unless normal-user publication can be
  qualified for the required crash outcomes on the selected profile.
  [File flush](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-flushfilebuffers),
  [replace flags](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-replacefilew),
  [move flags](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw)

## Implementation and evidence

1. Use ADR 0127 as the scoped qualification decision. Own native work
   under `crates/orkworksd/src/repository_identity/`. Keep the registry codec,
   enrollment authority and production routing at their existing boundaries.
2. In disposable Git and registry roots, qualify primary and linked worktrees,
   distinct clones, case and drive aliases where supported, Unicode and long
   paths within the existing 4,096-byte native path cap. Test final and ancestor
   reparses, unsupported volumes, stale retained handles, directory replacement,
   relocation, and explicit retirement. Bind observations to actual opened
   handles and report the Windows build, target, filesystem and Rust toolchain.
3. Exercise independent process lock contention and release, concurrent enrollment,
   first publication and replacement, corrupt objects and ACL refusal. Interrupt
   a fixture process before and after rename and check old/new bytes from a fresh
   lock holder. Process termination establishes process recovery. For durable
   namespace qualification, obtain authoritative evidence for the exact mechanism
   or use a separately approved, disposable NTFS guest fault test. Verify intact
   prior bytes before commit, complete old or new bytes across interruption, and
   exact new bytes after a successful return, with reset and restore fencing.
4. Run focused native tests and existing Unix regressions. Require actual test
   discovery and success in Windows CI. Run repository verification and review the
   current code diff. Record outcomes in the platform qualification note, including
   any unsupported profile or incomplete evidence. Enable the dormant adapter only
   after both identity and publication evidence pass.

## Initial native observations

On Windows build 26300, a disposable fixed local NTFS root supplied the same
volume GUID locator and full file identity through a case alias and a canonical
reopen. A relocated held directory kept its identity at a new locator. Its
replacement kept the old locator and had a different identity.

A non-elevated process flushed a private synthetic stage and attempted the
same held-parent rename through two interfaces. Win32
`SetFileInformationByHandle(FileRenameInfo)` returned error 87. Native
`NtSetInformationFile(FileRenameInformation)`, which the existing Windows
image store uses, succeeded for first publication and replacement. The
destination file ID matched the held stage and a new read returned the exact
fixture bytes in each case while the writer was alive.

On the same build, a non-elevated process acquired the byte-range lock, reopened
the same file ID, and blocked another process from taking the lock or replacing
the file. A new process acquired the lock after release.

Four synthetic writers exited before or after native rename for initial and
replacement publication. Each held the lock and flushed the stage before exit.
A fresh lock holder saw no target plus the stage before initial publication,
old target bytes plus the stage before replacement, and exact new target bytes
with the stage gone after each rename. These are observed process-exit outcomes
for the fixture. Relative no-reparse traversal, private ACL checks, realistic
Git layouts, the adapter's recovery decisions and system interruption remain to
be qualified.

## Plan review

**Ready for native qualification. Investigate publication durability before enabling
Windows enrollment.** The significant unknown is persistence of the canonical name
after a completed handle-relative rename. The recovery tests distinguish an
operating system crash from a writer exit, and no passing visibility test can
satisfy the durability gate.

| Dimension | Rating | Reason |
| --- | --- | --- |
| Dependencies | 2 | Existing git2 and registry contracts with one Windows implementation seam. |
| Blast radius | 2 | Dormant adapter and platform fixtures. |
| State changes | 2 | Existing bounded registry on a new qualified platform. |
| Reversibility | 2 | Adapter can return to unsupported. Retained registry bytes remain intact. |
| Uncertainty | 4 | Windows handle and namespace persistence evidence is still required. |

Total: 12/25. Review decisions cover alias refusal, exact persisted Windows
identifiers, private registry ownership and the durability pass condition.