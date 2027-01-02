---
type: Design
title: Prepare one ordinary research child and recover its assignment
description: How OrkWorks can tell whether the original child and assignment were saved together without repeating a launch or revealing the challenge.
tags: [orkworks, taskmaster, research, approval, recovery]
status: stable
workflow_status: accepted
---

# Prepare one ordinary research child and recover its assignment

For [#610](https://github.com/Rambolarsen/orkworks/issues/610), a lost
reply must leave the operator able to distinguish a saved assignment, a
proven rollback and an unresolved attempt. None of those findings can
start a child. [ADR 0174](../../adr/0174-one-file-preparation.md) defines
this rule for the first [ordinary-child orchestration](../../../specs/taskmaster.md#proposed-ordinary-child-orchestration-extension)
milestone, one Codex research round trip.
On 2027-01-02 the owner approved this design and the private Rust checks
in [#4398](https://github.com/Rambolarsen/orkworks/issues/4398). Live admission remains closed.

The [January 2 exchange](../plans/2026-12-21-codex-research-runner.md#native-transport-passed-on-2027-01-02)
proved scripted delivery and shutdown. The runner supplied both peers.
It did not exercise ordinary creation, the storage owner or a trusted
desktop approval.

## Keep the answer out of startup

A fixture owner prepares a clean disposable base **before proposal**.
Generate 16 fresh random bytes for each run.
Use [the fixed challenge](2026-12-27-research-challenge-design.md#before-a-live-read)
with one question, one task, one group, one attempt and run and plan caps
of one. Check the full Git revision and object format, the tracked regular
blob at `challenge.txt`, and exactly 32 lowercase hexadecimal digits plus LF.
Bind the SHA-256 of all 33 bytes. A Git object ID alone cannot substitute
for that digest.

The parent proposes the exact immutable revision. Electron main shows and
binds the [run and plan fields](../../../specs/taskmaster.md#run-and-plan-authority),
the question and reference, file path, revision, length and digest, worktree
group, destination and branch, prompts, ordered instructions and skills,
pinned executable, provider, model, effective permissions, qualification
evidence and residual ordinary-user access. Check that the question and
the requested evidence refer to this file and range `bytes:0-33`.

The one-file configuration permits context, a single argument-free
`challenge_read`, report submission and receipt lookup. The host owns the
path. Deny extra tools, shell, edits, other reads, external access and
delegation. Before approval and again before use, derive the complete
ordered startup for each role, including automatic inputs and framing.
Apply the existing child limit of 256 KiB to each role's complete startup.
Keep file contents and the answer out of both prompts, instructions,
initial context and scripted responses before the read.
Unknown automatic input or an unverified
tool mapping blocks admission. A text search alone cannot establish which
inputs a harness received.

Only Electron main can confirm the exact displayed bytes and current review
context. The sidecar checks the current run, original parent generation,
input and assessment, plan version and owner before persisting the approval.
It keeps the launch grant volatile and separate from parent planning.
An old approval receipt cannot recreate that grant. A changed binding
requires fresh review before any plan-owned mutation.

## Bind one original attempt

Use the selected workspace's ordinary session owner and lease. Do not take
a path, generation or proof from the child. At every admission, allocation,
mutation and spawn boundary, revalidate the current owner, lease, workspace,
repository family, source worktree, base, cleanliness, approved destination,
configuration and grant. Before creation require an unused destination.
After creation require exactly the allocator's original identity. Matching
contents or a later worktree report cannot establish ownership.

1. **Reserve.** Count outstanding reservations and nonterminal children
   across all plans. Refuse if any slot is occupied. Atomically check the
   count, reserve one child ID and freeze the assignment at the reservation
   task version. Only one concurrent request can win. Keep later live task
   versions separate.
2. **Allocate.** Commit the exact branch and directory intent before Git
   mutation. Record the original outcome and hold the allocated directory.
   A collision, a missing result or an unrecognized worktree stops admission.
   Never search for a likely match, adopt it, delete it or try again.
3. **Prepare.** Save the original ordinary creating record and the assignment
   together as described below. Only a proven commit followed by successful
   publication lets the still-current original caller continue. The attached
   child replaces the pending reservation in the count. It consumes the
   same slot.
4. **Start once.** Recheck the original admission and exact configuration.
   Bind a fresh launch generation to that child. Pin the allocated directory
   and the fixed file by handle, verify identity and bytes, and persist
   spawn intent before invoking the harness. Consume the right to start once
   under the current launch owner. An ambiguous start cannot be repeated.

The [ordinary bridge](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/session_application/research_bridge.rs)
currently verifies a retained assignment and a disposable receiver. A future
one-file path must stage the ordinary creation inside the joint write.
Calling ordinary creation first and later passing a proof to
`bind_research` would leave a gap. Keep generic session creation unchanged.

## What the storage owner must prove

Use the [paired worker and transaction](2026-11-05-joint-child-preparation-design.md#exact-original-preparation-command).
Capture both database epochs, the hierarchy predecessor H, the ordinary
history generation G and the complete read set from one coherent view.
G tracks ordinary changes and conveys no authority. Capture
absence too, including retained history, aliases, lineage indexes and
tombstones. For this first attempt the original allocation must exist,
with no previous attachment, session, runtime, interruption or outstanding
uncertainty for that attempt.

| Evidence | What must agree |
| --- | --- |
| Original approval and source | Distinct one-file profile, exact review and approval, run, original parent and generation, plan digest and revision, input, configuration, question, file description and approved startup digests |
| Frozen assignment | Workspace and epochs, exact repository and worktrees, task and frozen version, group, reservation, allocation and original child identity |
| Preparation decision | One consumed permit, original source identity, child ID and exact creation identity, proposed attachment, H and G, original run, plan, task and allocated launch controls |
| Committed outcome C | One successor of H, one advance of G, the ordinary lineage and the complete original hierarchy effects for that assignment |

Build the candidate, validate all limits and derive the complete expected
changes before entering the short revocation decision. The sole worker
compares and consumes the exact candidate once under current authority.
Keep the shared preparation permit sequence, including consumption on
rollback. Hold no lifecycle or input guard over SQL, hashing, waiting or
disk sync. Stop must remain available.

**Revocation first** denies the permit and the write. **Permit first**
allows only the already-authorized joint save to settle after volatile
closure. Revalidate H, G, both epochs, all reads, ownership, health,
membership and quotas inside the transaction. A competing durable change
or lost lease cannot be overridden. Never refresh the candidate in place.
An error without proof of rollback leaves an unknown outcome.

Commit these effects together under the [preparation limits and accounting](2026-11-13-research-preparation-authorization-design.md#commitment-accounting-and-retained-membership-boundary).

- The ordinary owner inserts the normalized creating session, initial
  projections, immutable lineage member and index at the original creation
  identity. Advance the ordinary history generation once.
- The hierarchy owner records the one-file source, authorization, attachment,
  prepared session with no runtime, controls, the initial summary or its
  never-initialized marker, all five assignment balances at zero, resulting
  charges, indexes and direct proofs. Preserve existing run and workspace
  balances. Create no read debit, report, result or live grant.
  Retain the frozen assignment version through the live control advances.
- Derive the complete change set from the original request and independent
  reads. Compare exact keys and before and after commitments. Reject extra,
  duplicate or missing effects. Bind both projections to the same original
  commit C. Attach outer commit links only after hashing. The proof cannot
  attest to itself.

Publish coherent references and invalidate affected snapshots before
releasing the worker position. Only the original caller can receive the
one-use handoff for that attempt from the worker after publication. Bind
it to C, both epochs and the still-current admission. No history reader
can produce it. A creating row can become visible in ordinary history
before publication. It cannot prove a launch, supply a session handle or
open a tool channel.

## What can run after preparation

Only the uninterrupted owner may continue. Verify the handoff to the
intended startup receiver separately from the actual runtime start.
The [test-only receiver](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/session_application/research_bridge/delivery.rs)
measures a buffer inside the sidecar. Its reply cannot attest to Codex.
Require an independent observation of actual delivery to that same
generation before substantive work. If receiving the instructions needs
a running process, persist intent first and keep the turn and tools closed
until verified. Reject a timeout, late reply or mismatch and reconcile any
process already started.

Require both a proven running attachment and fresh read authority before
returning the digits once. Recheck the held directory, file and bytes at
read and first submission. A replacement with identical contents fails.
Keep [first report, same-parent result and explicit finish](2026-12-27-research-challenge-design.md#completion-and-failure)
separate. The preparation permit never authorizes them. A result cannot
release a live slot.

## Recovery after interruption

Fence new admissions immediately. End the trial and close its file handles
on failure or loss of authority. Cancellation revokes run authority. Parent
exit or a workspace or sidecar change revokes volatile authority and pauses
the run. Ordinary Stop remains available independently. With uncertain
I/O keep the original worker, position, leases and storage resources until
disposition, with no timeout that releases the slot. Never publish into a
newly selected workspace. After process loss require the qualified owner
to reopen the same existing pair, check both epochs,
lease and health and resolve the original attempt before exposing linked
state. Never initialize a missing peer. Require fresh applicable read
authority before lookup.

| Observation | Operator-visible conclusion and action |
| --- | --- |
| Allocation intent without a proven result | Allocation unresolved. Retain ownership and capacity. Do not create, adopt or remove a worktree. |
| Owner proves rollback and the complete old paired state | No prepared child. Preserve the original reservation and allocation. Never reuse a permit or retry automatically. |
| Complete original C, even after a lost reply or later updates | Prepared. Return the original identity and evidence on authorized lookup. Preserve current controls, charges and ordinary status. Never replay a write or start from history. |
| Unknown disposition, one-sided restore, missing durable proof, duplicate identity, unsupported profile or divergent linkage | Unavailable while unresolved. A timeout, absent row or failed commit call cannot prove rollback. Keep the slot and block further admissions. |
| Spawn intent without proven disposition | Launch interrupted. Reconcile the exact ordinary attempt. A terminal row alone cannot resolve an ambiguous spawn. |
| Started child, then lost authority, original handles or sidecar | End the one-file trial. Preserve the ordinary session for manual management. Never reconstruct the read, restore a grant or launch a replacement. |

A lost reply ends the live attempt even if a lookup proves the save.
Repeated lookups must follow C under its original command and profile,
even after a later header D. Verify retained lineage
and provenance at their original revisions. Preserve D and later deletion
markers. Release capacity only on proven settlement under the
[ordinary recovery rules](2026-11-15-research-recovery-completion-design.md#exact-existing-representations-and-compound-outcome).
No automatic worktree cleanup, refund or restart follows. A later UI
resume needs fresh authority. It cannot restart this trial or restore the
old launch grant.

## Compatibility and open gates

Keep the [retained startup](../../validation/research-startup-components.md#exact-selected-configuration-and-delivery),
approvals and [format 7 registry](2026-11-24-research-physical-profile-design.md#store-format-7-and-the-closed-union-registry)
byte-identical. A future one-file profile needs distinct, versioned source,
configuration, approval, authorization and attachment command identities.
Dispatch by the proven original command, never by trying decoders. Reject
cross-profile substitutions in both directions. Preserve ordinary linkage
semantics. Select no new on-disk encoding, version, profile registration
or migration here. Keep the [production storage opener](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs)
disabled for this profile.

The [offline plan](../plans/2027-01-02-one-file-preparation.md) cannot qualify
actual storage or native behavior. Before production, separately review
the physical catalog and reader, paired atomicity and crash evidence,
actual revocation and launch owners, delivery and tool restrictions, UI
and retention of answer-bearing reports. Keep raw answers, prompts,
credentials and paths out of diagnostics. Require the two fresh approvals
and independent runs in the milestone.
