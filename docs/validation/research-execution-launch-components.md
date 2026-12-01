---
type: Validation Evidence
title: Offline research execution-launch-chain components
description: Accepted execution-launch-chain source examples bridging approved execution proposals and volatile PlanExecutionGrant to running execution children, with proof-owned ordinary attachment, interruption precedence, and zero-collection checks; supplied authority and native facts stay unqualified.
tags: [orkworks, research, execution, launch, preparation, qualification]
status: draft
workflow_status: execution-launch-components-only
---

# Offline research execution-launch-chain components

Tracking: [#1689](https://github.com/Rambolarsen/orkworks/issues/1689),
[#1089](https://github.com/Rambolarsen/orkworks/issues/1089), initiative #738.
Inspection base: `ca5d86e0` (origin/main), including the merged
[execution launch chain design](../superpowers/specs/2026-11-29-research-execution-launch-chain-design.md)
([#2340](https://github.com/Rambolarsen/orkworks/pull/2340)) and its canonical
[scoped owner acceptance](../superpowers/specs/2026-11-29-research-execution-launch-chain-design.md#scoped-owner-acceptance--2026-11-29)
([#2344](https://github.com/Rambolarsen/orkworks/pull/2344)).

The owner accepted all five execution-launch-chain choices for written
execution-launch-chain work only on 2026-11-29. These are separate decoded
examples and supplied-fact oracles, not a legal event history, complete store,
publisher, credential validator, or runtime implementation. Gate 2 remains
**Investigate**.

## Artifacts and source boundary

- [Independent Python generator](https://github.com/Rambolarsen/orkworks/blob/main/docs/validation/generate-research-execution-launch.py)
  reads the unchanged `research-prefix-components.json` and
  `research-execution-components.json` packets (pinning both SHA-256 hashes);
  it never calls JavaScript.
- [JSON oracle](research-execution-launch-components.json) retains the full
  seven-phase decoded trace from exact execution approval (`executing`,
  `runVersion 52`, `planVersion 2`, plus same-plan reapproval from
  `awaiting_resume_approval`) through Phase 1 execution reservation
  (`ResearchExecutionReservationSourceV1`, `runVersion 53`, `taskVersion 2`,
  frozen `assignmentTaskVersion = 2`, zero `research_collections` /
  `research_expectations` writes), Phase 2a/2b plan-owned worktree allocation
  (`ResearchAllocationSourceV1`, `orkworks.worktree-binding.v1`, sorted
  `observedDirectories`), Phase 3 paired attachment and preparation authorization
  (`ResearchAttachmentSourceV1`, `ResearchExecutionAssignmentSourceV1`,
  `ResearchOriginalPreparationAuthorizationV1` with nested `ObjectRef`
  `producerSource` and `authority.kind = "original-parent-research-execution-source"`,
  internal `commandKind = "research-execution-source-attach"`, byte-identical
  ordinary schema-2 `orkworksHierarchyPreparation`, five zero assignment
  ledgers), Phase 4a/4b spawn intent and running-bridge outcome
  (`ResearchRuntimeAttachmentV1`, startup delivery without
  `ORKWORKS RETAINED RESEARCH INPUT v1`), ordinary child end/resume,
  interruption/terminal/pause precedence cases, Format 7 catalog alignment
  (`63 → 65`), and row byte measurements.
- [JavaScript checker](research-execution-launch-components.mjs) independently
  validates every key, body, digest domain, frozen identity, nested `ObjectRef`,
  wrapper/joint-job width cap, pool attribution (`research_preparation_authorizations`
  in `child-source-retained-bytes`), and supplied-fact oracle helper.
- [Tests](research-execution-launch-components.test.mjs) regenerate exact
  UTF-8/LF JSON bytes, check validator non-mutation, exercise 134 semantic
  mutation denials, enforce the 1 MiB ordinary joint-job and 4 KiB runtime
  caps, and verify the supplied-fact reservation, allocation, precedence,
  ordinary-end, and resume-classification oracles.
  Spawn and UI resume checks require the full session runtime reference to match
  the attachment row key and digest. Ordinary preparation must match the frozen
  assignment and attachment, and the initial runtime key and body must both
  match the reserved spawn generation. The assignment, preparation intent,
  and runtime attachment records resolve their exact retained sources even
  when the changed records and dependent digests are internally consistent.
  Each session record carries the same prepared child identity through end
  and resume. New reservation inputs match the approved versions and retained
  configuration. Retry validates the stored parameters before live version
  checks. Control snapshots match the retained task, plan, run and child.
  Directory observations match the allocation, and preparation carries one
  zero-balance row for each required assignment resource.
  Initial approval and same-plan reapproval produce an executing run with
  all gates clear. Allocation and spawn intents require the same conditions.
  Nonterminal interruptions retain the exact task blocker, and the allocated
  root and repository binding match the approved group path and retained repository. The preparation permit, workspace, and
  storage epoch agree with their corresponding retained records. Preparation
  checks its captured run gates, and each retained source uses its exact
  metadata family. Ordinary preparation uses linkage version 1. The
  reapproval prestate preserves the retained run, execution plan, and input
  before advancing the run version once.

## What the packet establishes

- **Positive `executing` run state:** exact execution plan approval (and exact
  same-plan reapproval from `awaiting_resume_approval` while unreserved)
  transitions `ResearchRunControlV1.state` to `executing`, clears
  `pauseReason`/`resumeTarget`, activates the plan, and updates
  `plan.latestApproval`, while preserving prior offline packets byte-identical.
- **Dedicated execution reservation and assignment codecs (`63 → 65`):**
  `ResearchExecutionReservationSourceV1` (`orkworks.research-execution-source-reservation.v1`
  + LF) and `ResearchExecutionAssignmentSourceV1`
  (`orkworks.research-execution-assignment-source.v1` + LF) bind
  `researchBinding` instead of `ResearchScopeRef`; `research_allocations`,
  `research_attachments`, and the control/runtime families are reused
  byte-unchanged.
- **Proof-owned ordinary schema-2 dispatch:** `ResearchOriginalPreparationIntentV1`
  uses `authority.kind = "original-parent-research-execution-source"` and
  nested `producerSource = {key:{kind:"research-execution-assignment-source",identity:P},digest}`
  inside `research_preparation_authorizations / P` (charged to
  `child-source-retained-bytes` under the 1 MiB ordinary joint-job ceiling),
  while internal `commandKind = "research-execution-source-attach"` (`claim: null`)
  keeps ordinary schema-2 `orkworksHierarchyPreparation` byte-identical.
- **Launch invariants, zero-collection rule, and precedence:** idempotent
  reservation retry returns the original `ResearchExecutionReservationSourceV1`
  read-only even after live `taskVersion`/`runVersion` advance; run-wide
  capacity counts live completed research children; stale `researchBinding`
  and cross-plan worktree reuse deny; execution tasks create zero
  `research_expectations` rows and receive no `ResearchReportCapability`;
  interruption commits preserve absorbing `cancelled` and concurrent `paused`
  states; ordinary child end releases capacity only from `running` (holding
  capacity while `interrupted`); and ordinary UI resume preserves frozen
  `spawnRuntime` without restoring a revoked grant.

## Supplied and unqualified facts

Current Main/parent authority, epoch, owner, lease, health, rate, and shown
context; volatile `PlanExecutionGrant` and execution-child result reporting
credentials (represented as label assertions only, never serialized); `#741`
execution role/profile capability qualification; native worktree allocation
and PTY spawn; paired H/G commit cutoffs; complete source/consumer/index
membership; original proofs; resource ledgers; and actual sidecar/OS effects.
Matching digests and repeated source bytes establish none of those facts.
CommitRef `changeDigest` values hash explicitly unqualified documentation
labels. No wire decoder, executable command tag registry, database, migration,
native/model probe, adapter, or product code is supplied.

## Verification and measurements

Node `node --test` runs this packet's 139 regressions alongside all prior
documentation validation packets through `pnpm --dir docs docs:check` and
`pnpm --dir docs docs:build`. Generator-derived measurements record exact
canonical key plus committed-value projections (excluding outer `lastCommit`)
and full wrapper sizes, including the 1 MiB ordinary joint-job check; they are
finite documentation bounds, not live storage charges or transaction witnesses.
