---
type: Design
title: Save and recover one-file preparation across two stores
description: Define a fresh linked storage profile, its original commit proof and conservative recovery for one ordinary Codex assignment.
tags: [orkworks, taskmaster, research, storage, recovery]
status: stable
workflow_status: accepted
---

# Save and recover one-file preparation across two stores

This is the storage contract for offline qualification for [#610](https://github.com/Rambolarsen/orkworks/issues/610)
and [ADR 0176](../../adr/0176-one-file-storage.md). It covers the save
**before** one ordinary Codex child could start. The operator needs to know
whether the child and its assignment survived together. Even a proven save
cannot restart an interrupted trial.

The [accepted preparation rules](2027-01-02-one-file-preparation-design.md#what-the-storage-owner-must-prove)
and [ordinary-child milestone](../../../specs/taskmaster.md#proposed-ordinary-child-orchestration-extension)
still apply. The [current decision code](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/taskmaster/orchestration/challenge/preparation.rs)
checks supplied identities and the original commit bytes on lookup. It
cannot open, write or qualify a pair. On 2027-01-02 the owner approved
this design and the [offline Rust plan](../plans/2027-01-02-one-file-storage.md)
under [#4410](https://github.com/Rambolarsen/orkworks/issues/4410).
Physical implementation and live admission remain gated.

## One new pair for qualification

Use one genuinely new disposable workspace. A qualified initializer must
establish exclusive ownership and newness of **both** files together.
Record their identities, ordinary database epoch, hierarchy storage epoch,
workspace binding and activation in the same owner's custody. Missing files
in an existing workspace never establish newness. On reopen, use only the
original existing files. Fence an interrupted initialization for inspection.

| Boundary | Qualification rule |
| --- | --- |
| Ordinary | Use the [reserved linked schema 2](2026-11-05-joint-child-preparation-design.md#original-ordinary-lineage-and-versioned-commitments). Require the complete ordinary record, immutable member, index and existing lifecycle rules. |
| Hierarchy | One header at schema version 8, one command history, one quota ledger. Require the whole format 7 inventory plus the additions below. Only the one-file profile can be admitted in this disposable workspace. |
| Other workspaces | No adoption, upgrade, repair, read-through, downlevel write or fallback to JSON. Leave ordinary schemas 1, 3 and 4, all existing linked formats, retained inputs and digests unchanged. Older readers must reject the new pair before interpreting data. |

These numbers identify different contracts. The ordinary
[schema 4 implementation](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/session_store/org_parity.rs)
already owns transfer fences. The linked layout must separately demonstrate
parity for creation, revisions, search, favorites, history, transfer fences,
deletion and ordinary management before any physical schema is approved.
Relabeling an existing database would bypass those checks.

A second hierarchy file would split reservations and quota ownership.
Adding an optional capture to the [retained format](2026-11-24-research-physical-profile-design.md#store-format-7-and-the-closed-union-registry)
would let one set of approved startup bytes mean two things. Keep that
format closed, including the later [execution source and reservation](2026-11-29-research-execution-launch-chain-design.md#new-catalog-and-discovery-entries)
names. Preserve all required empty families and indexes. A missing family,
foreign registration, mixed command history, unsupported version, mismatched
epoch or unrecognized layout makes the pair unavailable.

## Registration and source ownership

Require one immutable `profile_registrations` row keyed by
`{profile:"one-file-research-v1"}`. Its value contains exactly `profile`,
`families` and `admittedBy`. The last field links to the original initializer
commit. Check that commit's effects directly. A matching name cannot
establish admission. Fix the ordered `families` list by concatenating these
three groups.

1. Under the `one_file_objects` envelope use the six kinds below, in table
   order. The envelope itself contributes no name.
2. Take [metadata entries](2026-11-23-research-catalog-closure-design.md#metadata-families-24)
   1 through 13, then 17 and 24 in that order. Replace only the initial
   `research_` in each family name with `one_file_`. Keep the exact key
   shape and mutability for each. This includes the parent runtime,
   lifecycle selector and preparation authorization. No child runtime is
   present at preparation.
3. Include the shared `report_heads` then `report_receipts`. Both remain
   empty for this run. Use the existing core families, including
   `ordinary_child_lineage`, and resource names without private copies.

| Object kind | Complete logical identity within the kind |
| --- | --- |
| `one-file-descriptor` | `{task,referenceId}` for the sole file |
| `one-file-scope` | `{task}` for the approved read scope |
| `one-file-configuration` | The full configuration reference |
| `one-file-plan` | The full plan reference |
| `one-file-evidence` | `{task,referenceId,contentDigest}` for qualification evidence |
| `one-file-assignment-source` | The complete frozen child assignment P |

Use canonical UTF-8 JSON byte keys and values and unique full-key indexes. The
object key includes its kind. Reconstruct the key from the typed body and
its sources. Reject conflicting bodies, identity aliases, duplicate members
and unknown fields. Check both directions of every index, including hidden
and tombstoned owners. Prove the run's profile at original root admission
and P's profile at original attachment. Dispatch on those proven commands.
Never try a second decoder or accept a caller's profile choice.

The one-file source, configuration, approval, authorization and attachment
use distinct version 1 types. Bind each source digest to its exact kind
using `orkworks.one-file.<kind>.v1`, LF and the canonical body. For
objects, `<kind>` is the full listed name. For approval, authorization and
attachment use `approval`, `authorization` and `attachment` respectively.
Keep existing key, counter and receipt rules. Define and review the full
source codecs and prefix command inventory before any writer can emit them.

## From review to the original attempt

Follow [one-file startup](2027-01-02-one-file-preparation-design.md#keep-the-answer-out-of-startup).
Bind the question, reference, exact tracked regular `challenge.txt`, Git
object format and full base revision, blob identity, `bytes:0-33`, length
33 and SHA-256 over 32 lowercase hexadecimal digits plus LF. Keep the
content out of both roles' startup, descriptor and proof. Bind the two
ordered startup digests independently, including automatic inputs, framing,
prompts, skills and effective tool permissions. Each complete startup must
fit 256 KiB. Require the approved source bytes and qualification evidence
to remain independently verifiable. Unknown delivery inputs deny admission.

Preserve the [initializer outcomes](2026-11-23-research-initializer-manifest-design.md#the-complete-creation-manifest).
Initialization owns registration and the 14 workspace ledgers. Root
admission owns the nine run ledgers. Root preparation owns its five
subject ledgers and summary decision. Each outcome has its own proof.
Verify the original parent generation, controls and exact
[Electron main approval](../../../specs/taskmaster.md#run-and-plan-authority)
against the current assessment, plan, input, configuration, repository,
worktrees, branch, destination and grant before reservation.

Reserve the only slot across all plans and freeze the task version.
Commit allocation intent before mutating Git. Require the original
allocator's successful result separately. Hold its exact directory. With
an ambiguous result retain the reservation and stop. Never search for,
adopt, retry or remove a worktree.

Use the [ordinary child identity](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/taskmaster/child_sources/wire.rs)
P unchanged. It binds `kind:"child"`, workspace, run, plan and revision,
task and frozen version, reservation, parent and child session IDs,
configuration ID and digest. Keep the exact approval, allocation, original
parent runtime, attachment and permit identities alongside P. A later task
version cannot replace its reservation version.

## One commit through the original worker

Use the [paired owner](../../adr/0111-original-pair-native-owner.md), its
exclusive lease and the same verified handles. One active or retiring
worker serializes ordinary and hierarchy changes. The ordinary file is
`main`. Attach the verified hierarchy file on that connection. Require
persistent files, rollback journals, `DELETE` and `EXTRA` on both,
and a qualified VFS. Reject WAL, memory databases, handle substitution
and any path that creates a missing peer. These are prerequisites for the
chosen [attached transaction](https://www.sqlite.org/lang_attach.html).

1. **Read together.** Capture the two epochs, current admission and lease,
   hierarchy head H, ordinary history generation G, complete inputs and
   balances. Include exact keys, ranges, negative reads, aliases, history,
   tombstones and index membership. Require no previous ordinary creation,
   attachment, source, authorization, runtime, interruption or unresolved
   operation for this attempt. Derive all effects and costs independently
   before requesting a permit.
2. **Decide once.** Under the short [revocation decision](../../adr/0107-original-child-preparation-permit.md),
   compare the whole candidate against current authority and consume
   exactly one `{sidecarGeneration,sequence}`. Use the common positive u64
   sequence across profiles. Never reset it on workspace change, reuse it
   on rollback or infer it from storage. No SQL, hashing, allocation, new
   lock acquisition, callback, wait or sync while holding the decision
   guards. Ordinary input and Stop remain available.
3. **Recheck inside the transaction.** Revocation first denies the write.
   A permit first lets only that original save settle after volatile closure.
   Compare H, G, both epochs, activation, lease, health, membership, quotas
   and the entire read set again. Durable cancellation, any drift or lost
   ownership prevents admission. Never refresh the candidate. A failed
   commit call alone leaves the outcome unknown.
4. **Save together.** Stage the effects below. Compare the actual writes
   with the independently derived exact set. Commit once. Keep the worker
   position through coherent publication and snapshot invalidation. Only
   the uninterrupted original caller, still current at publication, can
   hand off to the separate launch decision. A lost reply ends that path.

### What C covers

Follow the [ordinary creation transaction](2026-11-05-joint-child-preparation-design.md#exact-original-preparation-command).
Insert the complete normalized creating record, initial revision, history,
search and projections. Advance G once within 0 through 2⁶³−1. Include
the immutable `orkworksHierarchyPreparation` member and the full assignment
index. Its logical projection is `ordinary_child_lineage[P]` with exactly
`createdAt` and `linkage`. Use the original nonempty creation string up to
2 KiB. The linkage holds `schemaVersion:1`, `assignmentIdentity:P`,
`attachmentId`, `assignmentSourceDigest` and `preparationCommit:C`.
Preserve that identity through ordinary edits and tombstones.

Insert the original assignment source, attachment and
`one_file_preparation_authorizations[P]`. Save the prepared launch and
session with producer revision `"1"` and null runtime. Advance run and live
task versions once, leave the approved plan and frozen P unchanged. For
example, run 7 and task 4 become 8 and 5 while P stays at 2. Resolve the
initial summary as Unassessed or the proven never-initialized case.
Create exactly five assignment balances with zero used and reserved.
Replace the pending reservation in the count without releasing its slot.
Do not create a process, read debit, report, result or grant.

The preparation manifest has a closed set of tables. Each row in this
table names the operation on the committed projections.

| Operation | Required effects |
| --- | --- |
| Insert | One each in `ordinary_child_lineage`, `one_file_objects` (assignment source), `one_file_attachments`, `one_file_preparation_authorizations`, `one_file_session_states` and `summary_state` |
| Replace | The original `one_file_run_controls`, `one_file_task_controls` and `one_file_launch_controls` rows |
| Account | In `quota_usage`, insert the five assignment rows and replace exactly the changed run and workspace counters. Include the three summary deltas only when initialization fits. |

Use the existing [initial summary rule](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/prepared.rs).
Keep the summary marker even if its row and checkpoint are null.
The approved plan, reservation and allocation remain reads.

Use the [four original snapshots](2026-11-13-research-preparation-authorization-design.md#closed-research-intent-and-authorization-body-proposed)
with one-file table names, parent authority kind
`original-parent-one-file-v1` and the new typed attachment and producer
source. Retain the complete run, plan, task and allocated launch wrappers
with their keys and original commit links. Keep the intent's H, epochs,
G, creation identity and frozen P. The authorization value contains
`{body,digest,lastCommit}`. Its body contains exactly `schemaVersion:1`,
`permit`, `intent` and `reads`.

The new `reads` member binds the bounded original observations beyond
those snapshots. Commit the ordinary creation projection **before** adding
the linkage, and the ordered set of original read identities, origins
and value commitments, including expected absences and range membership.
For each present read retain its independently verifiable preimage or
reference to that retained revision. No new C, resulting balances or
authorization digest enters these inputs. Charge all retained copies.
No grant, challenge contents or private display history belongs in this
record. Missing historical evidence makes the proof unavailable. Specify
the closed read encoding and retention bounds before implementing its codec.

### Compute and check the proof

Use canonical UTF-8 JSON with exact field sets, canonical decimal counter
strings, checked successors and the existing SHA-256 digest representation.
For the new format hash each domain, one LF and the canonical value.

| Domain | Value |
| --- | --- |
| `orkworks.hierarchy-storage-row.v8` | `{table,key,body}` for the committed projection |
| `orkworks.hierarchy-storage-change.v8` | `{schemaVersion:8,workspaceId,storageEpoch,commitSequence,predecessor,commandKind,claim,changes}` |

For preparation require `commandKind:"one-file-source-attach-v1"`,
`claim:null`, predecessor H and its immediate positive u64 successor.
C contains exactly `storageEpoch`, `commitSequence` and the manifest's
`changeDigest`. Sort `changes` by table then canonical key bytes. Each
unique `{table,key,beforeDigest,afterDigest}` compares the original and
final projections. Only absence is null. Reject no-ops, duplicates, gaps,
extra keys and unsorted changes. Compare both digests against the complete
independently expected effects. A self-consistent manifest alone proves
neither completeness nor authorization.

For this command omit the outer `lastCommit` on each hierarchy wrapper,
`summary_state.checkpoint.applied` when the checkpoint exists, and
`linkage.preparationCommit` on ordinary lineage. Follow the [existing
exclusion rule](2026-10-24-hierarchy-storage-contract-design.md#commit-commitments-without-a-digest-cycle)
and omit each path entirely. For registration omit only `admittedBy`
in its own initializer. Keep all prior links, including H and every
snapshot origin, inside the hash.
Attach and check the excluded links against their own original commits
after hashing. Retain [direct proofs](2026-11-23-research-command-proof-design.md#original-proof-closure-retries-and-uncertain-disposition)
for each effect, origin, membership and contributor. Check physical index
and projection completeness separately. Never add a second copy of the
ordinary record to the hierarchy or infer physical coverage from C.

## Resolve the original outcome

Fence admissions immediately on lost authority, uncertain I/O or a lost
reply. Close the live trial and its handles. Keep an uncertain worker,
its lease, position, resources and capacity until resolution. A timeout
cannot free them. Cancellation revokes run authority. Parent exit or a
workspace or sidecar change pauses the run. Never publish into a different
workspace. Keep ordinary Stop available independently.

After a crash the qualified owner must first reopen the exact pair, check
health and exclusive custody and let SQLite perform any required
[hot journal recovery](https://www.sqlite.org/lockingv3.html). The later
domain lookup is read-only. Require fresh read authority scoped to the
workspace, run, P and current paired view. Resolve only the original
attempt identified by the approved plan, reservation and allocation.

**Continuity is an independent prerequisite.** The owner must account
for both file identities and epochs and all changes through current
hierarchy head D and ordinary generation G(D), including ordinary-only
writes. With uninterrupted custody it must compare the serialized worker's
known outcomes and published generations. A restart loses that volatile
evidence. Require a separately qualified, independently retained record of
the latest paired state and any in-flight outcome, protected against the
same restore. No such restart authority is established here.

For example, after C the user deletes the child without changing its
immutable lineage. Replacing just the ordinary file with its image at C
could make the child visible again. Even a valid C and two internally
consistent histories cannot distinguish that image from a pair that
never saw the deletion. If continuity cannot be established, return
unavailable. Never synthesize a checkpoint from the files under review.

| Required evidence from the owner and original records | Read-only result |
| --- | --- |
| Positive joint commit at C, current pair proven, original authorization and unique P, all original preimages, direct proofs and current lineage agree | **Prepared at C.** Return the original identity. Preserve D, G(D), later labels, deletion markers, controls, charges and event positions. |
| Positive rollback of this exact attempt, complete original H and G view, every original read and absence intact, no attempted effect on either side | **Rolled back.** Preserve the reservation, allocation and spent permit. Never infer this result from absence. |
| Missing disposition, evidence, authority or continuity, wrong owner, contradictory outcome, partial effects, duplicate ownership or exhausted bounds | **Unavailable.** Keep the slot fenced. Do not repair, replay, refund, regrant or adopt. |

When D follows C, rederive the expected original effects using the proven
command and original sources at H. Compare the retained preimages and
their direct origins, C's exact changes, the current indexes and
the surviving immutable member. Check later changes through D under their
own owners. Do not compare a later live control to its allocated value or
overwrite D. If a required old value cannot be verified, stop. Repeated
lookups create no child, permit, event, read, launch or write.

No result releases capacity by itself. Require [proven settlement](2027-01-02-one-file-preparation-design.md#recovery-after-interruption).
An uncertain spawn requires separate reconciliation. Preserve the ordinary
session for manual management. A new UI authorization cannot restart this trial.

## Accounting and limits

Apply the [existing charges](2026-11-13-research-preparation-authorization-design.md#commitment-accounting-and-retained-membership-boundary).
Charge the full authorization key and committed value, copied reads and
snapshots to the run and workspace child-source pools (8 and 64 MiB).
Charge controls independently. Preserve existing balances, coalesce each
changed ledger once and leave unchanged origins untouched. Count indexes,
proofs and registration. Add no resource or allowance.

- Keep the 32 MiB run aggregate, 2 MiB row ceiling and smaller family
  limits. Bound discovery at 4,096 observations, 16 MiB and 100,000 visits.
  Limit one command to 4,096 changed rows and 16 MiB.
- Charge the [joint job](2026-11-05-joint-child-preparation-design.md#worker-storage-recovery-and-bounds)
  to both queues. Keep eight waiting hierarchy jobs, 32 ordinary mutations,
  eight reads and 32 MiB admitted bytes. The 1 MiB joint limit includes
  referenced inputs. Reject overflow before admission. Never split the save.
- Retain the [physical limits](../../adr/0118-pair-resource-assurance.md)
  and [startup custody](../../adr/0119-pair-build-startup-custody.md).
  Account for the fixed 8 MiB controlled SQL arena without spill, 4 KiB
  pages, the 1 GiB hierarchy high-water limit, separate ordinary main and
  shared 2 GiB journal ceiling including subjournals, super-journal and
  unknown contributions. Shrinking a file does not refund a charge. These limits do not bound
  total OS resources or guarantee that maximum inputs fit together.

## Evidence before activation

There is **no common qualified platform**. The [private file reader](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/taskmaster/orchestration/challenge.rs)
admits macOS and Linux. The [paired VFS candidate](../../adr/0112-pair-native-enforcement.md)
targets Windows on local NTFS. Keep the [resource qualification gate](../plans/2026-11-24-pair-resource-assurance-qualification.md)
and [production opener](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs)
closed. One target must qualify both owners, the physical layout, build,
restart custody and actual approval path. Results cannot transfer across targets.

For SQLite's [multi-file commit protocol](https://www.sqlite.org/atomiccommit.html),
deleting the super-journal marks commit. Individual journals can survive
that point. File presence, absence and process exit are insufficient
oracles. Require separate process-kill and power-loss evidence on the
approved target for every applicable boundary.

| Interrupt or inject a fault | Required observation after qualified recovery |
| --- | --- |
| Before permit, after permit, after either file's writes, during journal creation or sync, before the commit point | Complete old pair if rollback is proven. No permit replay. Unknown disposition stays unavailable. |
| At the commit point, during cleanup, after commit before publication, after publication before reply | Only a proven whole old pair or a whole new pair is admissible. After proven commit retain the child and charges once. No recovered start. |
| Race Stop, cancellation, lease loss, workspace switch, queue saturation, full disk or failed sync | Observe the actual cutoff, preserve ordinary Stop, fence uncertainty and prevent stale publication. |
| Later ordinary deletion or hierarchy update, stale copy of either file or both, missing peer, changed layout, invalid index or orphaned proof | Preserve later authorized state on valid lookup. Refuse unsupported or unprovable pairs. Never initialize on reopen. |

Collect a [storage evidence packet](../../validation/hierarchy-writer-storage-qualification.md#storage-and-crash-evidence-packet)
with the build and target, fault point, independent outcome, epochs,
before and after commitments, limits, publication and restart observations.
Exclude answers, prompts, credentials, private paths and raw records from
diagnostics. Separate approval is still required for native testing,
delivery, tool confinement, answer-bearing reports and the two independent
live runs.
