---
type: Design Specification
title: Windows repository identity on local NTFS
description: Accepted evidence-gated identity and publication profile for the dormant repository registry on Windows x64.
tags: [orkworks, repository-identity, windows, design]
status: draft
workflow_status: accepted
---

# Windows repository identity on local NTFS

**Status:** Owner accepted this design profile on 2026-11-30. Acceptance supplies no Windows eligibility or runtime launch authority; the native qualification gates below remain binding.

**Tracking:** [#2376](https://github.com/Rambolarsen/orkworks/issues/2376), under [#738](https://github.com/Rambolarsen/orkworks/issues/738). It extends the accepted identity decision in [ADR 0080](../../adr/0080-repository-identity-across-worktrees.md) and the existing [platform matrix](../../validation/repository-identity-platforms.md). The schema, registry path, digest domains, caps, epochs, retirement and source-worktree bindings remain unchanged.

## Accepted profile

Qualify only Windows x64 on a fixed, local NTFS volume with a stable drive-letter locator. Keep every other Windows filesystem, network or removable volume, UNC/device path, ambiguous mount alias and unverifiable case-sensitive path unsupported. A volume-GUID locator would widen the path contract and is deferred. A path-only or 64-bit file-index fallback is prohibited.

The proposed adapter retains each directory handle and derives both fields of identity from that handle: `GetFinalPathNameByHandleW` with normalized DOS-path output for the exact UTF-16LE path units, and `GetFileInformationByHandleEx(FileIdInfo)` for the volume serial plus all 128 file-ID bits. `GetVolumeInformationByHandleW` must identify NTFS on the same handle. Microsoft documents the final path of a resolved link and the pair of volume serial and file ID as the way to compare opened objects ([final path](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getfinalpathnamebyhandlew), [file ID](https://learn.microsoft.com/en-us/windows/desktop/api/winbase/ns-winbase-file_id_info), [volume query](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getvolumeinformationbyhandlew)). These APIs alone do not establish durable publication, continuous pathname custody or resistance to same-user replacement.

### Directory identity and aliases

Open the discovered common directory, private Git directory and worktree root as directories with `FILE_FLAG_BACKUP_SEMANTICS`. Resolve a normal symlink or junction to its target, then retain the target handle. Require a normalized `\\?\X:\...` drive path, a fixed local drive, NTFS from the handle, a directory object, nonzero supported file ID, and the accepted 4,096-byte native-path and 128-byte identity-field bounds. Preserve the returned UTF-16 code units exactly; do not lower-case, Unicode-normalize, round-trip through a lossy string or infer the path from Git metadata. Windows documents the directory-open and reparse behavior of `CreateFileW` ([CreateFileW](https://learn.microsoft.com/en-us/windows/desktop/api/fileapi/nf-fileapi-createfilew)).

Reopen the normalized path without following a final-component reparse point and compare the reopened handle's volume serial and complete file ID with the retained handle. Recheck both handles and the canonical path at every existing `verify_handle_live` call. A case alias, junction or symlink may resolve to an existing registration only when the resulting canonical path and native object identity both match. A different object at the same path or the same object at a different canonical path triggers the existing drift/retirement rule. Reject an unsupported reparse target, inconsistent alias or path that cannot be safely reopened; never accept an alias merely because its text compares equal. A retained handle reduces observable substitution but does not eliminate same-user races or file-ID reuse after deletion.

### Registry lock and publication

Keep the existing installation-local `v1/registry.json` and one retained lock-file object. Verify the registry parent as a qualified directory before opening its lock, stage or target. Open the lock file as a regular non-reparse object, deny delete sharing while held, take a bounded exclusive `LockFileEx` byte-range lock, then reopen its path and compare full file identity. Keep the handle and lock across the registry read/commit; release on handle close. Never unlink or replace the lock file, break a lock by age, or hold it over Git discovery, model calls, process launch or workspace lease operations.

For a publication candidate, create a private same-directory staging file exclusively, write the bounded complete v1 document, call `FlushFileBuffers` on its open handle, then close that handle before moving it. Revalidate the parent, lock and target path; reject a reparse target, unexpected target type, substituted parent or cross-volume staging. Try `MoveFileExW` with `MOVEFILE_WRITE_THROUGH` and, for replacement, `MOVEFILE_REPLACE_EXISTING`, without `MOVEFILE_COPY_ALLOWED`. Reopen the target under the same lock and validate its complete record and identity. If the move or any post-move check fails, report publication unconfirmed; do not publish another record until recovery under the retained lock establishes an absent initial record, the previous complete record or the new complete record. Leftover staging files confer no authority and may be cleaned only after the authoritative target has been classified. Never interpret an I/O error as an absent registry.

The Windows API documentation explicitly describes `MOVEFILE_WRITE_THROUGH` flushing a move **performed as copy-and-delete**; it does not by itself prove same-volume rename durability through abrupt system power loss ([MoveFileExW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw)). `FlushFileBuffers` on the staged file and process-interruption fixtures are necessary checks, but are insufficient to claim ADR 0080's durable publication requirement. Keep Windows `identity_unsupported` until an approved disposable NTFS VM power-loss experiment, or independently reviewed equivalent evidence, demonstrates the required complete-old-or-complete-new recovery for initial and replacement publication. A negative result requires a revised mechanism and owner review before implementation proceeds.

### Recovery and compatibility

Under the exact retained lock, parse only a complete valid v1 target. A missing target yields `identity_unregistered` on read; later explicit enrollment creates a fresh random epoch under the existing store contract, so an old binding cannot validate. During one ambiguous publication, the caller must classify the target before any new mutation. Across a restart, the v1 store has no independent marker to distinguish a never-enrolled installation from a deleted registry; do not claim that distinction or treat an old binding as current. Corrupt bytes, conflicting old/new evidence or unverifiable native identity block resolution. Recovery never fabricates a record from a staging file, restores an old epoch, or silently resets the registry. The accepted reset/restore operation still creates a fresh random epoch and invalidates old bindings. Existing macOS APFS, Linux ext4 and unsupported-platform behavior remain byte-compatible; no migration, new route, `AppState` wiring or #610 launch consumer is part of this slice.

## Alternatives considered

| Approach | Disposition |
| --- | --- |
| Drive-path NTFS profile with full handle identity and separate durability gate | Accepted: smallest local profile consistent with existing UTF-16LE binding and fail-closed registry. |
| Volume-GUID canonical locator | Deferred: could cover more mount aliases, but changes the accepted locator and consumer revalidation contract. |
| Keep Windows unsupported | Required outcome if any identity, alias, lock or power-loss publication check remains unproved. |

## Qualification and activation gates

The [scoped plan](../plans/2026-11-30-windows-repository-identity-qualification.md) separates native evidence from adapter wiring. Evidence must cover primary and linked worktrees, distinct clones, case/non-ASCII/long paths, junction/symlink aliases, same-path replacement, relocation, unsupported volumes, lock contention and substitution, initial/replacement publication, interruption before/after move and abrupt system loss. Record OS build, architecture, NTFS volume class, Rust/toolchain versions, exact source revision and failures. Preserve negative controls for PID-independent object identity, stale registrations, corrupt records and no path fallback.

Owner acceptance of this profile was recorded on 2026-11-30. Passing source fixtures or a process-kill test alone does not change the platform matrix. A later qualified adapter updates ADR 0080 and the platform record with exact evidence; #610 activation retains its separate capability, plan and admission gates.
