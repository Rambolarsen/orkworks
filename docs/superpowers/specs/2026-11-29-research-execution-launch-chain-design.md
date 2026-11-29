---
type: Design Proposal
title: Research execution launch chain and preparation ownership
description: Proposed execution-child launch chain bridging approved single-task execution proposals and volatile PlanExecutionGrant to running execution children, with execution reservation/assignment codecs, proof-owned ordinary attachment, and Format 7 catalog alignment.
tags: [orkworks, research, execution, launch, preparation, qualification]
status: draft
workflow_status: proposed-for-scoped-execution-launch-review
---

# Research execution launch chain and preparation ownership

Tracking: [#1689](https://github.com/Rambolarsen/orkworks/issues/1689),
[#1089](https://github.com/Rambolarsen/orkworks/issues/1089), initiative
[#738](https://github.com/Rambolarsen/orkworks/issues/738); consumers
[#610](https://github.com/Rambolarsen/orkworks/issues/610),
[#742](https://github.com/Rambolarsen/orkworks/issues/742),
[#744](https://github.com/Rambolarsen/orkworks/issues/744),
[#746](https://github.com/Rambolarsen/orkworks/issues/746).
Inspection base: `06ea298f72a6902c5c31a788df03e8c877bd7b1e` (origin/main,
including the accepted physical-profile boundary merged in
[#2039](https://github.com/Rambolarsen/orkworks/pull/2039) and the accepted
pair-resource-assurance guarantee change recorded in
[#2037](https://github.com/Rambolarsen/orkworks/pull/2037) /
[ADR 0118](../../adr/0118-pair-resource-assurance.md)).

**Proposed for scoped owner review, for written execution-launch-chain work
only.** Both ends of the research-to-execution path are already closed for
offline components — the
[execution proposal/approval contract](2026-11-19-research-execution-proposal-design.md#scoped-owner-acceptance--2026-11-19)
(which stops after creating an unexercised `PlanExecutionGrant`) and the
[execution terminal completion contract](2026-11-19-research-execution-completion-design.md#scoped-owner-acceptance--2026-11-19)
(whose packet had to supply a synthetic running-child prestate) — and the
accepted [physical-profile boundary](2026-11-24-research-physical-profile-design.md#what-stays-gated)
explicitly leaves the execution launch chain gated. This proposal closes that
written bridge: positive `executing` run state, grant-gated execution
reservation, independent plan-owned worktree allocation, paired ordinary
attachment and preparation authorization, spawn intent and running-bridge
publication, and the resulting catalog, discovery, initializer, command/proof
and Format 7 deltas. Publication or merge records the proposal; it does not
accept the choices below. No offline component packet, executable command tag
registry, Rust/Electron module, database, migration, probe or runtime execution
is supplied. Gate 2 remains **Investigate**.

## Outcome and preserved decisions

Make the accepted research-to-execution launch sequence representable from an
approved `single-task-execution-source` plan and its volatile server-held
`PlanExecutionGrant` to a running execution child whose coordination and
absorbing completion are already specified — without fabricating a
`ResearchScopeRef`, silently widening existing research-only source codecs,
creating research report expectations for an execution task, or introducing a
second `runVersion` owner.

Preserve unchanged: every accepted research-stage source codec, digest domain,
key, wrapper ceiling and pool placement in the
[research source grammar](2026-11-12-research-source-codecs-design.md),
[input/control prefix](2026-11-12-research-input-control-prefix-design.md),
[membership/publication](2026-11-12-research-membership-publication-design.md),
[initialization/catalog](2026-11-13-research-initialization-catalog-design.md),
[preparation authorization](2026-11-13-research-preparation-authorization-design.md),
[continuation](2026-11-15-research-continuation-design.md),
[completion](2026-11-15-research-completion-design.md),
[execution proposal](2026-11-19-research-execution-proposal-design.md),
[terminal completion](2026-11-19-research-execution-completion-design.md),
[catalog closure](2026-11-23-research-catalog-closure-design.md),
[discovery/invalidation](2026-11-23-research-discovery-invalidation-design.md),
[initializer manifest](2026-11-23-research-initializer-manifest-design.md),
[command/proof closure](2026-11-23-research-command-proof-design.md) and
[physical-profile boundary](2026-11-24-research-physical-profile-design.md);
ordinary schema-2 `orkworksHierarchyPreparation` and `ordinary_child_lineage`
bytes; the separate `child-source` profile (`child_reservations`,
`child-assignment-source`, `child_preparation_authorizations`) and format-3/4/6
artifacts; #742 report/head/receipt codecs; #744 evaluation/artifact/debit
domains; and every accepted transport, grant, capacity, worktree and resource
boundary.

Rejected alternatives: fabricating a dummy or copied `ResearchScopeRef` to fit
`ResearchReservationSourceV1` or `ResearchAssignmentSourceV1`; routing
execution children through the separate direct-execution `child-source`
families (which violates the profile-isolation rule and drops
`expectedTaskVersion`); serializing `PlanExecutionGrant` or grant IDs into
hierarchy rows; creating `research_expectations` or issuing
`ResearchReportCapability` for an execution task; letting approval or
preparation permit bypass spawn-time authority; collapsing allocation/spawn
into a single transaction held across native I/O; or terminating live research
children to free capacity.

## Source trace and obligations

| Source | Established constraint carried into this proposal |
| --- | --- |
| [Same-parent transition](2026-10-04-orchestrator-preparation-design.md#same-parent-research-to-execution-transition) | New execution plan has its own `planId`, same `runId`/`parentSessionId`, new baseline-derived worktree group (no cross-plan reuse); run-wide live-child limit counts every nonterminal child across all plans including completed research children; launch waits for capacity without killing old children |
| [Transport and grants](2026-10-04-orchestrator-preparation-design.md#transport-and-grants) | Electron-authorized approval creates one fresh volatile server-held `PlanExecutionGrant`; launches present the run bearer plus exact run/plan/revision/task identities; sidecar checks the matching active grant atomically before reservation/allocation/spawn; run bearer alone never grants a launch; grant validation serializes with run/plan mutations and cancellation |
| [State table](2026-10-04-orchestrator-preparation-design.md#state-and-transition-table) | Execution approved → `executing`; pause retains `resumeTarget=executing`; resumed parent with approved plan and unreserved task → `awaiting_resume_approval` (current input) or `assessing` (stale input); resumed parent with no unreserved task → `executing` with fresh run bearer and no grant; `complete`/`cancelled` are absorbing |
| [Admission-version snapshot](2026-10-04-orchestrator-preparation-design.md#proposed-evaluation-admission-version-snapshot) | Freeze `assignmentTaskVersion` (= resulting `taskVersion` after reservation's normal increment) with reservation before filesystem/PTY work; exact launch retry returns original reservation/snapshot without recapturing live `taskVersion`; recovery never backfills from latest counter |
| [Drift and late reports](2026-10-04-orchestrator-preparation-design.md#revision-cancellation-and-recovery) | Revalidate before approval and every launch; drift denies unreserved launch; late research report correction affecting an approved, reserved, or launched execution plan raises a visible `source-changed` blocker without killing or reconfiguring already-launched children |
| [Launch controls](2026-11-02-child-launch-control-design.md#task-launch-and-ordinary-session-controls) | Exhaustive `TaskControl`, `LaunchControl` phases (`reserved` → `allocating` → `allocated` → `prepared` → `spawn-pending` → `running` / `interrupted` / `ended` / `settled-no-child`), `SessionState` (`prepared` / `nonterminal` / `terminal`), `observedDirectories` (≤2), derived capacity, frozen `spawnRuntime`, ordinary end/resume rules |
| [Research source codecs](2026-11-12-research-source-codecs-design.md#original-reservation-allocation-attachment-and-assignment-sources) | `ResearchReservationSourceV1` and `ResearchAssignmentSourceV1` both require non-null `scope: ResearchScopeRef` (research-only); `ResearchAllocationSourceV1` and `ResearchAttachmentSourceV1` carry no scope field |
| [Research control prefix](2026-11-12-research-input-control-prefix-design.md#proposed-current-control-records-and-sole-version-ownership) | `research_run_controls` is the sole `runVersion` owner; `executing` was excluded from the prefix's selected states and requires an explicit positive-writer choice; `ResearchRuntimeAttachmentV1` uses `orkworks.research-source-runtime-attachment.v1` + LF with a 4 KiB wrapper ceiling and 64-generation per-child cap |
| [Preparation authorization](2026-11-13-research-preparation-authorization-design.md#byte-identical-ordinary-member-and-original-source-kind-resolution) | Short-cutoff permit-first policy for original attachment only (never authorizes spawn); shared sidecar-wide `PreparationPermitIdentityV1`; `research_preparation_authorizations` charged to `child-source-retained-bytes` under the 1 MiB ordinary joint-job ceiling; byte-identical ordinary schema-2 `orkworksHierarchyPreparation`; proof-owned source-kind resolution dispatches on the original manifest's `commandKind` |
| [Execution proposal](2026-11-19-research-execution-proposal-design.md#execution-proposal-plan-source) | `ResearchExecutionProposalSourceV1` (`single-task-execution-source`) declares one execution task with new `taskId`, `researchBinding:{summary,completedPlan,input}`, `configuration`, `initialPrompt`, `group`, `maxParallelChildren:1`; approval stores `research_execution_plan_approvals` and creates one volatile grant; capability/profile qualification under #741 stays required |
| [Terminal completion](2026-11-19-research-execution-completion-design.md#selected-terminal-slice) | Reuses TaskKey-generic turn/coordination/recovery shapes under ordinary-child result/turn admission (no research report/review gate); execution task has no `research_expectations` row; prestate currently uses a supplied `awaiting_execution_approval` label pending this launch chain's positive writer |
| [Catalog, command/proof & Format 7](2026-11-24-research-physical-profile-design.md#store-format-7-and-the-closed-union-registry) | One hierarchy store, closed Format 7 union registry (no live stores exist yet; format-3/4/6 never retokened), complete both-direction discovery, H-to-C proofs, coalesced versions, all index/row costs counted; physical/native/authority qualification remains separately gated |

## Selected execution launch slice

This proposal covers the single-task execution launch chain for an approved
`ResearchExecutionProposalSourceV1` (`single-task-execution-source`,
`maxParallelChildren: 1`) inside a `retained-file-research-v1` run:

1. Positive `executing` state transition on exact execution approval (and exact
   same-plan reapproval after resume while unreserved).
2. Grant-gated execution reservation (`ResearchExecutionReservationSourceV1`).
3. Two-phase plan-owned worktree allocation (durable intent → native allocation
   outcome or interruption).
4. Paired ordinary attachment and preparation authorization via internal
   `commandKind = "research-execution-source-attach"`.
5. Two-phase child spawn (durable spawn intent → proven spawn/runtime bridge
   outcome or interruption), handing off cleanly to the already accepted
   execution completion and terminal continuation flow.
6. Ordinary child end/resume, pause/resume, and late-report interaction rules
   during execution, plus the exact catalog, discovery, initializer,
   command/proof and Format 7 alignment.

Multi-task execution plans, execution recovery revisions for failed/blocked
outcomes, scope-revision proposals on execution plans, the direct-task
(skip-research) path, executable serialized command tags beyond the internal
attachment dispatch, #741 execution role/profile qualification, and #744 final
result evaluation remain separately gated and unavailable here.

## Positive `executing` state in `ResearchRunControlV1`

Propose adding **`executing`** to the closed `ResearchRunControlV1.state` union
(completing the state set alongside the already-admitted `executing` value in
`ResumeTarget` and the `awaiting_clarification` / `awaiting_execution_approval`
writers added by the clarification and execution-proposal contracts).

Under this launch-enabled execution profile:

- **Exact execution plan approval and same-plan reapproval:** exact initial
  approval from `awaiting_execution_approval` — or fresh same-plan reapproval
  from `awaiting_resume_approval` while the execution task is still unreserved
  (revalidating `pendingClarification == null`, no retained blocker,
  `stageContinueRequired == false`, settled prior reservations/allocations, an
  actually resumed eligible bound parent, and current
  `researchBinding` + `currentInput`) — transitions `ResearchRunControlV1.state`
  to **`executing`** in the approval's own coalesced outcome, alongside:
  setting `currentPlan = executionPlanRef`, `pendingPlan = null`,
  `pauseReason = null`, `resumeTarget = null`, plan `status = "active"`,
  `plan.latestApproval = newApprovalRef`, advancing `planVersion` and
  `runVersion` once, creating the fresh volatile `PlanExecutionGrant`, and
  publishing the bounded cursor event. Because approval does not wait for
  capacity, `executing` is immediately legal even when live research children
  currently fill the run's capacity ceiling (reservation waits for capacity).
  Same-plan reapproval never rewrites an already-committed reservation's
  original `ApprovalRef` or frozen `assignmentTaskVersion`.
- **Pause while `executing`:** sets `run.state = "paused"`, sets exact
  `run.pauseReason` (`stage_cancelled`, `parent_ended`, `workspace_changed`, or
  `sidecar_replaced`), preserves `run.resumeTarget = "executing"` across
  repeated pauses, advances `runVersion` once, revokes the active
  `PlanExecutionGrant` (and revokes the run bearer for
  `parent_ended`/`workspace_changed`/`sidecar_replaced`), and updates the
  execution plan control:
  - for runtime/workspace/sidecar pauses: marks `plan.status = "paused"` and
    advances `planVersion` once;
  - for `stage_cancelled` (per the accepted
    [stage-cancellation recipe](2026-11-15-research-completion-design.md#source-owned-transition-and-effect-union)):
    marks `plan.status = "cancelled"`, advances `planVersion` once, clears
    `currentPlan = null`, sets `stageContinueRequired = true` and
    `lifecycle.pendingStageContinue`, and retains the live parent bearer for
    reads, event waits, and existing result reports only.
- **Exact-identity resume after pause:** follows the accepted precedence order
  (stage-continue gate → retained blocker/interrupted allocation → unanswered
  clarification → plan classification). When execution plan classification is
  reached:
  - if the declared execution task is **still unreserved** and
    `researchBinding` + `currentInput` remain current → `awaiting_resume_approval`
    with `pauseReason = null` and `resumeTarget = "executing"` (no grant until
    fresh exact reapproval);
  - if the declared execution task is **still unreserved** and
    `researchBinding` or `currentInput` is stale → `assessing` with
    `pauseReason = null` and `resumeTarget = null` (unused task stays paused;
    revised proposal required);
  - if the declared execution task is **already reserved and attached in a
    running, ended, or post-turn state** (`launch.phase` is `running` or
    `ended`, including `needs_parent_result` / `reported_complete`, with no
    interrupted allocation or blocker) → `executing` with `pauseReason = null`,
    `resumeTarget = null`, a fresh run bearer, and **no launch grant**
    (restores coordination/result collection only; never authorizes a second
    reservation or launch);
  - if the declared execution task was **reserved/allocating/allocated/prepared/
    spawn-pending without a proven running child** at interruption → startup
    reconciliation attaches an exact verified recorded child (confirming the
    original reservation/allocation/attachment/runtime joins) or records
    `launch.phase = "interrupted"` under the closed `InterruptedStage` mapping
    (`reserved`/`allocating` → `interruptedAt = "allocation"`,
    `allocated` → `interruptedAt = "attachment"`,
    `prepared`/`spawn-pending` → `interruptedAt = "spawn"`) with exact
    `reasonCode` (`process-replaced` or `disposition-unknown`),
    `task.status = "launch_interrupted"`, and
    `ControlBlockerV1(kind="launch-interrupted", task=TaskKey)`, advancing
    live `taskVersion` and `runVersion` once (keeping `run.state = "paused"`
    with its `pauseReason`/`resumeTarget` until resume runs, at which point
    blocker precedence enters `blocked` with `pauseReason = null` and
    `resumeTarget = null`). Never auto-advances an unspawned pre-crash attempt
    or auto-spawns without explicit recovery.
- **Preservation of existing offline packets:** existing accepted packets
  (`research-execution-components.json` and `research-terminal-components.json`)
  remain **byte-identical** under their original pre-launch-chain supplied
  labels; nothing here retokens or invalidates them.

## Execution reservation and assignment source codecs

`ResearchReservationSourceV1` and `ResearchAssignmentSourceV1` both require a
non-null `scope: ResearchScopeRef`, which an execution task does not possess.
Rather than widening those research-only codecs or routing execution rows into
the separate direct-execution `child-source` profile, propose two dedicated
execution-launch source codecs inside `retained-file-research-v1` while reusing
the scope-free allocation and attachment codecs unchanged.

### `ResearchExecutionReservationSourceV1`

```text
{schemaVersion:1,task:TaskKey,
 researchBinding:{summary:ResearchSummaryRef,completedPlan:PlanRef,
                  input:PreparedInputRef},
 reservationId,childSessionId,configurationId,configurationDigest,
 approval:ApprovalRef,expectedTaskVersion,assignmentTaskVersion,
 reservationDigest}
```

- **Digest domain:** `orkworks.research-execution-source-reservation.v1` + LF
  over the complete canonical body excluding only `reservationDigest`.
- **Metadata family:** new immutable family
  `research_execution_reservations / TaskKey`, wrapper
  `{schemaVersion:1,body:ResearchExecutionReservationSourceV1,lastCommit}`,
  complete wrapper ≤16 KiB, committed projection excluding only outer
  `lastCommit`.
- **Required exact joins:** `task` belongs to `research-execution-plan / PlanRef`
  (never a research plan); `task.taskId` is unique across all plans in the run
  and absent from both `research_reservations` and
  `research_execution_reservations`; `researchBinding` is byte-identical to
  `executionPlan.researchBinding`; `configurationId`/`configurationDigest`
  equal `executionPlan.task.configuration`; `approval` resolves the exact
  immutable row in `research_execution_plan_approvals / {plan,approvalId}`
  (never `research_plan_approvals`); `childSessionId` is fresh and globally
  unique across all research, execution, child-source and ordinary sessions
  including tombstones; `expectedTaskVersion` and `assignmentTaskVersion` are
  positive JSON integers `1..2^31−1` with checked
  `expectedTaskVersion + 1 == assignmentTaskVersion`.

### `ResearchExecutionAssignmentSourceV1`

```text
{schemaVersion:1,assignmentIdentity:ChildAssignmentIdentity,
 plan:PlanRef,configuration:ConfigurationRef,
 researchBinding:{summary:ResearchSummaryRef,completedPlan:PlanRef,
                  input:PreparedInputRef},
 approval:ApprovalRef,reservation:ReservationRef,allocation:AllocationRef,
 attachmentId,criteria:CriterionSnapshot[],rubric:RubricSnapshot}
```

- **Digest domain:** `orkworks.research-execution-assignment-source.v1` + LF
  over the complete canonical body, with no self-digest field.
- **Object kind:** new object kind
  `research-execution-assignment-source / full canonical ChildAssignmentIdentity`
  stored in `research_objects` under the shared objects envelope (outer
  `lastCommit` excluded).
- **Required exact joins:** `assignmentIdentity` (`P`) derives from the frozen
  `ResearchExecutionReservationSourceV1` (`assignmentTaskVersion`), complete
  `ConfigurationRef` and unique `ResearchAttachmentSourceV1` — never from live
  `taskVersion` or a copied session label. `plan` resolves
  `research-execution-plan`; `researchBinding` matches both the plan and
  reservation; `approval` resolves `research_execution_plan_approvals`;
  `reservation` resolves `research_execution_reservations`; `allocation`
  resolves `research_allocations`; `attachmentId` matches
  `research_attachments[childSessionId]`; `criteria`/`rubric` are the exact
  #744 projections of the full approved v3 configuration (presence creates no
  result or evaluation).

### Reused scope-free source and control codecs

- **`research_allocations / ReservationRef` (`ResearchAllocationSourceV1`):**
  reused byte-unchanged (`orkworks.research-source-allocation.v1` + LF). Its
  `reservation` ref resolves `research_execution_reservations[task]` when
  `task.plan` is a `research-execution-plan`, and `research_reservations[task]`
  when `task.plan` is a `research-source-plan`. `group` equals
  `executionPlan.task.group` (a new plan-owned worktree group, never a research
  group or existing/foreign directory).
- **`research_attachments / childSessionId` (`ResearchAttachmentSourceV1`):**
  reused byte-unchanged (`orkworks.research-source-attachment.v1` + LF). Keeping
  one `research_attachments` family keyed by `childSessionId` enforces
  `childSessionId` uniqueness directly across both research and execution
  children in the profile.
- **Control and runtime families:** `research_run_controls`,
  `research_plan_controls`, `research_task_controls`,
  `research_launch_controls`, `research_session_states` and
  `research_runtime_attachments` are reused byte-unchanged under the execution
  plan/task keys.
- **Explicit zero-collection rule:** An execution task creates **zero**
  `research_expectations` rows, makes **zero** edits to `research_collections`,
  and never enters `report_heads` or `report_receipts`. Execution children
  produce ordinary-child results rather than #742 `ResearchReport`s; existing
  research collection/expectation rows remain untouched until retired by final
  execution completion or run cancellation. This explicitly grounds the
  absent-execution-expectation prestate asserted in the
  [terminal completion contract](2026-11-19-research-execution-completion-design.md#absorbing-run-terminal-transition).

## Preparation authorization and ordinary schema-2 dispatch

Reuse the accepted short-cutoff permit policy, shared sidecar-wide
`PreparationPermitIdentityV1` sequence, and `research_preparation_authorizations`
family from the
[research preparation authorization contract](2026-11-13-research-preparation-authorization-design.md)
with two explicit closed extensions:

1. **`ResearchOriginalPreparationIntentV1.authority.kind`:** extend the closed
   union from `"original-parent-research-source"` to
   `"original-parent-research-source" | "original-parent-research-execution-source"`,
   retaining the exact 10-field intent structure, wrapper ceilings (1 MiB run,
   16 KiB plan/task, 32 KiB launch; 2 MiB auth wrapper constrained by the
   lower 1 MiB ordinary joint-job ceiling), and whole-body digest domain
   `orkworks.research-preparation-authorization.v1` + LF. For an execution
   child:
   - `authority.kind` is `"original-parent-research-execution-source"`;
   - `producerSource` uses the exact accepted `ObjectRef` shape
     `{key:{kind:"research-execution-assignment-source",identity:P},digest}`;
   - `controls.run` captures `state = "executing"` and `currentPlan = executionPlanRef`;
   - `controls.plan` captures `status = "active"` with `latestApproval` in
     `research_execution_plan_approvals`;
   - `controls.task` captures `status = "launching"` with `reservation` in
     `research_execution_reservations`;
   - `controls.launch` captures `phase = "allocated"` with `attachmentId = null`,
     `spawnRuntime = null`, no interruption, and `admission.parentRuntime ==
     authority.parentRuntime == controls.run.body.parentRuntime`.
2. **Internal logical `commandKind = "research-execution-source-attach"` (claim
   `null`):** add one fixed dispatch entry to the proof-owned ordinary
   source-kind resolution recipe so ordinary schema-2
   `orkworksHierarchyPreparation` and `ordinary_child_lineage[P]` remain
   **100% byte-identical** (no `sourceKind` field, no ordinary schema 3):

   | Original manifest `commandKind` at `C` | Resolved authorization & assignment owner |
   | --- | --- |
   | `child-source-attach` | `child_preparation_authorizations[P]` + `child-assignment-source[P]` (unchanged) |
   | `research-source-attach` | `research_preparation_authorizations[P]` (`authority.kind="original-parent-research-source"`) + `research-assignment-source[P]` (unchanged) |
   | `research-execution-source-attach` | `research_preparation_authorizations[P]` (`authority.kind="original-parent-research-execution-source"`) + `research-execution-assignment-source[P]` (new) |

For an execution child, `orkworksHierarchyPreparation.assignmentSourceDigest`
is the `research-execution-assignment-source` digest. Permit uniqueness across
`child_preparation_authorizations` and `research_preparation_authorizations`,
complete `P` uniqueness (including ordinary tombstones), and all short-cutoff
rules remain unchanged: permit-first allows an already-permitted complete
attachment intent to finish saving after a later volatile close, while durable
H/G drift still denies/rolls back and permit-first **never** authorizes spawn.

## Launch phase sequence, fencing and version trace

Each phase follows the accepted
[capture/derive/revalidate/H-to-C contract](2026-11-23-research-command-proof-design.md#capture-derive-and-revalidate-one-complete-outcome).
No transaction is held across native worktree allocation or child PTY spawn.
Grant validation, capacity reservation, and cancellation serialize together.

**Shared interruption/blocker state-precedence rule:** whenever a durable
interruption or late-report blocker commits after native work ran outside SQL,
always record the exact task/launch interruption and append the corresponding
`ControlBlockerV1` (unless the run is already absorbing `complete`/`cancelled`,
which never accepts new mutable blocker writes that reopen or alter terminal
absorption). Set `run.state = "blocked"` (with `pauseReason = null`,
`resumeTarget = null`) and pause any still-active grant **only when the run is
neither terminal (`complete`/`cancelled`) nor `paused`**. If a concurrent
`cancel-run` (`cancelled`) committed first, preserve absorbing `cancelled`
with its revoked grant; if a concurrent pause (`stage_cancelled`,
`parent_ended`, `workspace_changed`, `sidecar_replaced`) committed first,
preserve `paused` with its exact `pauseReason`, `resumeTarget` and
`stageContinueRequired` intact so resume/continue precedence transitions to
`blocked`. Publish a bounded cursor event on every parent-relevant state,
blocker, or capacity change.

### Phase 1 — Execution reservation (durable before filesystem/PTY work)

Logical reservation inputs (offline input boundary, not a serialized public
`commandKind` tag): the caller supplies
`{task:TaskKey, configuration:{configurationId,configurationDigest},
expectedRunVersion, expectedTaskVersion}` (the plan, `approval`, and
`researchBinding` resolve from the active grant and approved execution plan;
the publisher never substitutes current versions before retry lookup).

- **Admission (checked in order before retry lookup):**
  1. Current parent planning bearer (bound to workspace, `admissionEpoch`, run,
     parent session, current `parentRuntime` generation and `sidecarGeneration`)
     and parent mutation rate limit.
  2. Matching active server-held `PlanExecutionGrant` bound to this exact run,
     parent, `runtimeGeneration`, `sidecarGeneration`, `planId`, `planRevision`,
     `planDefinitionDigest` and `latestApproval` (never a run bearer alone,
     paused/revoked grant, or historical research grant).
  3. Exact idempotent retry lookup: if `research_execution_reservations[TaskKey]`
     already exists, compare `task`, `configurationId`, `configurationDigest`,
     the grant's `approval`, the plan's `researchBinding`, and the caller's
     `expectedTaskVersion` against the stored
     `ResearchExecutionReservationSourceV1` (including its stored
     `expectedTaskVersion`, even when live `taskVersion` or `runVersion` has
     since advanced). If all match, return the complete original
     `ResearchExecutionReservationSourceV1` (`reservationId`, `childSessionId`,
     `expectedTaskVersion`, `assignmentTaskVersion`, `reservationDigest`, and
     immutable bindings) read-only before live-version CAS with zero mutation,
     charge, or capacity change. Any differing parameter denies as conflicting.
- **New-reservation preconditions (revalidated at H):**
  - `run.state == "executing"`, `run.runVersion == expectedRunVersion`,
    `run.currentPlan == executionPlanRef`, `run.pendingPlan == null`,
    `run.blockers == []`, `run.stageContinueRequired == false`,
    `run.pendingClarification == null`.
  - Plan `status == "active"`, `latestApproval` resolves
    `research_execution_plan_approvals`, and `executionPlan.researchBinding`
    remains **current** against `research_lifecycle_state`
    (`completedResearchPlan`, `currentSummary`) and `run.currentInput` (stale
    binding from an intervening late report or answer denies reservation).
  - Task `status == "pending"`, `task.taskVersion == expectedTaskVersion`,
    `reservation == null`, `coordinationResult == null`, and `TaskKey` absent
    from both reservation families.
  - All prior research reservations are attached/settled and no interrupted
    allocation exists.
  - **Derived capacity (run-wide and plan-wide):** across every retained plan
    and task in the run (including live completed research children), count
    each unsettled unattached reservation once or its uniquely attached
    `prepared`/`nonterminal` child once (`terminal` and `settled-no-child`
    count zero). Require `runUsage + 1 <= runDefinition.maxParallelChildren`
    and `planUsage + 1 <= executionPlan.maxParallelChildren` (`1`). Unknown
    count or overflow denies without terminating or modifying live children.
  - The task configuration's execution role/profile carries verified #741
    capability evidence (remains separately gated and unqualified here).
- **Atomic effects (H → C):** insert `research_execution_reservations[TaskKey]`
  with fresh `reservationId`/`childSessionId` and frozen
  `expectedTaskVersion`/`assignmentTaskVersion`; update
  `research_task_controls[TaskKey]` (`status = "launching"`, `reservation`,
  `taskVersion = assignmentTaskVersion`); insert
  `research_launch_controls[TaskKey]` (`phase = "reserved"`, frozen
  `admission`, null allocation/attachment/spawnRuntime); advance
  `research_run_controls.runVersion` once; update source/control pools and
  derived indexes; zero collection/expectation writes.

### Phase 2 — Plan-owned worktree allocation (intent → native → outcome)

- **Phase 2a — Allocation intent:** revalidate active parent bearer + active
  grant, `run.state == "executing"`, no blocker/stage/clarification gate,
  `executionPlan.researchBinding` currentness against
  `research_lifecycle_state` and `run.currentInput`,
  `launch.phase == "reserved"`, `task.status == "launching"`, and H. Commit
  `launch.phase = "allocating"`, advancing live `taskVersion` and `runVersion`
  once (frozen `assignmentTaskVersion` unchanged).
- **Phase 2b — Native allocation & outcome:** outside any SQL transaction, the
  native allocation owner creates the brand-new plan-owned worktree at the
  exact approved `executionPlan.task.group` (`path`, `branchName`, `baseCommit`,
  repository family; never adopting an existing/foreign directory or reusing a
  research worktree). Then in a fresh H → C commit:
  - **On proven success (when run is still `executing` and uncancelled):**
    insert `research_allocations[ReservationRef]`
    (`ResearchAllocationSourceV1`), update `research_launch_controls[TaskKey]`
    (`phase = "allocated"`, `allocation`, sorted `observedDirectories` ≤2),
    advance live `taskVersion` and `runVersion` once. (If a concurrent pause
    or cancellation arrived while native allocation ran, do not advance to
    attachment; record the observed directories and apply interruption
    fencing below.)
  - **On failure, drift, authority loss or unknown native disposition:** insert
    no `research_allocations` row; set `launch.phase = "interrupted"`,
    `interruptedAt = "allocation"`, exact `reasonCode`, retaining known
    `observedDirectories`; set `task.status = "launch_interrupted"`; advance
    live `taskVersion` and `runVersion` once; and apply the shared
    interruption/blocker state-precedence rule (append
    `ControlBlockerV1(kind="launch-interrupted", task=TaskKey)`, set
    `run.state = "blocked"` and pause any still-active grant only if neither
    terminal nor `paused`, and publish the bounded cursor event). Capacity
    stays conservatively held pending explicit recovery.

### Phase 3 — Paired execution attachment and preparation authorization

- Revalidate active parent bearer + active grant (at the short permit cutoff),
  `run.state == "executing"`, `launch.phase == "allocated"` (`attachmentId ==
  null`, `spawnRuntime == null`), `researchBinding` currentness against
  `research_lifecycle_state` and `run.currentInput`, complete
  `childSessionId`/`attachmentId`/`P`/`permit` uniqueness across all families
  and ordinary tombstones, and H/G.
- Prebuild complete bodies, charges and immutable paired plan outside the short
  latch; acquire one `PreparationPermitIdentityV1`; commit under
  `commandKind = "research-execution-source-attach"` (claim `null`):
  - insert `research_attachments[childSessionId]` (`ResearchAttachmentSourceV1`),
    `research-execution-assignment-source / P` object, and
    `research_preparation_authorizations[P]`
    (`authority.kind = "original-parent-research-execution-source"`);
  - insert ordinary creating metadata with byte-identical schema-2
    `orkworksHierarchyPreparation` and `ordinary_child_lineage[P]`;
  - initialize the five fresh assignment zero resource rows and initial
    `summary_state` (`subjectRevision 1`) under `P`;
  - insert `research_session_states[TaskKey]` (`state = "prepared"`,
    `producerRevision = "1"`, `runtime = null`);
  - update `research_launch_controls[TaskKey]` (`phase = "prepared"`,
    `attachmentId`, `spawnRuntime = null`);
  - advance live `taskVersion` and `runVersion` once (frozen `P.taskVersion`
    remains `assignmentTaskVersion`).
- **Failure and unknown-disposition boundary (matching the accepted
  [preparation recovery oracles](2026-11-13-research-preparation-authorization-design.md#revocation-outcomes-and-recovery-oracles)):**
  - **Proven rollback:** keeps `allocated` with no new C/G/rows/charges; the
    consumed permit sequence is not reused, and no second SQL attempt or spawn
    runs automatically.
  - **Unrecorded uncertain paired commit (timeout/drop/disconnect/unknown
    disposition):** retains the immutable plan, sole active-or-retiring
    position, paired stores/leases/resources, and conservative capacity,
    exposed as `unavailable`/`reconciling` until proven disposition; never
    relabels unknown as rollback, spawns, or opens a replacement attempt.
  - **Durable pre-commit interruption or startup reconciliation:** writes
    `launch.phase = "interrupted"`, `interruptedAt = "attachment"`, exact
    `reasonCode`, `task.status = "launch_interrupted"`, advances live
    `taskVersion` and `runVersion` once, and applies the shared
    interruption/blocker state-precedence rule (`ControlBlockerV1(kind=
    "launch-interrupted", task=TaskKey)`, `run.state = "blocked"` and grant
    pause only if neither terminal nor `paused`, plus cursor event).

### Phase 4 — Execution spawn intent and running-bridge outcome

- **Phase 4a — Spawn intent:** revalidate **current** parent bearer + active
  grant (an earlier preparation permit never authorizes spawn),
  `run.state == "executing"`, no blocker/stage/clarification gate,
  `executionPlan.researchBinding` currentness against
  `research_lifecycle_state` and `run.currentInput`,
  `launch.phase == "prepared"`, `session.state == "prepared"`,
  `session.runtime == null`, and exact approved configuration/startup/role
  capability evidence. Reserve one fresh proposed
  `{sidecarGeneration, launchGeneration}` (≤64 per-child generations, never
  recycled). Commit `launch.phase = "spawn-pending"` and `spawnRuntime =
  {sidecarGeneration, launchGeneration}`, advancing live `taskVersion` and
  `runVersion` once. Insert **no** `research_runtime_attachments` row at intent
  time.
- **Phase 4b — Native spawn & running outcome:** outside any SQL transaction,
  start the verified child runtime with the unchanged
  `ORKWORKS CHILD INSTRUCTIONS v1` framing and approved execution configuration
  — **without** `ORKWORKS RETAINED RESEARCH INPUT v1` and **without**
  `ResearchReportCapability`. Any execution-child result reporting capability
  (`orkworks.result.submit.v1` under the accepted assignment reporting
  transport) is a distinct generation-bound volatile credential injected only
  through the verified adapter startup environment after proven preparation,
  never the parent run bearer or serialized hierarchy data. Then in a fresh
  H → C commit:
  - **On proven spawn:** insert immutable `research_runtime_attachments[RuntimeKey]`
    (`ResearchRuntimeAttachmentV1` child variant), update
    `research_session_states[TaskKey]` (`state = "nonterminal"`, `runtime =
    RuntimeRef`, `producerRevision = "2"`), update
    `research_launch_controls[TaskKey]` (`phase = "running"`, `spawnRuntime`
    frozen), update `research_task_controls[TaskKey]` (`status = "running"`),
    advance live `taskVersion` and `runVersion` once, and publish the bounded
    cursor event. (If a concurrent pause or cancellation committed while spawn
    ran, preserve that `paused` or absorbing `cancelled` run state while
    recording the factual child runtime/session bridge so ordinary lifecycle
    and capacity remain honest.) When unpaused and active, the execution child
    is now at the exact live prestate consumed by the
    [execution completion contract](2026-11-19-research-execution-completion-design.md).
  - **On spawn failure or unknown disposition:** insert no
    `research_runtime_attachments` row; set `launch.phase = "interrupted"`,
    `interruptedAt = "spawn"`, exact `reasonCode`, retaining `allocation`,
    `attachmentId` and proposed `spawnRuntime`; set
    `task.status = "launch_interrupted"`; advance live `taskVersion` and
    `runVersion` once; and apply the shared interruption/blocker
    state-precedence rule (append `ControlBlockerV1(kind="launch-interrupted",
    task=TaskKey)`, set `run.state = "blocked"` and pause any still-active
    grant only if neither terminal nor `paused`, plus cursor event). Capacity
    stays held; an ordinary UI resume cannot settle an unknown original spawn
    disposition.

### Ordinary child lifecycle and late-report interactions

- **Ordinary child end:** bridge updates `research_session_states[TaskKey]`
  (`state = "terminal"`, `producerRevision` incremented, retaining last
  `runtime`), advances live `taskVersion` and `runVersion` once, and publishes
  the bounded cursor event.
  - When `launch.phase == "running"` (normal active child): transitions
    `research_launch_controls[TaskKey].phase = "ended"` and releases this
    child's derived capacity slot. Ending never implies `reported_complete` or
    closes the run.
  - When `launch.phase == "interrupted"` (e.g., `disposition-unknown`, per the
    accepted [recovery completion boundary](2026-11-15-research-recovery-completion-design.md#exact-existing-representations-and-compound-outcome)):
    keeps `launch.phase = "interrupted"` and holds capacity conservatively
    until source-owned `observe-terminal` recovery settles the original attempt.
- **Ordinary UI child resume:** atomically revalidates configuration,
  worktree-group ownership and live-child capacity; inserts a new
  `research_runtime_attachments` child row (new `launchGeneration`, ≤64 cap);
  updates `research_session_states` (`nonterminal`, new `runtime`,
  `producerRevision` + 1) and `research_launch_controls` (`running`, preserving
  frozen original `spawnRuntime`); advances live `taskVersion` and `runVersion`
  once; and publishes the bounded cursor event. Never rewrites `P`,
  `assignmentTaskVersion`, `spawnRuntime`, or restores a revoked grant; cannot
  settle an unknown original spawn disposition.
- **Late research report correction after execution approval, reservation, or
  launch:** follows accepted head CAS and invalidation rules, and applies the
  shared interruption/blocker state-precedence rule with
  `ControlBlockerV1(kind="source-changed", task=null)` — setting
  `run.state = "blocked"` and pausing any still-active grant when the run is
  active and unpaused (or retaining `paused` / absorbing terminal state with
  the blocker recorded where nonterminal) and publishing the bounded cursor
  event — without killing, reconfiguring, or revoking an already-launched
  execution child's original assignment identity.

### Illustrative no-intervening-event version trace

Illustrative trace starting after execution proposal publication at
`runVersion = R`, `planVersion = 1` (`proposed`), `taskVersion = 1` (`pending`);
not hard-coded admission defaults:

| Event | `runVersion` after | `planVersion` after | Live `taskVersion` after | Frozen `assignmentTaskVersion` | `run.state` after |
| --- | --- | ---: | ---: | --- | --- |
| Execution proposal published | `R` | 1 | 1 | absent | `awaiting_execution_approval` |
| Exact execution approval + volatile grant | `R+1` | 2 | 1 | absent | `executing` |
| Execution reservation (Phase 1) | `R+2` | 2 | 2 | 2 | `executing` |
| Execution allocation intent (Phase 2a) | `R+3` | 2 | 3 | 2 | `executing` |
| Execution allocation outcome (Phase 2b) | `R+4` | 2 | 4 | 2 | `executing` |
| Paired attachment & preparation (Phase 3) | `R+5` | 2 | 5 | 2 | `executing` |
| Execution spawn intent (Phase 4a) | `R+6` | 2 | 6 | 2 | `executing` |
| Proven spawn & runtime bridge (Phase 4b) | `R+7` | 2 | 7 | 2 | `executing` |

## Catalog, discovery, initializer, command/proof and Format 7 alignment

Adding `research_execution_reservations` and
`research-execution-assignment-source` moves the conditional logical catalog
from **63 → 65 logical names** (9 research object kinds + 25 research metadata
families + 2 shared report registry). Because the accepted
[Format 7 physical profile](2026-11-24-research-physical-profile-design.md#scoped-owner-acceptance--2026-11-24)
is a written pre-implementation boundary with **zero persisted Format 7
stores**, this proposal incorporates both additions directly into the
pre-implementation Format 7 closed union registry (no live store migration, no
format-3/4/6 retokening, no new resource name).

### New catalog and discovery entries

| Name / exact key | Category & pool | Discovery owner | Forward / reverse obligations |
| --- | --- | --- | --- |
| `research-execution-assignment-source` / full canonical `ChildAssignmentIdentity` | Research object kind (`research_objects`), `child-source-retained-bytes`, outer `lastCommit` excluded | execution source validation | F: assignment → `research-execution-plan`, `research-source-configuration`, `researchBinding` (`research_summaries`, `research-source-plan`, `research_control_inputs`), `research_execution_plan_approvals`, `research_execution_reservations`, `research_allocations`, `research_attachments`, criteria/rubric. R: from `research_session_states`, `research_preparation_authorizations`, `ordinary_child_lineage`, #744 identities, turn/coordination rows |
| `research_execution_reservations` / `TaskKey` | Immutable metadata family (≤16 KiB wrapper), `child-source-retained-bytes`, outer `lastCommit` excluded | execution source validation | F: reservation → execution task/plan, `research-source-configuration`, `researchBinding` (`research_summaries`, `research-source-plan`, `research_control_inputs`), `research_execution_plan_approvals`, frozen version pair. R: from `research_allocations`, `research_attachments`, `research-execution-assignment-source`, `research_task_controls`, `research_launch_controls`, `research_session_states`, turn/coordination/recovery rows |

Existing discovery rows for `research-execution-plan`,
`research-source-configuration`, `research_summaries`, `research-source-plan`,
`research_control_inputs`, `research_plan_controls`,
`research_execution_plan_approvals`, `research_allocations`,
`research_attachments`, `research_preparation_authorizations`,
`research_task_controls`, `research_launch_controls`,
`research_session_states`, `research_runtime_attachments`,
`research_turn_completions`, `research_coordination_receipts` and
`research_recovery_decisions` extend their forward/reverse joins to include
these execution-launch peers under the unchanged 4,096-observation / 16 MiB /
100,000-visit cumulative bounds.

### Initializer, command/proof and accounting deltas

- **Initializer Outcomes 1 & 2:** register `research_execution_reservations`
  and `research-execution-assignment-source` as mandatory empty names in the
  profile's complete union registration (same whole-catalog reader obligation;
  zero new resource names; all registration/index bytes counted).
- **Initializer Outcome 3 (execution child attachment):** creates the five
  fresh assignment zero resource rows, initial `summary_state`,
  `research-execution-assignment-source`, `research_preparation_authorizations[P]`
  (`authority.kind = "original-parent-research-execution-source"`),
  `research_attachments[childSessionId]`, and ordinary schema-2 lineage under
  `commandKind = "research-execution-source-attach"`.
- **Command/proof closure:** Phases 1, 2a, 2b, 3, 4a, 4b, and execution
  ordinary end/resume join the
  [per-operation effect recipes](2026-11-23-research-command-proof-design.md#per-operation-effect-recipes)
  with identical H-to-C predecessor checks, coalesced version/ledger deltas,
  direct proofs, and fail-closed unknown-disposition rules. No serialized
  public `commandKind` registry (beyond internal
  `research-execution-source-attach`) is selected here.
- **Accounting and limits:**
  - `research_execution_reservations`, `research_allocations`,
    `research_attachments`, `research-execution-assignment-source`, and
    `research_preparation_authorizations` (complete key + committed value,
    including copied control snapshots and old links, matching
    [preparation authorization accounting](2026-11-13-research-preparation-authorization-design.md#commitment-accounting-and-retained-membership-boundary))
    charge to existing `child-source-retained-bytes` (8 MiB/run,
    64 MiB/workspace).
  - All `research_run_controls`, `research_plan_controls`,
    `research_task_controls`, `research_launch_controls`,
    `research_session_states`, and `research_runtime_attachments` deltas charge
    to existing `child-control-retained-bytes` (8 MiB/run, 64 MiB/workspace).
  - The five fresh assignment resource rows created at Outcome 3 remain
    `used="0"/reserved="0"` (never proof credits or borrowed space), and
    `ordinary_child_lineage` / `summary_state` retain their own ordinary,
    preparation, and subject ownership charges with no sharing discount or
    transfer.
  - All independent caps bind unchanged: 4 KiB `research_runtime_attachments`
    wrapper, 16 KiB plan/task/session/reservation wrappers, 32 KiB launch
    wrapper, 1 MiB run wrapper, **1 MiB ordinary joint-job ceiling** (which
    constrains `research_preparation_authorizations` + ordinary lineage
    independently of the 2 MiB row ceiling), 32 MiB run aggregate, 4,096 rows
    / 16 MiB complete command, and 4,096 observations / 16 MiB / 100,000-visit
    discovery bounds. Physical resource assurance remains governed separately
    by [ADR 0118](../../adr/0118-pair-resource-assurance.md) and its
    qualification plan under
    [#1176](https://github.com/Rambolarsen/orkworks/issues/1176) — this document
    supplies no physical, native, or authority qualification.

## Compatibility

Zero existing source digests, wire fields, report codecs, ordinary schema-2
bytes, or format-3/4/6 artifacts change. Prior accepted offline packets
(`research-execution-components.json`, `research-terminal-components.json`, and
all earlier research/child packets) keep exact bytes. Old stores are never
imported, retokened or extended on first read; this proposal can be reverted
without store effects.

## Owner choices and bounded next steps

Accept or revise these five choices for **written execution-launch-chain work
only**:

1. **Positive `executing` run state:** add `executing` to
   `ResearchRunControlV1.state`, written positively by exact execution plan
   approval (and exact same-plan reapproval after resume while unreserved),
   with pause/resume classification preserving `resumeTarget = executing` and
   existing pre-launch-chain offline packets retained byte-identical.
2. **Dedicated execution reservation/assignment codecs (conditional catalog
   63 → 65):** add `ResearchExecutionReservationSourceV1`
   (`research_execution_reservations / TaskKey`,
   `orkworks.research-execution-source-reservation.v1` + LF) and
   `ResearchExecutionAssignmentSourceV1`
   (`research-execution-assignment-source / ChildAssignmentIdentity`,
   `orkworks.research-execution-assignment-source.v1` + LF) binding
   `researchBinding` instead of `ResearchScopeRef`, charged to
   `child-source-retained-bytes`, while reusing `research_allocations`,
   `research_attachments`, and the control/runtime families byte-unchanged.
3. **Preparation authorization & ordinary schema-2 dispatch:** extend
   `ResearchOriginalPreparationIntentV1.authority.kind` to include
   `"original-parent-research-execution-source"` inside
   `research_preparation_authorizations / P` (charged to
   `child-source-retained-bytes` under the 1 MiB ordinary joint-job ceiling)
   and add internal `commandKind = "research-execution-source-attach"` (claim
   `null`) to the proof-owned ordinary lookup dispatch so ordinary schema-2
   `orkworksHierarchyPreparation` stays byte-identical.
4. **Execution-launch invariants & zero-collection rule:** grant-gated
   reservation with `researchBinding` currentness revalidation, run-wide
   (including live completed research children) + plan-wide derived capacity,
   new plan-owned worktree group with zero cross-plan reuse, zero
   `research_collections`/`research_expectations` writes or
   `ResearchReportCapability`, distinct durable intent/outcome phases with
   terminal/pause state precedence and conservative interruption/unknown-disposition
   capacity holding, and startup delivery without
   `ORKWORKS RETAINED RESEARCH INPUT v1`.
5. **Pre-implementation Format 7 alignment:** incorporate the two new names
   into the pre-implementation Format 7 closed union registry, mandatory
   empty-family registration, both-direction discovery/invalidation inventory,
   initializer outcome 3, and logical command/proof recipes — with no live
   Format 7 migration, no format-3/4/6 retokening, and no physical/native/
   authority qualification claimed.

After scoped owner acceptance, a bounded offline component packet in
`docs/validation/` may exercise the execution launch chain (positive trace
from approval → `executing` → reservation → allocation → `research-execution-source-attach`
→ spawn → `running`, idempotent reservation retry, capacity-blocked denial
with a live completed research child, stale `researchBinding` denial after a
late report, cross-plan worktree reuse denial, interruption/unknown-disposition
capacity retention including concurrent `cancelled`/`paused` preservation, and
ordinary end/resume), with auth/transport/grant/native/capability facts
explicitly labeled as supplied and unqualified.

## Review and verification handoff

One writer: the owning session. One bounded round with two fresh read-only
reviewers: contract correctness (joins, grant/authority fencing, ordinary
schema-2 proof dispatch, zero-collection/capacity invariants, and Format 7
coexistence against merged contracts) and builder/completeness review (missing
phase/interruption/resume/discovery/accounting cases and honest gating of
remaining work). Reviewer cap two; no reviewer edits, fixtures, runtime,
native or model probes. Verify OKF 0.2 metadata/index, docs build/dead links,
prior-artifact byte preservation, append-only audit changes, and
diff/doc/worktree close-out. Publication or merge does not accept the five
choices above.

## Bounded review disposition

One bounded round used two fresh read-only reviewers (contract correctness and
builder/completeness). Both identified one P0 contradiction —
`research_preparation_authorizations` was charged to
`child-control-retained-bytes` instead of `child-source-retained-bytes` per
`2026-11-13-research-preparation-authorization-design.md` — and one shared P1
state-precedence defect where Phase 2b, Phase 4b, and late-report interruption
commits unconditionally set `run.state = "blocked"`, which could reopen an
absorbing `cancelled` run or overwrite a concurrent `paused` state. The builder
reviewer also caught three further P1 gaps: `producerSource` used a flat
3-field shape instead of the accepted nested `ObjectRef`
`{key:{kind,identity},digest}`; Phase 1 idempotent reservation retry omitted
explicit comparison fields and response shape; Phase 3 conflated unrecorded
uncertain paired commits with durable interruption rows; and ordinary child end
needed to keep `launch.phase = "interrupted"` (with capacity held) when ending
an interrupted child. Both reviewers also flagged P2 clarity items: approval /
same-plan reapproval field updates (`plan.latestApproval`, `pauseReason`,
`resumeTarget`, `pendingClarification`), pause-while-`executing` plan-status
handling, resume of `ended` children and closed `InterruptedStage` mapping for
unspawned pre-crash states, late reports after execution approval as well as
reservation/launch, Phase 2a/4a `researchBinding` revalidation, reverse
discovery edges for `research-source-configuration`/`research_summaries`/
`research-source-plan`/`research_control_inputs`/`research_plan_controls`,
1 MiB ordinary joint-job and 4 KiB runtime-attachment ceilings, zero-ledger and
ordinary-lineage accounting, and bounded cursor events.

This revision resolves every P0, P1, and P2 finding above. Neither reviewer
edited files or ran fixtures, databases, or native/runtime/model probes. Static
review and documentation verification do not accept the five owner choices or
qualify any physical, native, or authority gate.

## Remaining gates

Execution recovery revisions for failed/blocked execution outcomes, multi-task
execution plans, execution-plan scope revisions, the direct-task
(skip-research) assessment/execution path, executable serialized `commandKind`
tags/codecs beyond internal attachment dispatch, dependent offline component
packets, #741 execution role/profile qualification under #740's closed-research
standard, #744 evaluation of execution results, physical/native/authority/
custody/ordinary-storage qualification (including ADR 0118 / #1176 gates),
writer/crash durability evidence, and separately approved executable
implementation plans remain open. #1689/#1089/#610 stay open; #740 stays closed
research. Gate 2 remains **Investigate**.

## Scoped owner acceptance — 2026-11-29

After PR [#2340](https://github.com/Rambolarsen/orkworks/pull/2340) merged as
`1c3ed78850eac7a0e8db8e01fb5ba52f2fdda6ee` (reviewed head
`99eb5c979d0b90ec0293bcac3b6794a8fbb536fd`) and the review/verification evidence
above was presented, the owner explicitly selected **"Accept all 5 choices for
written execution-launch-chain work only and record the acceptance appendix"**
in response to the explicit five-choice acceptance question in the owning
session. This accepts those five choices — positive `executing` run state in
`ResearchRunControlV1.state` written on exact execution plan approval (and
exact same-plan reapproval after resume while unreserved) with existing
pre-launch-chain offline packets retained byte-identical; the two dedicated
execution-launch source codecs (`ResearchExecutionReservationSourceV1` in
`research_execution_reservations / TaskKey` and
`ResearchExecutionAssignmentSourceV1` as
`research-execution-assignment-source / ChildAssignmentIdentity`, moving the
conditional catalog `63 → 65`, charged to `child-source-retained-bytes`, while
reusing `research_allocations`, `research_attachments`, and the control/runtime
families byte-unchanged); extending
`ResearchOriginalPreparationIntentV1.authority.kind` with
`"original-parent-research-execution-source"` inside
`research_preparation_authorizations / P` (charged to
`child-source-retained-bytes` under the 1 MiB ordinary joint-job ceiling) plus
internal `commandKind = "research-execution-source-attach"` (`claim: null`) so
ordinary schema-2 `orkworksHierarchyPreparation` remains byte-identical; the
execution-launch invariants and explicit zero-collection/zero-expectation rule
with terminal/pause precedence and conservative interruption capacity holding;
and incorporating the two new names into the pre-implementation Format 7 closed
union registry, mandatory empty-family registration, both-direction
discovery/invalidation inventory, initializer outcome 3, and logical
command/proof recipes — **for written execution-launch-chain work only**.

This acceptance applies to this document's five choices and merged #2340. It
selects no executable serialized command tag registry beyond internal
`research-execution-source-attach`, no execution recovery revision, no
direct-task skip-research path, no #741 execution role/profile qualification,
no database, migration, runtime/native/model execution, adapter, activation, or
implementation plan; physical/native/authority qualification remains separately
gated (including [ADR 0118](../../adr/0118-pair-resource-assurance.md) /
[#1176](https://github.com/Rambolarsen/orkworks/issues/1176)). Existing technical
definitions and historical artifact bytes remain unchanged; Gate 2 remains
**Investigate**. A bounded offline execution-launch component packet in
`docs/validation/` may now follow in a separate session under this acceptance,
explicitly labeling auth, transport, grant, native, and capability facts as
supplied and unqualified.

Verification for this acceptance record: Node 22 docs validation and VitePress
build/dead links, append-only appendix and audit addition, no accepted
technical definition changed, no prior artifact bytes touched, and
diff/doc/worktree close-out checks. #1689/#1089/#610 stay open; #740 stays
closed research.
