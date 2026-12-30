---
type: Design Proposal
title: First research report transaction and recovery
description: Approved publication and recovery rules for one retained-file report, with production qualification pending.
tags: [orkworks, research, orchestration, storage, recovery]
status: draft
workflow_status: design-approved-qualification-pending
---

# First research report transaction and recovery

**Design approved for [#610](https://github.com/Rambolarsen/orkworks/issues/610).**
On 2026-12-30 the owner approved the design recorded in
[#4268](https://github.com/Rambolarsen/orkworks/pull/4268) and authorized
the [implementation plan](../plans/2026-12-30-first-report-transaction.md)
to be written. Qualification and production activation remain pending.

For one retained-file task and one local collection, make the hierarchy
writer's durable commit the point at which the parent can first rely on a
report. A child can lose its reply even when the parent can read the report.
Both readers must resolve the same original outcome.

The [restart check](../../validation/first-report-producer-contract.md#restart-check-on-2026-12-30)
found separate in-memory and SQLite tests. The production opener still refuses
the profile. This design leaves that refusal in place. It changes no format,
API or authority and grants no migration, fault trial or launch. The
[one-file challenge](2026-12-27-research-challenge-design.md) remains separate.

## One writer and two decisions

Keep the ordinary runtime as the source of launch and exit facts. Give the
hierarchy writer sole ownership of the report transaction. Publishing the
in-memory run first would let a parent act on a report lost in a crash.
Writing a receipt afterward would leave a committed report with no answer
to an exact retry. Instead, keep the candidate private until settlement.

1. **Admit or replay.** Bind a fresh observation and cancellation handle to
   the original waiter's assignment, run, attempt and launch generation.
   Check capability, runtime, epoch, lease, owner, health and child rate
   before lookup. Count duplicates. Apply the
   [request contract](../../validation/first-report-producer-contract.md#exact-first-report-request-and-acceptance-order).
   For the same stream and version, compare the complete canonical request
   with its proven original binding. Changed bytes conflict. An exact match
   returns the original receipt (200) before live version checks, with no
   publication. Incomplete evidence blocks both paths.
2. **Reserve once.** For new version 1, capture the current hierarchy header
   H, prove empty stream history and check the live task version. Derive
   the candidate from the original preparation, current ordinary revision
   and [complete read set](2026-11-12-research-membership-publication-design.md#first-report-read-set-and-original-to-final-effects),
   including absent keys and consumer membership. Revalidate and order that
   exact candidate against observed exit at the waiter. Closure first denies
   it. Reservation first lets only this candidate survive natural exit.
3. **Stage and decide.** In one writer transaction compare H and all captured
   inputs against their original values, stage the changes below and verify
   the resulting effects against the candidate. Revalidate the original
   reads and independent fences. Order one irrevocable decision against both
   Stop and run cancellation under the [accepted cutoff](2026-11-30-first-research-report-cutoff-design.md#accepted-stop-and-cancellation-cutoff).
   An earlier veto requires rollback. A later veto immediately closes retries
   and delivery while this transaction settles. Preserve cancellation in
   either case. Never hold an ordinary lifecycle lock over storage I/O.
4. **Settle before exposing results.** Keep affected reads fenced until the
   writer establishes the outcome. After proven commit invalidate affected
   source and dependent snapshots before allowing current reads. Refresh
   from committed state, preserving later lifecycle changes. Only then send
   bounded notifications. Recheck delivery for both new (201) and replayed
   (200) replies. Suppress stale delivery without undoing a durable commit.

**Blocking dependency.** The single writer can serialize hierarchy changes.
It cannot by itself exclude independent resume, replacement, namespace,
lineage or ordinary bridge drift through durability. Require owner evidence
for each fence through disk commit, including the interval after a SQLite
commit hook returns. A final sample before I/O leaves that interval open.
Refuse the route before staging if the owners cannot guarantee this ordering.

## What commits together

Use the [physical profile](2026-11-24-research-physical-profile-design.md)
and [command proof](2026-11-23-research-command-proof-design.md#original-proof-closure-retries-and-uncertain-disposition).
The writer must account for the entire change from H to its checked
successor C. Reject missing inventories, codecs, ledgers or exceeded limits
before publication.

| Group | Required outcome at C |
| --- | --- |
| Report | One immutable object, the stream's compact head and the original version 1 request and response binding. The receipt identifies C and returns the accepted report head. |
| Research | Advance the run version once. Update selection, expectation, collection, immutable preparation input and current pointer together. Preserve the prior assessment and its origin. |
| Dependents | Include every required summary, proposal, tracking, custody, protection and lookup change. Preserve retained references. Coalesce each affected resource delta once, including run and workspace report charges. |
| Proof | Bind each changed logical key's original and final commitments once. Publish the header and complete proof as separate controls in this transaction. Preserve unchanged rows' own origins. |

The report leaves the ordinary revision, task version, task outcome, slot
and launch grants alone. Parent coordination still requires its own evidence.

## Recovery after an interrupted reply

On ambiguous I/O, fence affected reads and writes and reopen on the same
worker. After process loss, validate the existing store and epoch under
the [startup contract](2026-10-23-hierarchy-transaction-storage-design.md)
before serving reads. Discard volatile reservations, grants and credentials.
Resolve durable evidence independently of child authentication. Recovery
itself never resubmits the command or delivers a child reply.

| Evidence for the original attempt | Writer decision |
| --- | --- |
| The original receipt resolves to C. Its complete proof binds predecessor H and every required effect. Retained references resolve to their own original proofs. | Keep the acceptance. Validate current state separately. A later head D stays current. |
| The owner proves rollback and the complete prior state with no attempted effects. | Discard the candidate. Preserve independent lifecycle changes. A fresh submission requires fresh admission. |
| Disposition is uncertain, the epoch differs, or any required join is missing or contradictory. | Keep the original owner, attempt and conservative capacity fenced for reconciliation. Never infer rollback from a missing receipt, rebuild it from a head or start a replacement. |

**Decisive case for review.** Given a committed first report at C whose reply
was lost, let a later valid change advance the header to D. Reopen twice.
Both reads must verify C directly and preserve D with unchanged charges and
versions. A restarted child has no inherited replay authority. In the
separate live lost-reply case, an authorized exact retry returns the original
bytes even after a correction. Remove a required original proof in an
isolated negative case and both recovery and replay must fail closed.

These are proposed checks. The [qualification prerequisites](2026-11-30-first-research-report-cutoff-design.md#scoped-approval-and-qualification-plan)
still require a supported route, evidence from both owners and separate
review of bounded fault controls before execution.
