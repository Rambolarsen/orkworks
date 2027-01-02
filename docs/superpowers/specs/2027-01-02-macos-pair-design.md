---
type: Design
title: Prove macOS ownership and recovery for one research child
description: Define what a single macOS worker must retain and how an independent test can distinguish a lost reply from a stale restore.
tags: [orkworks, macos, taskmaster, storage, recovery]
status: stable
workflow_status: accepted
---

# Prove macOS ownership and recovery for one research child

**Accepted for qualification planning only under [#610](https://github.com/Rambolarsen/orkworks/issues/610).**
[ADR 0177](../../adr/0177-macos-pair.md) selects the candidate for the
[qualification plan](../plans/2027-01-02-macos-pair.md).
The first question is whether one worker can keep the exact files it
created through commit, publication and shutdown. Even a successful test
leaves the production opener closed.

## What can the operator learn?

Suppose preparation commits at hierarchy revision 15 and ordinary
generation 82. Deleting the child advances only the ordinary generation
to 83. Another hierarchy change advances the revision to 16. The original
commit still exists in every image below.

| Observed revision and generation | What the original owner knows | Result |
| --- | --- | --- |
| 16 and 83 | Both are current and all original proofs survive | Report the original preparation at 15 and 82. Preserve the deletion and later hierarchy change. |
| 16 and 82 | The deletion advanced generation to 83 | Unavailable. The ordinary view is stale. |
| 15 and 83 | The hierarchy advanced to 16 | Unavailable. The hierarchy view is stale. |
| 15 and 82 | Both advanced | Unavailable even though the files agree. |
| Any pair after process loss | No qualified independent product record exists | Unavailable, including when the test observer knows the answer. |

A historical result never makes a deleted child visible, starts a terminal
or returns a permit. A positive rollback needs the complete old view,
all original reads and absences, and the owner's proof of rollback of
that exact attempt. A missing child alone proves nothing.

## Bind the original files

Limit the candidate to one pinned macOS arm64 build, one local APFS
volume and one newly reserved disposable workspace. Record the OS build,
volume configuration, toolchain, linked SQLite artifact and compile
settings. Reject unmapped configurations, network and synchronized roots,
foreign mounts and pre-existing or restored pairs. No native test may use
a personal store. Require an independent reservation proving genuine
newness before creation. An empty path, successful exclusive create or
new database UUID cannot supply it.

1. The selected workspace owner takes the exclusive lease and unique
   active-or-retiring position described in [ADR 0111](../../adr/0111-original-pair-native-owner.md).
   Move the single non-cloneable core to the ordinary worker before the
   first native side effect. Keep the reservation, directory descriptors,
   file descriptors, identities, budgets and connection there through
   retirement. Request cancellation cannot release them.
2. Resolve each fixed component relative to its held parent. Require one
   proved directory chain, volume identity, object identity and role per
   file. Reject links, alias collisions, replaced parents, unexpected
   file types and unprovable identity. Keep the ordinary database as
   `main` and attach the hierarchy database on that same connection.
   Associate each SQLite file object with its original open file. Never
   reopen a database by a path provided by a caller.
3. Use the public SQLite VFS interface. Route open, access, lock, read,
   write, truncate, sync, close and deletion through the owner. Keep a
   bounded mapping for the two journals and their super-journal, including
   SQLite's name resolution and existence checks. Reject unknown names,
   unexpected creates, temporary disk spill, shared memory and WAL.
   Show how auxiliary names remain bound through deletion and directory
   sync. Comparing identities before a later path operation leaves a race.
   If the owner cannot exclude substitution across that interval, stop
   qualification before any destructive operation.
4. Demonstrate lock lifetime across descriptor duplication, close,
   cancellation and competing opens. Prove that teardown cannot drop a
   lock still needed by either participant. A held descriptor alone
   cannot establish that its name still refers to it. Where namespace
   exclusion or locking remains unproved, the candidate stays unavailable.

Treat the disposable directory as exclusive to the fixture. Require a
separate demonstration of that assumption under concurrent workspace
access and ordinary maintenance. A cooperative lease alone cannot exclude
an unrelated writer. This proposal makes no claim of protection against
arbitrary same-user processes or privileged changes. If the required
exclusion depends on trusting an uncontrolled writer, reject the target.

## What the lab must prove

**Fresh reservation.** For this experiment only, use a test supervisor
that witnesses provisioning of a new disposable APFS volume from scratch.
Exclude cloned images and reused volumes. Keep one in-memory entry for
its original volume and root, workspace, lease, intended roles, epochs
and worker generation. The supervisor must observe the complete interval
from provisioning to exclusive handoff. The source owner binds these facts
to the [original fresh plan](2026-11-06-original-pair-owner-design.md#native-reservation-and-binding-sequence)
and consumes the entry once before creation. A second request, lost
supervisor or break in observation ends the experiment. Never reconstruct
the entry from a mounted volume or reuse it after a crash.

**Namespace exclusion.** Propose a dedicated lab account with one worker
process as the only writer in the fixture tree. Keep ancestor directories
under separate provisioning control and freeze ancestor changes during
the run. Deny inherited writable handles and other processes under the
worker identity. Serialize all in-process namespace changes through the
one VFS owner, including journal cleanup. Review every other route to the
same files before admitting the fixture. Exercise competing rename, link,
replacement and removal at each boundary from a separate unprivileged
test identity. Require denial before mutation and verify that the original
and unrelated files retain the expected bytes. A successful substitution,
a second writer or an unaccounted maintenance path disqualifies this setup.
A dedicated account is a lab restriction. It cannot establish that an
ordinary desktop session has the same isolation.

**Lock lifetime.** Require the [SQLite rollback locking protocol](https://www.sqlite.org/lockingv3.html)
on each database. Track ownership per file in the worker. Prohibit
independent opens and descriptor copies outside its ledger. Defer any
close that could release an active lock until the final dependent user
has released it. Test each participant independently and with both locked.
Use a separate lock observer on synthetic files to check the following.

| Held state | Required observation |
| --- | --- |
| Shared | A compatible reader succeeds. An exclusive writer cannot enter. |
| Reserved | Readers may enter. A second reservation fails. |
| Pending | Existing readers may finish. New readers cannot enter. |
| Exclusive | No other reader or writer enters until release. |

Repeat each incompatible request across a duplicate descriptor close,
cancellation and partial teardown. Require continuous exclusion through
the intended release and successful reacquisition afterwards. A test-only
duplicate must stay under the ledger. If the implementation cannot defer
its close safely, refuse duplication before it happens. A failed unlock
or an uncertain close leaves the owner fenced.

## Save and publish once

Keep [linked schema 2 and hierarchy format 8](2027-01-02-one-file-storage-design.md#one-new-pair-for-qualification)
reserved for a fresh pair. Require ordinary lifecycle parity and a separate
physical layout review. No migration, adoption, fallback, repair or format 7
change is part of this proposal.

Follow the [existing save sequence](2027-01-02-one-file-storage-design.md#one-commit-through-the-original-worker).
Reserve capacity and record allocation intent before Git mutation. Require
the exact allocation and current approval. Capture both epochs, the ordinary
UUID and generation, hierarchy head, full read set and costs. Consume one
permit under the short revocation decision. Keep all I/O outside its guards.
Recheck the entire candidate inside the transaction. Drift ends the attempt.

Require persistent databases, `journal_mode=DELETE` and `synchronous=EXTRA`
on both. Verify the effective settings. Use SQLite's
[multi-file commit sequence](https://www.sqlite.org/atomiccommit.html)
to place fault points around journal creation, database writes, sync,
super-journal removal and cleanup. Require evidence for file and directory
durability on the selected configuration, including failed syncs. A pragma
value or a successful process-kill test cannot prove power-loss durability.

Serialize every ordinary-only and hierarchy-only write with joint writes.
Track the latest pair, both identities, any in-flight operation and its
settled outcome through snapshot invalidation and coherent publication.
Keep Stop and ordinary input available. If cancellation wins before the
permit, deny the save. If it wins later, settle only the original operation
and suppress stale handoff. Only the uninterrupted original caller can
reach the separate launch decision. A lost reply ends that path.

| Worker observation | Required action |
| --- | --- |
| Lost reply, uninterrupted ownership | Require a fresh authorized read and [verify the original outcome](2027-01-02-one-file-storage-design.md#resolve-the-original-outcome) against the current pair. Return history only. |
| Failed commit, lost lease or uncertain publication | Fence the slot and retain all uncertain charges. Neither a return code nor matching files prove settlement. |
| Initialization failed after creating a file | Keep the original core and position. Even proven logical rollback leaves the position occupied until shutdown. Unknown stays unknown. |
| Process stopped or workspace reopened | Invalidate volatile authority. Do not open the pair, initialize again, recreate a missing peer, retry, refund or launch. |

## Test a restart without granting recovery

A future disposable test supervisor would hold a bounded, independent
record outside the restored files. Keep it in the surviving supervisor's
memory for a single worker-loss experiment. Before allowing each synthetic
operation, record its sequence, fixed attempt reference, both identities
and epochs, previous head and generation, and independently expected
changes. Allow only one outstanding operation. Record positive settlement
and publication separately, including ordinary-only deletion. Loss of the
supervisor, a gap or a missing acknowledgement leaves that interval unknown.
Never derive the expected state from the files being tested.

For a cut during commit, keep the outcome unknown. An independently
approved inspection fixture may compare isolated copies against the two
complete expected states. A mixed state fails the experiment. Either whole
state can satisfy atomicity while the product still returns unavailable.
After acknowledged durable settlement require that exact state, including
all later acknowledged changes. Keep original evidence untouched. A copy
that needs journal recovery requires its own approved inspection procedure.

This observer answers a lab question only. It cannot survive host loss or
prove independent persistence. A future product design must name who keeps
the latest state outside the same restore, how it orders every mutation
and survives interrupted updates, and how it rejects stale or missing
evidence. A side file restored with the databases cannot meet that test.

## Evidence required before native work

- Review a complete map from SQLite callbacks to original descriptors,
  locks, namespace protection, sync and resource charges. Include every
  failure exit. Stop if even one operation relies on an unguarded path.
- Preserve [ADR 0118](../../adr/0118-pair-resource-assurance.md). Require
  4,096-byte hierarchy pages, 1 GiB hierarchy logical high-water, a shared
  2 GiB auxiliary high-water and an 8 MiB pair SQL arena. Charge uncertain
  growth before I/O. No refund on shrink or fallback allocation. Keep
  [all smaller limits](2027-01-02-one-file-storage-design.md#accounting-and-limits).
- Requalify the [startup recipe](../../adr/0119-pair-build-startup-custody.md)
  against the [current bundled SQLite](../../adr/0158-bundled-sqlite-upgrade.md)
  on macOS. Prove early allocator ownership, cache separation and unchanged
  delegation for ordinary, Codex and OpenCode consumers. Reject late or
  conflicting initialization. Keep unpaired startup independent.
- Obtain separate approval for the exact build, physical layout, fresh
  reservation, fault fixture and inspection procedure before running them.

## Acceptance cases for a future fixture

| Given | When | Then |
| --- | --- | --- |
| Held original files | A parent, auxiliary name or peer changes during use | Refuse before touching a substitute and retain uncertain ownership. |
| One accepted save | Stop, lease loss or a dropped reply races publication | At most one save settles. No recovered handoff occurs. |
| One journal boundary | The worker stops before or after that boundary | Compare both stores to independent complete expectations. Refuse ambiguity and any mixed result. |
| A later deletion and hierarchy change | Restore either file or both | Reproduce the table above. A missing observer cannot turn a stale copy into a current pair. |
| A full queue, exhausted arena, failed sync or disk limit | Another operation requests admission | Enforce the original limits, preserve Stop and avoid stale publication. |

Record only bounded, non-sensitive results in the
[storage evidence packet](../../validation/hierarchy-writer-storage-qualification.md#storage-and-crash-evidence-packet).
Exclude prompts, answers, raw records, credentials, native identifiers and
private paths. Report process loss and power loss separately. Passing these
cases would still leave the exact-plan, tool-delivery and live-run gates in
[the activation contract](2027-01-02-one-file-storage-design.md#evidence-before-activation).
