---
type: "Architecture Decision"
title: "ADR 0146: Bounded fresh-session continuation for orchestrated tasks"
description: "Architecture decision record: ADR 0146: Bounded fresh-session continuation for orchestrated tasks."
tags: ["orkworks", "architecture", "taskmaster", "orchestration"]
status: draft
---

# ADR 0146: Bounded fresh-session continuation for orchestrated tasks

- Status: proposed; runtime implementation remains gated
- Deciders: owner
- Date: 2026-12-16
- Tracking: [#3509](https://github.com/Rambolarsen/orkworks/issues/3509), under [#610](https://github.com/Rambolarsen/orkworks/issues/610) and [#738](https://github.com/Rambolarsen/orkworks/issues/738)
- Companion evidence: [#3508](https://github.com/Rambolarsen/orkworks/issues/3508)
- Extends: [ADR 0077](0077-taskmaster-orchestrated-child-sessions.md) (baseline remains in force; not superseded)

## Context

[ADR 0077](0077-taskmaster-orchestrated-child-sessions.md) and the
[orchestrator preparation contract](../superpowers/specs/2026-10-04-orchestrator-preparation-design.md)
bind one launch reservation per declared task, require a terminal predecessor
plus explicit user quiescence acknowledgement for dependent worktree reuse,
and keep exact native resume bound to the same `childSessionId`.

In practice, long-running tasks often benefit from rotating to a **fresh native
conversation** at a coherent checkpoint using a short, structured handover
([#3508](https://github.com/Rambolarsen/orkworks/issues/3508),
[handing-off-sessions](https://github.com/Rambolarsen/orkworks/blob/main/skills/handing-off-sessions/SKILL.md)) rather than
relying solely on in-conversation compaction. Without a first-class continuation
contract, rotating mid-task either forces a fake retry/new task (splitting
`#742`/`#744` assignment identity) or risks bypassing exact-plan approval,
quiescence, and predecessor fencing.

## Decision

Introduce **bounded fresh-session continuation** as defined in the
[bounded fresh-session continuation design](../superpowers/specs/2026-12-16-bounded-fresh-session-continuation-design.md):

1. **One logical attempt with ordered continuation slots:** Preserve one logical
   task reservation (`reservationId`) and frozen `assignmentTaskVersion` across
   rotations. Assign each fresh native conversation an ordered
   `continuationIndex` (`0` = initial launch, `1..maxContinuations`), a distinct
   `continuationId`, a distinct OrkWorks `childSessionId`, and a distinct
   `launchGeneration`. `#742` report streams and `#744` `AssignmentIdentity`
   stay anchored to the logical reservation while recording
   `(continuationIndex, childSessionId, launchGeneration)` as immutable producer
   provenance.
2. **Compact, digest-bound handover artifact (`ContinuationHandoverV1`):** Carry
   structured work context (≤ 8 KiB canonical JSON, ≤ 16 KiB envelope, SHA-256
   digest over `orkworks.continuation-handover.v1\n`), treated strictly as
   untrusted data—never instruction authority or approval. Deliver only through
   a qualified initial-context delivery channel; no raw transcript injection or
   blind global `SessionStart` hooks.
3. **Two-mode quiescence gate for orchestrated children:**
   - Default (`mode: "manual_only"`): preserves ADR 0077's explicit user
     quiescence acknowledgement after observed predecessor exit and capability
     revocation.
   - Opt-in exact-plan amendment (`mode: "auto_on_terminal_checkpoint"`,
     `maxContinuations` 1–4, default `0`): when explicitly approved in the exact
     immutable plan revision, same-task continuation may reserve and launch the
     successor automatically once the active predecessor commits a valid bounded
     handover, reaches an observed terminal process/PTY exit, and has all
     capabilities atomically revoked. Plan approval must explicitly disclose
     that observed exit is a coding-tool boundary, not OS proof of zero
     background descendants. Cross-task worktree reuse continues to require
     explicit user quiescence acknowledgement.
4. **Durable reservation and permanent predecessor fencing:** Persist the
   successor continuation reservation before child spawn. Committing that
   reservation permanently revokes all predecessor capabilities and permanently
   denies predecessor resume (even after the successor ends). Interrupted
   launches recover to `blocked` and never auto-spawn duplicates.
5. **No implicit retries or dependency advancement:** Continuation is distinct
   from failure, cancellation, retry, exact resume, and scope/model/role
   changes. Handover commits and predecessor exits never advance task
   dependencies.
6. **Ordinary sessions stay manual:** Ordinary sessions may offer a manual
   *"Continue in fresh session"* UI flow using existing explicit Start authority
   and optional lineage metadata, with no automatic rotation and no Taskmaster
   recommendation producer (preserving the retired `#66`–`#69` chain).
7. **Parent rotation stays separate:** Fresh orchestrator-parent rotation
   remains outside this ADR and is specified separately in
   [ADR 0147](0147-bounded-orchestrator-parent-rotation.md)
   ([#3534](https://github.com/Rambolarsen/orkworks/issues/3534)); ADR 0077's
   same-parent continuity baseline remains binding until ADR 0147 is accepted.

## Consequences

- Long-running orchestrated tasks gain an explicit, auditable fresh-context
  rotation path without breaking one-attempt semantics, exact-plan approval, or
  the fixed desktop shell.
- `#742` report streams and `#744` evaluation records require an additive v2
  provenance extension (`continuationIndex` alongside `childSessionId` and
  `launchGeneration`), while legacy single-session v1 records remain valid as
  `continuationIndex = 0`.
- Opt-in `auto_on_terminal_checkpoint` explicitly trades per-rotation user
  quiescence clicks for unattended mid-task rotation under a disclosed
  coding-tool-exit boundary rather than OS confinement.
- Runtime implementation, storage changes, and `#740` adapter initial-context
  delivery qualification remain gated on owner acceptance of this ADR and
  separately scoped follow-up plans.
- Proposed cross-tool failover after a direct usage cap (switching coding tool
  under an explicit digest-bound `FailoverGrantV1` and verified destination
  receipt) is specified separately in
  [ADR 0160](0160-gated-orchestrator-cross-tool-failover.md)
  ([#3881](https://github.com/Rambolarsen/orkworks/issues/3881)); this ADR's
  same-configuration baseline remains binding until ADR 0160 is accepted.
