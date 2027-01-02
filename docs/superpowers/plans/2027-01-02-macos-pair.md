---
type: Qualification Plan
title: Qualify macOS storage ownership for one research child
description: Trace ownership across cancellation, identify the evidence needed for a disposable APFS trial and keep restart and launch unavailable.
tags: [orkworks, taskmaster, storage, macos, recovery]
status: draft
workflow_status: proposed
---

# Qualify macOS storage ownership for one research child

A cancelled request must never leave a second worker free to reuse files
whose outcome is unknown. For [#610](https://github.com/Rambolarsen/orkworks/issues/610),
first show who owns each resource after cancellation. Stop wherever the
answer depends on the caller staying alive. Even a proven save cannot
restart a child.

The owner accepted [ADR 0177](../../adr/0177-macos-pair.md) and the
[macOS design](../specs/2027-01-02-macos-pair-design.md) for **qualification
planning only** on 2027-01-02. This plan records a source inspection and
proposes the work below. It grants no implementation, build change, account
or volume creation, native experiment, store migration, activation or launch.

## Source findings

Inspected [the source at #4423](https://github.com/Rambolarsen/orkworks/tree/37af2d016999e7cb5c5488ce2b171a68d940bf83/crates/orkworksd/src).
These observations establish the starting point only.

| Current behavior | Consequence for qualification |
| --- | --- |
| The [reader](../../../crates/orkworksd/src/taskmaster/orchestration/challenge.rs) admits macOS. The [hierarchy opener](../../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs) refuses every profile before inspecting a path. | Keep both decisions intact. Reader eligibility cannot open a store. |
| In the [ordinary worker](../../../crates/orkworksd/src/session_store/worker.rs), dropping an owning `Startup` closes its queue. If the ready receiver disappears, `launch_leased` can skip the worker loop and release the lease. The test `cancelled_startup_after_ready_closes_the_unowned_worker` requires shutdown. | Preserve this behavior for ordinary sessions. For a pair, put ownership above the cancellable reply before the first native effect. A queue close cannot prove that no file was created. |
| [Database configuration](../../../crates/orkworksd/src/session_store.rs) checks DELETE and EXTRA on one connection and creates temporary FTS tables. | Verify effective settings on both schemas and account for temporary allocations and spill paths. The current check proves neither. |
| The [private resolver](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/preparation.rs) checks supplied evidence. Its separate publication step produces the handoff. | Preserve that separation. [Restore tests](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/tests/preparation.rs) supply the latest view. They cannot prove how an owner retained it. |

Reuse the [original owner states](../specs/2026-11-06-original-pair-owner-design.md#state-cancellation-and-exact-initialization)
only for lifetime rules. That earlier initializer describes format 6 and
13 workspace ledgers. The [one-file profile](../specs/2027-01-02-one-file-storage-design.md#from-review-to-the-original-attempt)
requires linked ordinary schema 2, hierarchy format 8 and 14 workspace
ledgers. Reject a fixture that imports the old catalog. Preserve current
ordinary stores, format 7, the Windows candidate and unpaired startup.

## 1. Trace ownership before writing native code

Deliver a source map beside the [existing storage evidence](../../validation/hierarchy-writer-storage-qualification.md#storage-and-crash-evidence-packet).
For every operation record the responsible owner, precondition, first
possible effect, retained resources, evidence of completion and disposition
after interruption. Separate observed source from proposed behavior.
An unmapped effect blocks the next gate.

- [ ] Trace the workspace lease and unique position through reservation,
  worker creation, readiness, publication, queue close, cancellation and
  retirement. Cover loss of the receiver both before send and after send
  but before the caller takes ownership. Trace ordinary Stop independently.
- [ ] Map each SQLite file role and operation to the proposed owner using
  the [lab requirements](../specs/2027-01-02-macos-pair-design.md#what-the-lab-must-prove).
  Include both databases, journals, super-journal, names, locks, descriptor
  copies, close, directory sync and cleanup. Require a way to exclude a
  competing rename through the operation itself. A prior identity check
  alone fails review.
- [ ] Map [early dispatch](../../../crates/orkworksd/src/main.rs), every
  SQLite consumer and the [pinned dependencies](../../../crates/orkworksd/Cargo.lock)
  to [startup custody](../../adr/0119-pair-build-startup-custody.md) and
  gate 1 of the [resource plan](2026-11-24-pair-resource-assurance-qualification.md).
  Cover allocator installation, cache sharing, file growth, temporary SQL
  and failure after partial initialization. Pin the intended artifact and
  identify which claims still require a build. A lockfile cannot prove
  effective compiler flags.

Pass source review only when each path has a specified owner and refusal
before an uncontrolled effect. List the remaining native hypotheses for
a macOS storage reviewer. If exclusion, startup ordering or bounded
allocation lacks a credible mechanism, revise the design before proceeding.

## 2. Check cancellation with synthetic inputs

**Proposed first implementation after source review and scoped approval.**
Keep the model private to tests near the ordinary worker and existing
preparation fixtures. Use a deterministic pause at each boundary. No SQL,
filesystem calls, runtime hooks, launch grant or simulated success switch.
Verify decisions from independently supplied operation history and observe
resource retention separately from the reply.

| Given a cancelled caller | Required observation |
| --- | --- |
| Before creation, with positive proof of no effects | Release the position only after the worker exits. |
| After a first file exists, with complete logical rollback | Keep the original core, position, handles, lease and charges in StoppedOccupied. Refuse a second reservation. |
| During binding, commit or publication, with uncertain outcome | Keep the original owner and charges fenced. A timeout, dropped reply or second lookup cannot free them. |
| After a proven save but before handoff | Preserve the original result once. Reject a recovered start. Stop and input stay responsive throughout. |

Run the new cases with the unchanged ordinary cancellation tests,
[admission tests](../../../crates/orkworksd/src/taskmaster/hierarchy_storage/admission_tests.rs)
and [one-file checks](2027-01-02-one-file-storage.md).
Require each filter to select tests. Verify that substituting ordinary
shutdown after creation makes the new retention case fail. Run
`bash scripts/verify-repo.sh` before handoff. A passing model supplies no
native evidence.

## 3. Decide whether to authorize a disposable trial

Before any native work, present the owner with the reviewed source map,
model results, exact macOS arm64 build and local APFS configuration,
physical layout and parity review, provisioning authority, bounded fault
list, inspection method and stop conditions. Require an explicit decision
on that package. Do not use a personal workspace or an existing volume.

If separately authorized, collect a [bounded evidence packet](../../validation/hierarchy-writer-storage-qualification.md#storage-and-crash-evidence-packet)
for each [acceptance case](../specs/2027-01-02-macos-pair-design.md#acceptance-cases-for-a-future-fixture).
Record exact commands, build, fault point, expected and observed outcomes
and remaining limitations. Exclude raw records, answers, prompts, credentials,
private paths and native identifiers.

1. Prove one fresh reservation, fixed file roles and continuous exclusion
   across each lock transition, competing name change and close. Stop at
   the first unexpected writer, released lock or substituted file.
2. Exercise the [accounting limits](../specs/2027-01-02-one-file-storage-design.md#accounting-and-limits)
   at capacity and one unit over. Cover queue pressure, failed sync and
   exhausted disk. Verify refusal before excess work, retained uncertain
   charges and no effect on unpaired consumers.
3. Cut the worker before and after each journal, sync, commit, publication
   and reply boundary. Compare isolated copies to the supervisor's complete
   old and new expectations. A mixed state fails. After acknowledged
   settlement only the exact settled state passes. An unacknowledged whole
   state may pass atomicity while its disposition remains unknown.
4. Replay the [deletion and restore table](../specs/2027-01-02-macos-pair-design.md#what-can-the-operator-learn)
   with stale ordinary, hierarchy and joint copies. Lose the observer too.
   Require unavailable after process loss in every case. Never recreate a
   peer, repair, refund or retry. Report power loss as untested unless
   separately authorized and observed.

## Plan review

The least certain assumption is uninterrupted control of names and locks
during teardown. The principal blind spot is treating the ordinary
worker's correct cancellation behavior as proof for a worker that must
retain a failed pair. The first two gates isolate that difference before
any experiment. A surviving test supervisor still cannot establish durable
product restart authority.

| Dimension for the proposed native trial | Rating and reason |
| --- | --- |
| Dependencies | 5/5. Workspace, ordinary worker, shared SQLite startup and macOS ownership must agree. |
| Blast radius | 5/5. Allocator and cache choices can affect every SQLite consumer in the process. |
| State changes | 3/5. The experiment would create persistent disposable files without migrating existing data. |
| Reversibility | Unknown. No approved retirement procedure exists for an uncertain native outcome. |
| Uncertainty | 5/5. No native evidence establishes namespace exclusion, descriptor lifetime or durability. |

**Total incomplete. Investigate.** The next deliverable is the source map
in step 1. Steps 2 and 3 remain gated. Reverting these documents changes
no store. Any future failed trial must preserve the original evidence and
remain unavailable pending a separate disposition. Neither a passing trial
nor this plan enables production recovery or live orchestration.
