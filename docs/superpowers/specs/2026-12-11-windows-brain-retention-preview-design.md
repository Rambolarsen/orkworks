---
type: Design Specification
title: Windows Brain retention preview qualification
description: Proposed native read-only Windows x64 local NTFS profile, sharing and acceptance evidence for the Brain report retention preview.
tags: [orkworks, windows, privacy, retention, taskmaster]
status: draft
workflow_status: blocked-native-graph-writer-sharing
---

# Windows Brain retention preview qualification

[Issue #2173](https://github.com/Rambolarsen/orkworks/issues/2173) ·
[Approved report/diagnostic preview contract](2026-12-10-report-diagnostic-retention-preview-design.md) ·
[Preview implementation #3214](https://github.com/Rambolarsen/orkworks/pull/3214).
Source inspected at `7fd9e721` on 2026-12-11. The owner authorized investigating
Windows qualification after [diagnostic producer qualification](../../validation/routine-diagnostic-retention-qualification.md).
The current code returns `unsupported_platform` on Windows. The staged
qualification below produced **negative native evidence**; do not enable this
candidate. A different writer/reader design would require separate review.

## Decision and alternatives

Qualify only the existing **read-only** preview on Windows x64 using handles
opened without write, delete or create authority and with read/write/delete
sharing. Hold the active lease and observe the existing Brain run generation
and recommendation idle epoch rather than taking their exclusive operations.
Anchor reads, validate every identity and required record, and discard on
change. A sharing conflict is unavailable, not a retry on a less strict path.
The alternative of holding an exclusive owner operation or pinning the namespace
against rename/delete is rejected because preview must not cause ordinary
publication, Forget or recovery to fail. Path-based scans, best-effort lists and
journal recovery are rejected because they cannot prove complete custody and
non-mutating ownership. Keeping Windows unavailable remains the safe fallback
if the candidate cannot be qualified without contention.

| Source seam | Constraint |
| --- | --- |
| `taskmaster/retention_preview.rs` `Selected`, `run_worker`, `collect`; `taskmaster/store/retention_preview.rs` | Current result is fenced by selected instance, adopted identity, exact lease/store owner, Brain generation, recommendation epoch, rereads and deadline. Existing classifier, projections, thresholds, refusal semantics and UI must not change. |
| `image_context/storage/windows/native.rs` `Anchor::open`, `child`, `child_inherited`, `verify_kind`, `names_up_to` | Native relative single-component opens, no-follow leaf checks, fixed NTFS/GUID-volume qualification, identity and bounded enumeration are useful. Default `SHARING` omits delete; the existing anchor intentionally retains ancestors to prevent namespace mutation. Its existing callers' behavior must stay unchanged. |
| `workspace_runtime.rs` `WorkspaceLease::acquire`, `pin_cleanup_lock`; `workspace_runtime/cleanup_namespace.rs` `pin_metadata_root` | The Windows lease records the metadata directory's volume/file identity plus the actual held lock object. Cleanup pins ordinary directories and follows bounded aliases deliberately. Do not acquire cleanup pins for preview; compare native handles against the captured lease instead. |
| `taskmaster/brain_analysis_store.rs` `write_json_atomic`; `taskmaster/store.rs` `put_current`; `harness/integration.rs` `atomic_replace`; `taskmaster/store/rollup_windows.rs` | Both ordinary writers stage and close the source, then replace the existing target (`ReplaceFileW`) or publish a new file; journal recovery has stricter handle-based operations. The preview must not open any writer staging file for data access, impede replacement, or open a mutating/recovering API. |

Microsoft's [ReplaceFileW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-replacefilew)
reference explains the replaced target is opened for read/delete/synchronization
with all three sharing modes; replacement source opening is exclusive. The
[CreateFileW sharing contract](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew)
describes how flags remain in force for an open handle and how omission of
delete sharing restricts rename/removal. These are expectations for the actual
producer interleavings below, not sufficient qualification by themselves.
The [FILE_RENAME_INFORMATION contract](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/ns-ntifs-_file_rename_information)
explicitly limits legacy replacement when the destination has open handles;
POSIX replacement with open handles uses a different information class. Existing
`rollup_windows::Leaf::rename` uses the legacy class through `native::rename_entry`.
This is a likely blocking incompatibility even with all-share reads. Do not
change the production writer or substitute a successful `ReplaceFileW` test for
this graph path. First run a **test-only native sharing probe** holding the
actual candidate read access/sharing on a synthetic destination during an
ordinary graph replacement, with a no-reader positive control. If the writer
cannot finish before reader release, record negative qualification, leave
Windows unavailable and request separate review of any future writer/recovery
redesign. The qualification-only witness in this branch compares the actual
ordinary graph transaction without and with a held all-share destination
reader, verifies the no-reader control, and on failure requires an unpublished
target and exact committed staged intent, then successful ordinary recovery
of the intended record and absence of its journal after reader release. The
native error identifies a post-commit writer failure, not necessarily the
precise failed syscall. It emits a fixed pass or blocked-code receipt. A
blocked witness may pass its measurement test but never passes the product
gate. Only a passing native writer gate justifies building the full candidate
reader described below.

## Candidate native authority and capture

1. **Profile and roots.** Support only x64 fixed local NTFS with persistent ACLs
   and a verified volume GUID, plain local drive paths (disk/verbatim disk),
   ordinary non-reparse ancestors and directories, and case-insensitive
   directories. Verify directory case-sensitivity with the native
   `FileCaseSensitiveInfo` query; unsupported or nonzero flags refuse. The
   [per-directory case sensitivity contract](https://learn.microsoft.com/en-us/windows/wsl/case-sensitivity)
   explains why a case-insensitive lookup cannot be treated as exact in every
   NTFS directory. Refuse UNC/network/removable/non-NTFS, redirected or ambiguous
   ancestors, devices, offline/recall-on-access data and unknown profile checks.
   Use a new explicitly read-sharing variant of the native anchor, reusing its
   qualified-volume and component validation without changing delete-pinning
   defaults elsewhere. Open both the selected metadata root and the store's
   recorded canonical parent from their original path components; compare
   native IDs and lease, rather than using path canonicalization as authority
   or following an alias just to get a local result. `Selected.path` is the
   adoption canonical path, not proof of the original requested path: replace
   the Windows preview's ordinary `WorkspaceIdentity::revalidate` calls with
   the same qualified anchored check of both captured requested/canonical
   workspace paths and the retained adopted directory identity. Reopen all
   bindings during final validation; refuse missing captured identity. Compare
   the native volume GUID as well as volume serial/file index for the retained
   directory and lock and each fresh corresponding handle. Require both the
   workspace and metadata namespaces to qualify (they may be on different fixed
   local NTFS volumes). No path fallback for stored data.
2. **No new writer lock.** Every additional native preview handle (ancestors,
   metadata root, recommendations, journal, lock receipt and data leaf) grants
   only the necessary read/list/attribute/synchronization rights and shares
   read/write/delete. Never request delete access, writer rights, private ACL
   updates, creation, or a new lease. Introduce a Windows lease validation
   function that compares the opened root's native directory identity against
   its captured identity and the anchored ordinary single-link `.sidecar.lock`
   against the held lease file's volume/file identity. The lock receipt needs
   metadata access only; do not read lock contents or call `pin_cleanup_lock`
   / `pin_metadata_root`. No borrowed handle is used after the owner/worker
   lifetime. If all-share read handles nevertheless prevent any qualified
   writer operation, keep Windows unavailable; do not make producers retry
   or wait for the preview.
3. **Exact inventory.** Keep existing optimistic capture and typed decoder; no
   changes to protection predicate or data schemas. Check SQL/cutover markers
   by anchored, no-follow metadata probes (any existing entry, even a
   redirection, forbids the legacy preview). Only a proven missing child of
   the retained parent counts as absence; access denied, sharing conflicts,
   delete-pending, damaged records and unexpected errors refuse. Read only
   `brain-analysis.json` and canonical owned recommendation files, reject
   non-record/staging/unknown entries before reading them, and refuse any
   nonempty or unqualified journal. The current `put_current` staging name is
   `.json.tmp`, and Brain writes random temporary leaves outside the exact
   report name: do not open those sources. Use the same handle-relative native
   open with no reparse traversal. Before requesting list/data access, do a
   metadata-only no-follow/no-recall inspection of every object (use native
   `FILE_OPEN_NO_RECALL` / Win32 `FILE_FLAG_OPEN_NO_RECALL` on the read variant,
   not the existing mutating default). Reject reparse/device, offline/recall
   attributes, wrong type or link count before data-capable opens; recheck
   identity and all attributes on the data/list handle before access and after
   data read. [NtCreateFile](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/nf-ntifs-ntcreatefile)
   describes the no-recall open option; it is not proof of arbitrary filter or
   storage behavior. No remote-provider test or hydration is authorized. Capture identity, size, mtime and exact
   bytes; independent reread, complete directory inventory, lock/root binding,
   and current owner/generation/epoch checks before/after classification remain
   mandatory. A file replacement or root/journal relocation invalidates the
   result rather than locking out publication. Preserve every budget and fixed
   unavailable output; Windows x86/ARM64 remain unsupported.
4. **Bounded native worker.** Reuse one blocking worker slot and five-second
   monotonic deadline from the approved design. Add a bounded native enumeration
   variant that checks cancellation/deadline before each `GetFileInformationByHandleEx`
   call and per returned record, with restart enumeration on reread. Check the
   deadline before each path component, native inspection and bounded data-read
   chunk (e.g. 64 KiB), including final identity validation; never start another
   native call after expiry. 1,024 total enumerated entries, 50 report rows,
   8 MiB report, 1 MiB recommendation and 32 MiB total bytes including rereads
   remain the same; no truncation. A native read that stalls may retain its
   worker/lease until settlement; the caller receives unavailable and no new
   worker/queue is admitted. This is not hard synchronous I/O cancellation.

## Native acceptance gate before availability

Use only isolated disposable native Windows x64 fixtures on a verified fixed
NTFS volume (no live workspace inspection). Add exact test-discovery assertions
and actual execution to `windows-inference` in `.github/workflows/pr-ci.yml`;
that job is routed for sidecar changes. A missing test, skipped prerequisite,
unsupported runner filesystem or failed Windows check cannot qualify the
profile. Require one actually executed pass for every exact required test (not
an ignored, filtered-zero, or fixture-setup early return). The test-only fault/synchronization seam must hold the same handles
used by the candidate reader, with bounded gates to avoid hanging CI; never
introduce an operational pause or a second writer into production.

| Native fixture | Required observation |
| --- | --- |
| Correct local lease, complete format-1 report and recommendation graph; confirmed absent report | Exact classifier/protected pins, available zero only on proven absence, no created report; byte-identical inputs and namespace. Authenticated HTTP route works for the selected profile and still refuses wrong authority/invalid threshold. |
| Different lease/root, substituted lock under the same root, same-name workspace at a different root, replaced parent/root or recommendation directory, stale workspace instance, renamed/missing leaf during capture | Unavailable, no rows, no fallback or reopening a different workspace's records. Fresh identity and generation/epoch fences hold. |
| Real local junction/reparse leaf or ancestor, hard link, marker, nonempty journal, staged/unknown record, case-sensitive or offline/recall profile | File/namespace refusal without traversing alias or repairing/recovering; external synthetic bytes unchanged. Execute real junction and hard-link fixtures or report unqualified; do not silently skip them. Cover case-sensitivity/profile rejection with native evidence or keep unqualified. |
| Existing Brain report replacement with candidate report reader held; recommendation `put` replacement with candidate record handle held; legitimate publication during complete capture | Actual producer completes on schedule without sharing violation or Busy, bytes/current record are writer's intended output, preview discards stale result; no writer retries/delays introduced. Exercise exact `ReplaceFileW` path, not only reading after writer completion. |
| Actual `apply_recommendation_graph_transaction` replacement (`FileRenameInformation`), normal recommendation removal/Forget, and empty-journal recovery with the candidate's journal/ancestor/record handles present | Each actual writer succeeds and its intended bytes and namespace are observable **before** releasing the paused reader; preview refuses changed ownership/journal. Do not claim new crash durability on Windows. Existing recovery fixture uses only synthetic data; preview does not recover pending journal on its own. Test all three independently of `put`/`ReplaceFileW`; if legacy rename or directory delete semantics invalidate non-contention, keep unavailable. |
| Sharing-denied read, oversized report/record, entry/aggregate budget, deadline checks including multi-batch directory enumeration, timeout worker settlement | Fixed unavailable (not zero), no additional I/O initiated after expiry beyond unsettled native call, no unbounded iteration or worker queue, source unchanged. |

Retain existing POSIX, classification, IPC/Settings/auth and concurrency
regressions; verify full repository and current exact-code review. A Windows
CI positive/negative result is source/native fixture qualification of that
profile only, not installed-release evidence. Do not enable the Windows route
in a merged change before this gate passes on exact candidate source; if a test
cannot be run, leave Windows production preview unavailable and record the gap.
Do not change the release pipeline, retention setting or count eviction.

## Native witness result — 2026-12-11

**Blocked.** The test-only graph-writer witness executed exactly once on the
Windows x64 runner in [PR #3234, native job](https://github.com/Rambolarsen/orkworks/actions/runs/48724133701/job/149777483273)
for code head `06ed8276af586447741cab6a1e9db9c828cb1b66`. The job concluded
success and its check-run notice reported
`WINDOWS_RETENTION_PREVIEW_GRAPH_PROBE=blocked-5` (Win32 access denied).
This is a successful measurement of failed qualification, not a passing
product safety gate.

The assertions had already verified fixed local NTFS fixture setup, normal
graph replacement without a held reader, and a live candidate data-reader
handle with all three sharing modes. While that handle remained live, the
actual `apply_recommendation_graph_transaction` returned a native error after
committing the manifest; the original published bytes and exact intended
staged bytes were intact. After the reader closed, the normal store owner
recovered the intended record and removed the journal. The native error does
not independently identify the exact failing syscall; it establishes that
the real graph writer cannot complete with this reader present. A preview
must not induce that failure or force recovery, even if its final epoch check
would discard stale output.

The first mandatory writer gate failed. Do not implement the proposed full
reader, change the existing production writer, or enable the Windows route.
Ordinary `put`/Brain replacement, other journal/delete interleavings, anchor
profile and end-to-end Windows preview are not qualified by this witness.
The remaining design is retained as constraints for any future candidate;
separate writer/recovery compatibility design and review is required before
further implementation. No real user data was accessed or changed.

## Future owner decision (only for a revised candidate)

Stage (1), the test-only sharing witness, has been executed and was negative.
Do not approve this candidate for stage (2). If a future, separately reviewed
writer/reader compatibility design can preserve current publication and
recovery semantics, qualify its sharing, identity/epoch and profile restrictions
against every native test above before any proposed implementation or activation. No deletion,
backup/restore rotation, diagnostics/legacy expiry, migration, saved settings,
provider activation or real-data inspection is authorized. Diagnostic producer
qualification remains unavailable as recorded in the separate evidence.

## Independent design review disposition

Fresh-context source-only review identified the existing ordinary workspace
identity revalidation seam, the difference between graph rename and ordinary
replacement, the lock/volume GUID identity relationship, and pre-data-open
offline/recall checks. The candidate above incorporates these requirements and
requires actually executed native fixtures before any positive claim. Native
behavior was not tested by the reviewer.
