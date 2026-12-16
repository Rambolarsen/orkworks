---
type: "Design"
title: "Bounded fresh-session rotation for orchestrator parents"
description: "Proposed architecture contract for explicitly rotating an orchestrator parent to a fresh native conversation while keeping durable run state authoritative and fencing prior parent authority."
tags: ["orkworks", "taskmaster", "orchestration", "parent-rotation", "design"]
status: draft
workflow_status: proposed
---

# Bounded fresh-session rotation for orchestrator parents

- Status: proposed specification and ADR amendment; **no runtime implementation or adapter launch approval**
- Date: 2026-12-16
- Tracking: [#3534](https://github.com/Rambolarsen/orkworks/issues/3534) (follow-up 5 of 5 from [#3509](https://github.com/Rambolarsen/orkworks/issues/3509)), under [#610](https://github.com/Rambolarsen/orkworks/issues/610) and [#738](https://github.com/Rambolarsen/orkworks/issues/738)
- Related contracts: [Taskmaster spec](../../../specs/taskmaster.md), [ADR 0077](../../adr/0077-taskmaster-orchestrated-child-sessions.md), [ADR 0146](../../adr/0146-bounded-fresh-session-continuation.md), [ADR 0147](../../adr/0147-bounded-orchestrator-parent-rotation.md), [orchestrator preparation](2026-10-04-orchestrator-preparation-design.md), [bounded fresh-session continuation](2026-12-16-bounded-fresh-session-continuation-design.md)

## Outcome, authority, and scope

[ADR 0077](../../adr/0077-taskmaster-orchestrated-child-sessions.md) and
[orchestrator preparation](2026-10-04-orchestrator-preparation-design.md)
currently bind an orchestration run to a single `parentSessionId` and require
exact native resume of that same parent after interruption. [ADR 0146](../../adr/0146-bounded-fresh-session-continuation.md)
specified bounded fresh-session continuation for ordinary sessions and
orchestrated child tasks, while intentionally deferring **orchestrator-parent
rotation** to an independent architecture decision.

Long-running multi-stage runs (clarification → research → synthesis → execution
→ recovery) accumulate large parent conversation histories and can also hit
unrecoverable native-resume failures on the parent coding tool. Because durable
run state (`OrchestrationRunState`, clarifications, plans, grants, blockers,
and the monotonic `eventCursor`) already resides in the sidecar rather than in
conversation memory, an orchestrator parent can be replaced cleanly—provided
run identity is separated from parent session identity and authority fencing is
strictly enforced.

This document specifies **bounded, explicit UI-authorized orchestrator-parent
rotation**. It **does not** grant runtime implementation, storage migration, or
adapter launch approval. [ADR 0077](../../adr/0077-taskmaster-orchestrated-child-sessions.md)'s
same-parent continuity baseline remains in force until [ADR 0147](../../adr/0147-bounded-orchestrator-parent-rotation.md)
and its downstream qualification gates are explicitly accepted.

### Non-goals

- Automatic or parent-initiated self-rotation without explicit Electron-main UI authorization.
- Transferring or reactivating a prior `RunPlanningBearer` or `PlanExecutionGrant`.
- Changing the immutable run goal, `OrchestratorBootstrapConfiguration`, role/permissions, live-child ceiling, or repository/source-worktree bindings during rotation.
- Bypassing `stageContinueRequired`, retained blockers, unanswered clarifications, or exact-plan reapproval (`awaiting_resume_approval`).
- Automatically terminating, reconfiguring, or relaunching already-launched child sessions.
- OS-level process confinement or hard token/cost ceilings.

## Approaches considered

### 1. Authorization model for parent rotation

- **Option 1 (Chosen — Explicit Electron-main UI authorization required for every parent rotation, `manual_only`):** Unlike a child task operating inside a single approved task grant, the orchestrator parent holds run-wide planning authority across clarifications, proposals, and explicit coordination results. Every parent replacement therefore requires an explicit, version-bound Electron-main (`ORKWORKS_OPEN_PLAN_TOKEN`) UI operation (`rotateOrchestratorParent`). A live parent may submit a bounded checkpoint handover (`ParentHandoverV1`) and pause/surface a rotation prompt in the UI, or the user may rotate an ended or unresumable parent directly; in all cases, only the UI authorizes creating the replacement parent and issuing a fresh `RunPlanningBearer`. Previously approved plans with unreserved tasks still require fresh exact-plan reapproval (`awaiting_resume_approval`) before further child launches.
- **Option 2 (Rejected — Opt-in automatic parent rotation at stage boundaries):** Allowing unattended replacement at research→synthesis boundaries expands the run-creation trust boundary by letting a parent trigger replacement parent creation without a UI click, and adds adapter-qualified parent-exit dependencies before any parent rotation can ship.

### 2. Run identity vs. parent session identity

- **Chosen — Immutable `runId` anchor with mutable active parent slot in `OrchestrationRunState`:** Keep `OrchestrationRunDefinition` and `runDefinitionDigest` completely immutable across parent rotations (anchoring `initialParentSessionId` and `bootstrapConfigurationDigest`), while moving `activeParentSessionId`, `parentContinuationIndex`, `parentRotationId`, and `parentRuntimeGeneration` into `OrchestrationRunState`. Historical `ParentPlanBinding` records retain their authoring parent provenance without being rewritten.
- **Rejected — Mutating `OrchestrationRunDefinition` on rotation:** Breaks digest immutability, invalidates existing plan/report references, and conflates a replacement parent with a new run.

## Identity separation and durable source of truth

The sidecar's durable run records—never the parent's native conversation—are
the sole source of truth for run coordination state.

| Scope | Identifier / Record | Stability across parent rotation | Purpose |
| --- | --- | --- | --- |
| Run definition | `workspaceId`, `admissionEpoch`, `runSequence`, `runId`, `runDefinitionDigest`, `goalDigest`, `bootstrapConfigurationDigest`, `repositoryBindingDigest`, `sourceWorktreeBindingDigest`, `maxParallelChildren`, `initialParentSessionId`, `maxParentRotations` | **Invariant** | Anchors one UI-authorized orchestration run and its immutable bootstrap/scope. |
| Active parent slot (in `OrchestrationRunState`) | `parentContinuationIndex` (`0..maxParentRotations`), `parentRotationId`, `activeParentSessionId`, `nativeSessionId` | **New per rotation** | Identifies the sole currently authorized parent session; every parent session stays separately inspectable. |
| Active runtime instance | `sidecarGeneration`, `parentRuntimeGeneration` | **New per launch or exact resume** | Fences volatile planning bearers on exact resume or sidecar restart within one `parentContinuationIndex`. |
| Plan authorship (`ParentPlanBinding`) | `runId`, `planId`, `planRevision`, `runDefinitionDigest`, `bootstrapConfigurationDigest`, `authoringParentSessionId`, `authoringParentContinuationIndex` | **Immutable per plan revision** | Records which parent authored the proposal; never rewritten when a successor parent coordinates the run. |

### Compatibility with existing contracts

- **Legacy v1 run definitions:** Existing v1 `OrchestrationRunDefinition` records without `maxParentRotations` map cleanly as `parentContinuationIndex = 0`, `maxParentRotations = 0` (rotation disabled; same-parent continuity preserved).
- **Exact resume preserved for the active parent:** Resuming `activeParentSessionId` keeps `parentContinuationIndex` unchanged and mints a fresh `parentRuntimeGeneration` and `RunPlanningBearer` under existing [orchestrator preparation](2026-10-04-orchestrator-preparation-design.md) rules.
- **Fenced predecessors:** Once `parentContinuationIndex + 1` is durably reserved (`replacement_reserved`), every prior parent (`index <= parentContinuationIndex`) is **permanently fenced** from resuming as the run's parent (`predecessorParentResumeForbidden = true`), even after the replacement parent ends.
- **Live child continuity:** Already-launched child sessions keep their existing `ResearchReportCapability` and `AssignmentResultCapability` bindings (anchored to `runId`, `planId`, `planRevision`, `taskId`, `reservationId`, `childSessionId`, and `launchGeneration`, not to the parent's runtime generation). Live children may continue submitting reports while the run is paused during parent rotation; rotation never kills or relaunches children.

## Safe handoff of durable run state

All durable run gates and coordination state transfer deterministically from
`OrchestrationRunState` without trusting parent prose.

| Durable run state | Behavior across parent rotation |
| --- | --- |
| **Pending clarifications** | Retained with identical `questionId`, request version, and preparation binding. An explicit UI `ClarificationAnswer` received before, during, or after rotation is preserved normally; rotation never duplicates, clears, or answers a clarification. |
| **Never-approved pending proposals** | Retained in `awaiting_research_approval` or `awaiting_execution_approval` if `inputDigest` is still current; if stale, the run returns to `assessing` so the replacement parent prepares a revised proposal. |
| **Previously approved plan with unreserved tasks** | Rotation revokes the prior `PlanExecutionGrant` atomically and enters `awaiting_resume_approval` (when `inputDigest` is current) or `assessing` (when stale). Further child launches require fresh exact-plan reapproval under the replacement parent. |
| **Live plan with zero unreserved tasks** | Retains its `researching` or `executing` coordination state with a fresh `RunPlanningBearer` and **no** launch grant (authoritative reads, event waits, report collection, and explicit coordination result reporting only). |
| **`stageContinueRequired` gate** | Persisted independently on `OrchestrationRunState` and **never** cleared by rotation. When set, the replacement parent starts in `paused` (`pauseReason=stage_cancelled`) with read, event-wait, and existing-result-reporting rights only until a separate Electron-main-authorized, version-bound continue transition clears the gate. |
| **Retained blockers & interrupted allocations** | Every failure/conflict blocker and unresolved `launch_interrupted` allocation stays durable and visible; rotation never clears a blocker or treats an interrupted allocation as settled. |
| **Terminal runs (`complete` / `cancelled`)** | Absorbing states; `rotateOrchestratorParent` is unconditionally rejected (`409`). |

### Post-rotation state precedence

The replacement parent resolves its initial coordination state using the exact
same strict priority order established in
[orchestrator preparation](2026-10-04-orchestrator-preparation-design.md#state-and-transition-table):

1. Retain `paused` (`pauseReason=stage_cancelled`) if `stageContinueRequired` is true.
2. Otherwise retain `blocked` if any failure/blocker/conflict or unresolved/interrupted allocation exists.
3. Otherwise retain `awaiting_clarification` if a current clarification request is unanswered.
4. Only then classify previously approved plans (`awaiting_resume_approval`, `assessing`, or collection-only `researching`/`executing`), pending proposals, or between-plan `synthesizing`/`assessing`.

### `waitForRunEvent` cursor handoff

- `eventCursor` (`0` through `2^31−1`) belongs to the run and remains strictly monotonic across parent rotations; it **never** resets to `0`.
- When the prior parent's `RunPlanningBearer` is revoked, any outstanding `waitForRunEvent` request held by that bearer wakes immediately with `authority_revoked` (or fails closed at the transport boundary).
- At `replacement_reserved` commit, the sidecar records the authoritative startup snapshot metadata `(snapshotRunVersion, snapshotEventCursor)` and emits a bounded `parent_rotated` metadata event advancing the run cursor.
- The replacement parent receives the authoritative current-state snapshot (including `snapshotRunVersion` and `snapshotEventCursor`) as verified startup context and begins calling `waitForRunEvent` from `snapshotEventCursor`.
- If the bounded 256-event ring overwrites `snapshotEventCursor` before the replacement parent's first wait, standard `refresh_required` recovery applies: the replacement parent reads an authoritative state snapshot and continues from the newly returned cursor without inferring missed transitions.

## Optional compact `ParentHandoverV1` artifact

Parent rotation supports—but **never requires**—a compact handover artifact
(`ParentHandoverV1`). Requiring a parent-authored note would make recovery
impossible after a parent crash or unsupported native resume; durable
`OrchestrationRunState` is always sufficient on its own.

| Field | Bounds / Encoding | Meaning |
| --- | --- | --- |
| `schemaVersion` | Integer `1` | Fixed v1 schema version. |
| `handoverId` | Bounded ASCII ID (≤ 128 bytes) | Sidecar-assigned or validated unique identifier. |
| `runId`, `sourceParentSessionId`, `sourceParentContinuationIndex`, `sourceParentRuntimeGeneration` | Sidecar-derived bindings | Exact source lineage; body values must match authenticated runtime (or durable paused parent for user-authored handovers). |
| `reason` | `"checkpoint_rotation"` \| `"user_requested"` \| `"crash_recovery"` | Closed classification. |
| `slots` | Bounded structured fields | `currentStageSummary`, `openDecisions`, `triedAndFailed`, `risksAndBlockers`, `nextCoordinationStep`, `artifactReferences` (max 32 bounded IDs/paths). |
| `author` | `{"kind":"parent"}` \| `{"kind":"user"}` | Sidecar-derived provenance; never caller-selected. |
| `contentDigest` | 64 lowercase hex SHA-256 | Hash over `orkworks.parent-handover.v1\n` (one literal LF) plus canonical JSON excluding `contentDigest`. |

- **Size & accounting:** Canonical JSON ≤ **8 KiB**; complete request envelope ≤ **16 KiB** (`413` on excess). Counts toward the existing **32 MiB** per-run preparation/report metadata limit. No raw transcripts, full prompts, credentials, bearers, or hidden reasoning.
- **Untrusted advisory framing:** `ParentHandoverV1` is untrusted coordination notes, never authority. Whenever `ParentHandoverV1` disagrees with durable `OrchestrationRunState` (e.g., claims a blocker is resolved, a clarification is answered, or a plan is approved), `OrchestrationRunState` always wins.

## Authority fencing, state machine, and UI authorization

### Atomic revocation and non-transferability

1. **No bearer or grant transfer:** A prior parent's `RunPlanningBearer` and any active `PlanExecutionGrant` are volatile, generation-bound credentials. They are **never** copied, inherited, or reactivated for a replacement parent.
2. **Explicit UI authorization only (`rotateOrchestratorParent`):** Invoked exclusively through Electron main using `ORKWORKS_OPEN_PLAN_TOKEN` (no renderer-held token, no second UI token). The request must supply:
   - `runId`, `expectedRunVersion`, `expectedParentContinuationIndex`
   - `expectedRunDefinitionDigest`, `expectedBootstrapConfigurationDigest`
   - `expectedRepositoryBindingDigest`, `expectedSourceWorktreeBindingDigest`
   - optional `expectedHandoverId` and `expectedHandoverDigest` (when adopting a committed `ParentHandoverV1`), plus an explicit idempotency key (`rotationRequestId`).
3. **Bootstrap immutability:** Every replacement parent launches with the exact unchanged `OrchestratorBootstrapConfiguration` verified at run creation. If parent instructions, role, mandatory skills, model policy, or permissions must change, fail closed and require a new UI-authorized run with the old run cancelled/fenced.
4. **Hard rotation cap:** `maxParentRotations` defaults to `0` (disabled unless explicitly enabled at UI run creation) with a hard server ceiling of **8** rotations per run (`parentContinuationIndex` `0..8`). Checked arithmetic; exhaustion rejects further rotation (`409`) without wrapping or resetting.

### Closed parent-rotation state machine

All parent-rotation transitions serialize against run/plan/task mutations,
capability revocation, workspace switches, and sidecar generation checks:

| State | Meaning | Permitted transitions |
| --- | --- | --- |
| `parent_active` | Current `activeParentSessionId` (`parentContinuationIndex`) is live with its current-generation `RunPlanningBearer`. | `parent_handover_committed` (live parent commits valid bounded `ParentHandoverV1` via scoped planning tool); `parent_quiescing` (parent exits, crashes, or user explicitly stops parent to rotate); normal run transitions (`complete`, `cancelled`, `paused`). |
| `parent_handover_committed` | Valid immutable `ParentHandoverV1` is durably stored and pinned to `parentContinuationIndex` while the prior parent is active or ending; surfaces rotation action in UI. | `parent_quiescing` (prior parent exits/stops and prior `RunPlanningBearer` + any active `PlanExecutionGrant` are atomically revoked); `parent_active` (user dismisses pending rotation request while prior parent remains live); `cancelled` / `complete`. |
| `parent_quiescing` | Prior parent is observed terminal, its `RunPlanningBearer` and any active `PlanExecutionGrant` are atomically revoked, and the run is paused (`pauseReason=parent_ended` or `parent_rotating`). Live children keep their scoped report capabilities. | `replacement_reserved` (explicit Electron-main `rotateOrchestratorParent` passes version, digest, cap, and workspace revalidation); exact-identity UI resume of the same `activeParentSessionId` (if still supported and user chooses resume instead of rotation); `cancelled`. |
| `replacement_reserved` | Durable replacement reservation `(runId, parentContinuationIndex + 1, parentRotationId, bootstrapConfigurationDigest, handoverDigest?, snapshotRunVersion, snapshotEventCursor)` committed before PTY spawn; **all prior parent sessions (`<= parentContinuationIndex`) are permanently fenced from parent resume**. | `replacement_active` (unique replacement `activeParentSessionId` attached, PTY spawned with identical immutable bootstrap + authoritative snapshot + fresh generation-bound `RunPlanningBearer`); `blocked` (crash/interrupted launch with missing or ambiguous attachment). |
| `replacement_active` | Replacement parent (`parentContinuationIndex + 1`) is live as the sole active parent in the resolved post-rotation coordination state (becomes new `parent_active`). | Continues run coordination (with exact-plan reapproval if `awaiting_resume_approval`), repeats rotation up to `maxParentRotations`, or ends normally. |
| `blocked` | Interrupted/ambiguous replacement launch, digest drift, or cap exhaustion halted rotation. | Resolved only via explicit UI reconciliation/recovery or run cancellation; never auto-spawns a second replacement parent. |

### Crash recovery and idempotency

- **Reserve before spawn:** `replacement_reserved` must be durable before creating child/parent session metadata or spawning a PTY.
- **Interrupted replacement launch:** On sidecar restart, attach an existing replacement parent session **only** when durable records prove exact `(runId, parentContinuationIndex, parentRotationId, bootstrapConfigurationDigest)` attachment. Missing or ambiguous attachment moves the run to `blocked` and never auto-spawns a duplicate parent.
- **Idempotency:** Retry key `(runId, expectedParentContinuationIndex, "rotateOrchestratorParent", rotationRequestId, requestFingerprint)` returns the stored durable receipt (`200`) before version CAS on exact retry; differing payloads under the same key fail closed (`409`).

## Model-free verification oracles

Before any runtime implementation qualification, deterministic offline fixtures
must verify all 12 positive and negative cases:

| # | Case | Setup / Stimulus | Required outcome |
| --- | --- | --- | --- |
| 1 | **Positive: planned rotation with handover** | Active run (`maxParentRotations: 2`), live parent commits valid `ParentHandoverV1`, exits cleanly, user invokes `rotateOrchestratorParent` via Electron main. | Prior bearer/grant revoked; `parentContinuationIndex = 1` reserved and launched with identical `bootstrapConfigurationDigest`, authoritative snapshot, `snapshotEventCursor`, and pinned `handoverDigest`; prior parent permanently fenced. |
| 2 | **Positive: crash-recovery rotation without handover** | Parent crashes with unsupported native resume (no `ParentHandoverV1`), run paused with `pauseReason=parent_ended`; user invokes `rotateOrchestratorParent`. | Replacement parent launches solely from durable `OrchestrationRunState` (plus optional user-authored note); previously approved plan with unreserved tasks enters `awaiting_resume_approval`. |
| 3 | **Positive: gate & live-child preservation** | Run has `stageContinueRequired=true`, a pending clarification, a retained blocker, and a live child submitting a `#742` report during rotation. | Live child report succeeds via unchanged child capability; replacement parent starts in `paused` (`stage_cancelled`) with read/event-wait/result-reporting rights only; blocker and clarification remain intact. |
| 4 | **Negative: parent self-rotation attempt** | Live parent attempts to call `rotateOrchestratorParent` using its `RunPlanningBearer`. | Rejected (`401`/`403`); only Electron-main `ORKWORKS_OPEN_PLAN_TOKEN` is accepted. |
| 5 | **Negative: prior bearer or grant replay** | Fenced prior parent attempts proposal, clarification, event wait, or launch with its old `RunPlanningBearer` or old `PlanExecutionGrant` after `parent_quiescing`/`replacement_reserved`. | Rejected (`401`); outstanding `waitForRunEvent` wakes with `authority_revoked`; no state mutation or launch. |
| 6 | **Negative: forbidden predecessor parent resume** | Caller attempts exact UI resume of `parentContinuationIndex = 0` after `parentContinuationIndex = 1` reaches `replacement_reserved` (including after replacement parent exits). | Permanently denied (`409`); prior parent cannot reclaim run ownership or mint a `RunPlanningBearer`. |
| 7 | **Negative: stale run version or parent index** | UI submits `rotateOrchestratorParent` with outdated `expectedRunVersion` or `expectedParentContinuationIndex`. | Rejected (`409`) with current authorized metadata; no reservation or spawn. |
| 8 | **Negative: duplicate vs. conflicting rotation** | Exact retry of committed `rotationRequestId` vs. modified payload reusing the same `rotationRequestId`. | Exact retry returns stored receipt (`200`) with zero duplicate spawn; conflicting payload fails closed (`409`). |
| 9 | **Negative: bootstrap or binding digest drift** | `expectedBootstrapConfigurationDigest`, `expectedRepositoryBindingDigest`, or `expectedSourceWorktreeBindingDigest` differs from stored run definition. | Fails closed (`409`); no parent spawn; user directed to create a new UI-authorized run for changed bootstrap/scope. |
| 10 | **Negative: rotation on terminal run** | Caller invokes `rotateOrchestratorParent` on a `complete` or `cancelled` run. | Unconditionally rejected (`409`); terminal run remains absorbing. |
| 11 | **Negative: crash during `replacement_reserved`** | Sidecar restarts after committing `replacement_reserved` but before verified replacement session attachment. | Recovery transitions run to `blocked` and retains reservation evidence; never auto-spawns a second replacement parent or guesses attachment. |
| 12 | **Negative: rotation cap exhaustion & cursor wrap** | `parentContinuationIndex == maxParentRotations`; and separately, >256 events occur before replacement parent's first `waitForRunEvent`. | Cap exhaustion rejects rotation (`409`) without wrapping counter; overwritten `snapshotEventCursor` returns `refresh_required` requiring an authoritative state snapshot read. |

## UI projection, qualification gates, and follow-up breakdown

- **Fixed desktop shell preserved:** Keeps ADR 0078's single selected terminal and no tab bar. Each parent session appears as an inspectable session in the Sessions list and in the Orchestrator hierarchy view as an ordered parent lineage (`Parent #0 [fenced] → Parent #1 [active]`), alongside any pinned `ParentHandoverV1` summary/digest and active gates (`stageContinueRequired`, `awaiting_resume_approval`, blockers).
- **Qualification gates (`#740` / `#610`):** Before runtime activation for any coding tool, exact version/profile evidence must verify (a) delivery of the immutable bootstrap + authoritative run snapshot + framed optional `ParentHandoverV1` into a fresh native parent conversation without raw transcript injection, (b) reliable observation of parent exit/stop, and (c) verified `waitForRunEvent` delivery and `refresh_required` recovery on the replacement parent.
- **Scoped follow-up work (create only after owner accepts `ADR 0147`):**
  1. **Offline parent-rotation state machine & 12-oracle suite:** Implement durable `OrchestrationRunDefinition` v2 / `OrchestrationRunState` parent-slot records, `ParentHandoverV1` canonicalizer/validator, atomic fencing, and deterministic offline tests for all 12 oracles above.
  2. **Parent-rotation UI authorization & hierarchy lineage view:** Wire Electron-main `rotateOrchestratorParent` action, handover preview, `awaiting_resume_approval` reapproval cue, and parent lineage display in the Orchestrator hierarchy view.
  3. **Adapter qualification (`#740`) for fresh-parent startup snapshot & cursor handoff:** Qualify initial snapshot/handover delivery and `waitForRunEvent` cursor handoff for each candidate orchestrator-parent coding tool/version.
