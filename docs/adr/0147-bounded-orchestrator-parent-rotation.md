---
type: "Architecture Decision"
title: "ADR 0147: Bounded fresh-session rotation for orchestrator parents"
description: "Architecture decision record: ADR 0147: Bounded fresh-session rotation for orchestrator parents."
tags: ["orkworks", "architecture", "taskmaster", "orchestration"]
status: draft
---

# ADR 0147: Bounded fresh-session rotation for orchestrator parents

- Status: proposed; runtime implementation remains gated
- Deciders: owner
- Date: 2026-12-16
- Tracking: [#3534](https://github.com/Rambolarsen/orkworks/issues/3534) (follow-up 5 of 5 from [#3509](https://github.com/Rambolarsen/orkworks/issues/3509)), under [#610](https://github.com/Rambolarsen/orkworks/issues/610) and [#738](https://github.com/Rambolarsen/orkworks/issues/738)
- Extends: [ADR 0077](0077-taskmaster-orchestrated-child-sessions.md) and [ADR 0146](0146-bounded-fresh-session-continuation.md) (baselines remain in force; not superseded)

## Context

[ADR 0077](0077-taskmaster-orchestrated-child-sessions.md) and the
[orchestrator preparation contract](../superpowers/specs/2026-10-04-orchestrator-preparation-design.md)
bind an orchestration run to a single `parentSessionId` and require exact native
resume of that same parent after interruption. [ADR 0146](0146-bounded-fresh-session-continuation.md)
introduced bounded fresh-session continuation for ordinary sessions and
orchestrated child tasks, while keeping orchestrator-parent rotation out of
scope as an independent architectural decision.

Long-running multi-stage runs accumulate parent conversation noise and can also
encounter unrecoverable native-resume failures. Because durable run state
(`OrchestrationRunState`, pending clarifications, plan revisions, blockers,
`stageContinueRequired`, and the monotonic `eventCursor`) already resides in
the sidecar rather than in conversation memory, an explicit, fenced
parent-replacement path can recover or refresh a parent without weakening
run-level authority boundaries.

## Decision

Introduce **bounded, explicit UI-authorized orchestrator-parent rotation** as
defined in the
[orchestrator-parent rotation design](../superpowers/specs/2026-12-16-orchestrator-parent-rotation-design.md):

1. **Decouple durable run identity from parent session identity:** Keep
   `OrchestrationRunDefinition` and `runDefinitionDigest` immutable across
   rotations (`initialParentSessionId`, `bootstrapConfigurationDigest`, and
   `maxParentRotations` defaulting to `0`, hard server cap `8`). Track the sole
   active parent in `OrchestrationRunState` via ordered
   `parentContinuationIndex` (`0..maxParentRotations`), `parentRotationId`,
   `activeParentSessionId`, and `parentRuntimeGeneration`. Historical
   `ParentPlanBinding` records retain immutable authoring-parent provenance.
2. **Explicit Electron-main UI authorization only (`manual_only`):** Every
   parent replacement requires an explicit, version-bound Electron-main
   (`ORKWORKS_OPEN_PLAN_TOKEN`) `rotateOrchestratorParent` operation. A live
   parent may commit an optional bounded `ParentHandoverV1` (≤ 8 KiB canonical
   JSON, ≤ 16 KiB envelope, SHA-256 over `orkworks.parent-handover.v1\n`,
   strictly untrusted advisory notes) and surface a rotation prompt, or the user
   may rotate a crashed/unresumable parent without a parent-authored handover.
   Automatic or parent-initiated self-rotation is prohibited.
3. **Atomic revocation, non-transferability, and permanent predecessor fencing:**
   Prior `RunPlanningBearer` credentials and any active `PlanExecutionGrant` are
   atomically revoked at quiescence/rotation and are **never** transferred or
   reactivated. Committing durable `replacement_reserved` before PTY spawn
   permanently fences all prior `parentSessionId`s from resuming as the run's
   parent, even after the replacement ends. Interrupted replacement launches
   recover to `blocked` and never auto-spawn duplicate parents.
4. **Immutable bootstrap and preserved run gates:** Replacement parents must
   launch with the exact unchanged `bootstrapConfigurationDigest` (changed
   bootstrap/goal/scope still requires a new UI-authorized run). Rotation
   preserves `stageContinueRequired`, retained blockers, interrupted
   allocations, pending clarifications, and live child report capabilities using
   the existing strict resume-state precedence; previously approved plans with
   unreserved tasks enter `awaiting_resume_approval` and require fresh
   exact-plan reapproval before further child launches. Terminal `complete` and
   `cancelled` runs remain absorbing.
5. **Monotonic `waitForRunEvent` cursor handoff:** `eventCursor` belongs to the
   run and never resets on rotation. Outstanding waits on the revoked bearer
   wake with `authority_revoked`; the replacement parent receives an
   authoritative run snapshot with `(snapshotRunVersion, snapshotEventCursor)`
   and uses standard `refresh_required` recovery if the 256-event ring wraps.

## Consequences

- Long-running orchestration runs gain an explicit, auditable recovery and
  fresh-context rotation path for the orchestrator parent without relaxing
  run-wide planning authority, bootstrap immutability, or exact-plan approval.
- Requiring explicit UI authorization (`manual_only`) keeps parent replacement
  strictly user-controlled, trading unattended stage-boundary parent rotation
  for a smaller trust boundary.
- Runtime implementation, storage schema updates, and `#740` adapter
  qualification for fresh-parent startup snapshots and cursor handoff remain
  gated on explicit owner acceptance of this ADR and its 12-oracle offline
  verification suite.
