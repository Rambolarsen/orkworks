---
type: Design Proposal
title: Keeping forgotten sessions out of recovery
description: Proposed independent erasure records, workspace admission checks and recovery tests for whole-session Forget.
tags: [orkworks, privacy, storage, recovery]
status: draft
workflow_status: proposed
---

# Keeping forgotten sessions out of recovery

Proposed for [#2173](https://github.com/Rambolarsen/orkworks/issues/2173)
under the [retention requirements](../../../specs/gdpr-readiness.md).
This proposal changes no runtime behavior. It needs owner review before
implementation. It covers explicit whole-session Forget only.

## What must survive a restore

In the [JSON drill](../../../privacy/erasure-recovery.md), restoring two
observations regenerated a recommendation. Replay was readable by ID without
a session. Putting all four files back made a forgotten session readable
again. Even a perfectly consistent backup can predate Forget.

Keep a small record of each erasure outside the workspace and outside every
supported restore, reset and import operation. During a supported recovery,
**reject the whole candidate** if it predates an erasure in its scope or
contains erased data. This gives up some recoverable history, including
unrelated changes in an older backup. Show that consequence before Forget.
Allow a later, verified clean backup. Never selectively rewrite a sealed set,
delete the backup or silently pick a different restore point.

A tombstone inside the backup rolls back with it. A separate counter alone
cannot identify an old observation copied into a newer workspace. Use both
a current checkpoint and exact records. A remote service would change the
local-first trust and processing boundary and is outside this proposal.

## Identity and custody

- Bind a protected local ledger to one installation profile and OS account.
  Give each workspace a stable lineage independent of path, and each session
  an immutable creation identity. Carry those identities through authorized
  moves, migration and recovery. A reused path, session label, timestamp or
  session ID alone cannot establish identity.
- Store a version, opaque workspace lineage, monotonic per-lineage sequence,
  random operation ID, phase and keyed match tokens for the session ID and
  its exact creation identity. Bind tokens to their lineage and purpose.
  The ID token flags possible legacy collisions. Only an authenticated exact
  binding distinguishes a new generation. Never infer ownership from a parent
  directory or attach orphan bytes to a newer session with the same ID.
- Require each participating store to bind payloads and references to the
  exact generation with integrity evidence, including shared records and
  staging. A current session beside old ID-only replay is ambiguous. Block
  access to the affected workspace until resolved. A supported writer must
  reject unbound input before attaching a fresh identity. Current JSON files
  do not prove those bindings.
- Keep keys and the latest authenticated checkpoint outside the replacement
  set. Serialize ledger updates across processes. Bind the checkpoint to
  the profile, lineage, sequence and lineage-specific ledger digest. Verify continuity,
  uniqueness and integrity before use. A valid signature on an old ledger
  does not prove freshness. Missing, stale, forked or inaccessible evidence
  blocks admission. Never bootstrap an empty ledger from a restored profile.
- Treat even opaque tokens as sensitive. Restrict access to the owning
  account. Exclude content, raw IDs, paths, requester details and timestamps
  from receipts. Keep tokens out of telemetry, support bundles and ordinary
  logs. Before activation, document this processing in the register and
  notice, approve key custody, capacity, retention and retirement. No timed
  purge while old material can be admitted. Retire a record only with proof
  that every corresponding input is permanently ineligible, including loose
  files. If that cannot be bounded, keep activation blocked.

Enrollment needs a trusted way to distinguish a new profile from lost
authority. Existing data needs a separate inventory, preview and approved
migration. No inferred historical receipts. Pre-enrollment copies and foreign
profiles lack proof and cannot enter the enrolled lineage. Key loss, a device
move or a reset requires separately qualified continuity or isolation.
An OS rollback replacing both the profile and all independent evidence is
undetectable locally. Keep such copies offline for operator review as in the
[request procedure](../../user/privacy-requests.md). Older binaries and direct
filesystem access remain outside this guarantee.

## Forget and restart

Use one exclusive maintenance boundary shared with workspace open, backup,
restore, migration and every writer. Acquire owners in a documented order,
drain in-flight work and invalidate cached readers, delayed publications and
native jobs. Recheck the exact closed generation, authorization, protection
and complete owner inventory under that boundary. Refuse active, finalizing,
changed, pinned or uncertain targets before committing. A preview or a
failed preflight creates no erasure decision.

| Durable state | Required behavior after crash or retry |
| --- | --- |
| No decision | No destructive effect allowed. Recheck eligibility and obtain a fresh decision. |
| Preparing | Persist the operation and proposed next checkpoint before advancing the independent anchor. Block ordinary open while unresolved. If the anchor provably never advanced, discard only the preparation. Ambiguous writes require recovery. |
| Committed, cleanup pending | Anchor advancement commits the exact decision. Suppress access before any removal. Resume the same operation from its bound cleanup inventory. No cancellation, second target or success claim. |
| Verified complete | After durable owner acknowledgments, verify physical absence and derived references in an isolated reopen. Publish completion through the same checkpoint protocol. Keep suppression effective across retries and restarts. |

Keep the recovery job and owner inventory outside the replacement set
until settlement. Link any store-local deletion job to that operation. Bind its digest and operation to the preparation. Never rebuild
missing work from paths alone. Reserve capacity for completion before commit.
On restart reconcile the prepared successor with the anchor before opening
any store. An anchored successor must be finalized even if publication was
interrupted. An unverifiable predecessor, missing job or failed durability
check leaves a visible recovery hold. Retry only after revalidating exact
ownership. A hold blocks ordinary reads and writers but allows restricted
status and recovery. Surface pending cleanup separately from verified local
removal. Neither outcome promises removal of customer backups.

Reuse the [session storage contract](../../../specs/session-storage.md)
and its [identity-bound deletion jobs](2026-11-01-sqlite-session-storage-design.md).
A SQL commit alone cannot settle external files. Include metadata, organization,
events, terminal replay, owned images, observations, recommendation graphs,
staging, caches and late outputs. Recompute shared derivatives from verified
surviving inputs only where their owner supports it. Hold unresolved mixed
evidence for review. Preserve independent reports, protected history and
unrelated sessions. Keep [replay-only expiry](2026-11-30-terminal-replay-retention-design.md)
and [Brain report expiry](2026-12-11-brain-report-expiry-recovery-design.md)
under their own rules. Neither grants permission to restore a forgotten session.

## Recovery admission

1. Before normal open, repair, evaluation or direct reads, verify current
   authority and reconcile pending work. Check all owner inventories against
   the ledger in an inert context. Keep the guard through publication. Check
   exact identity and integrity again at use, including direct replay reads
   and async results. Unknown ownership or a changed checkpoint stops use.
2. At the [complete backup boundary](2026-11-07-session-backup-restore-contract.md),
   drain decisions and cleanup before capture. Bind the current erasure
   checkpoint for every included lineage into the sealed manifest. Never
   export the authority or keys as part of that bundle.
3. Under the same exclusion, require an exact checkpoint match for every
   affected lineage, including any displaced destination. Reject missing,
   older, future or conflicting evidence. Independently scan the complete
   candidate for erased generations, dangling payloads and derived links.
   A matching checkpoint alone is insufficient. Preserve the destination
   and reject before replacement on any discrepancy. No user override.
4. Revalidate at replacement and before releasing the existing restore
   fence. Verify installed bytes, referenced owners and authority again.
   A crash or mismatch keeps the fence and both sets isolated. Apply the
   same checks to fallback copies, import, downgrade and retries. Never
   resume a preserved copy as a live workspace without admission.

## Evidence required before activation

Start with an in-memory model using synthetic identities and inert manifests.
No real profiles, durable format, production hooks or deletion. Require the
following outcomes before proposing platform storage or a migration.

| Exercise | Expected result |
| --- | --- |
| Clean backup after Forget, unrelated workspace with the same session ID | Clean recovery succeeds and unrelated data stays unchanged. |
| Earlier sealed set, partial rollback of any single owner, all four drill files, mixed graph | Hold before exposure, including direct replay, evaluation, cached responses and a second restart. |
| Reused ID, moved workspace, wrong account, missing generation | Only a proven distinct session in its authorized scope survives. Unbound bytes stay inaccessible. |
| Concurrent Forget, backup, restore, open, finalization and delayed writer | One consistent ordering. No stale output, crossed scope or destructive effect before commitment. |
| Crash at every prepare, anchor, cleanup, completion and restore boundary | Retry converges on the same decision or stays visibly blocked. No duplicate deletion or false success. |
| Missing key, old valid ledger, fork, full disk, incomplete inventory, unsupported version | Preserve evidence, block admission and never create replacement authority. |

Before runtime work, record an approved ADR and implementation plan covering
the physical anchor, lock order, durable writes, key lifecycle, enrollment,
capacity limits and recovery UX. Require independent design review, owner
approval and platform-specific fault tests. Repeat the drill against actual
JSON and SQL owners and packaged fresh installs and upgrades before making
any release claim. Keep activation off wherever continuity cannot be proven.
