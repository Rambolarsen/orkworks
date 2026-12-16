---
type: "Design"
title: "Bounded fresh-session continuation for orchestrated tasks"
description: "Proposed specification for rotating long-running ordinary and orchestrated child sessions to fresh native conversations via bounded handovers without weakening exact-plan, identity, or fencing guarantees."
tags: ["orkworks", "taskmaster", "orchestration", "continuation", "design"]
status: draft
workflow_status: proposed
---

# Bounded fresh-session continuation for orchestrated tasks

- Status: proposed specification and ADR amendment; **no runtime implementation or adapter launch approval**
- Date: 2026-12-16
- Tracking: [#3509](https://github.com/Rambolarsen/orkworks/issues/3509), under [#610](https://github.com/Rambolarsen/orkworks/issues/610) and [#738](https://github.com/Rambolarsen/orkworks/issues/738)
- Companion skill/evidence: [#3508](https://github.com/Rambolarsen/orkworks/issues/3508), [handing-off-sessions](https://github.com/Rambolarsen/orkworks/blob/main/skills/handing-off-sessions/SKILL.md)
- Related contracts: [Taskmaster spec](../../../specs/taskmaster.md), [ADR 0077](../../adr/0077-taskmaster-orchestrated-child-sessions.md), [ADR 0146](../../adr/0146-bounded-fresh-session-continuation.md), [orchestrator preparation](2026-10-04-orchestrator-preparation-design.md), [assignment evaluation](2026-10-04-assignment-evaluation-design.md), [role configuration](2026-10-04-agent-role-configuration-design.md), [session storage](../../../specs/session-storage.md)

## Outcome, authority, and scope

Long-running coding tasks accumulate conversational noise, dead ends, and prompt bloat even when the underlying worktree, plan, and objective are still coherent. Starting a fresh native conversation at a natural checkpoint with a short, structured handover preserves work context while discarding stale conversation context.

This document specifies **bounded fresh-session continuation** as a first-class, opt-in mechanism across two boundaries:

1. **Ordinary sessions:** a manual/assisted **"Continue in fresh session"** flow built on existing explicit Start authority, with no automatic rotation and no separate Taskmaster recommendation producer.
2. **Orchestrated child tasks (`#610` / `#738`):** bounded, opt-in rotation of a single logical child task attempt into a fresh native conversation at an agent-reported or user-requested checkpoint, preserving objective, assignment identity, exact approved plan, role/model configuration, worktree ownership, and evidence lineage.

This specification delivers a reviewed architecture contract and scoped follow-up work breakdown. It **does not** authorize runtime implementation, database migrations, endpoint activation, or coding-tool profile eligibility. Existing `#610`, `#738`, `#740`, and retired ordinary-recommendation (`#66`–`#69`) gates remain binding.

### Non-goals

- Automatic merges, code transfer between worktrees, or automated worktree cleanup.
- Arbitrary task decomposition, implicit retries after failure/cancellation, or unlimited continuation chaining.
- Automatic plan approvals, silent model/role/skill/permission changes, or bypassing exact-plan revision approval.
- Context surgery, raw transcript injection, or blind global `SessionStart` hook injection.
- Reopening the retired ordinary-session Taskmaster recommendation chain (`#66`–`#69`).
- OS-level process confinement, credential isolation, or hard token/cost ceilings.

### Separate follow-up (out of scope here)

**Fresh orchestrator-parent rotation** (durable run state as source of truth, parent session vs. run identity, pending clarifications/approvals, event cursor handoff, authority revocation, and safe parent replacement) is explicitly excluded from this slice. The accepted parent lifecycle in [ADR 0077](../../adr/0077-taskmaster-orchestrated-child-sessions.md) and [orchestrator preparation](2026-10-04-orchestrator-preparation-design.md) continues to require same-parent continuity and exact native resume. Parent replacement remains a separate future architecture and approval decision.

## Approaches considered

Two architectural choices shape this contract. Both were resolved with the owner before drafting.

### 1. Logical assignment identity across continuations

- **Option A (Chosen — Logical reservation + ordered continuation slots):** Keep **one logical task reservation (`reservationId`) and one frozen `assignmentTaskVersion`** for the entire logical attempt. Introduce an explicit ordered `continuationIndex` (`0` = initial launch, `1..N` = fresh continuations), where each slot has a distinct `continuationId`, OrkWorks `childSessionId`, `launchGeneration`, and native conversation ID. Logical `#742` report streams and `#744` evaluation identities remain anchored to the logical reservation, while each report/candidate version records immutable `(continuationIndex, childSessionId, launchGeneration)` producer provenance. Every session remains separately inspectable in the Sessions list and linked in a lineage chain.
- **Option B (Rejected — New reservation per continuation):** Allocate a fresh `reservationId` and `assignmentTaskVersion` for each rotation. This splits `#742` report streams and `#744` assignment evaluations across multiple reservations, forces multi-reservation aggregation, and blurs the boundary between a continuation and a retry or new task.

### 2. Predecessor quiescence gate for orchestrated children

- **Option A (Chosen — Two-mode gate: explicit user acknowledgement by default, with an opt-in exact-plan amendment for same-task continuation):** Default orchestrated rotation (`mode: "manual_only"`) preserves [ADR 0077](../../adr/0077-taskmaster-orchestrated-child-sessions.md)'s per-handoff explicit user quiescence acknowledgement. When the user explicitly approves an exact plan revision declaring `continuationPolicy.mode = "auto_on_terminal_checkpoint"` and `maxContinuations > 0`, same-task rotation may proceed automatically **only** after the predecessor child reaches an observed terminal process/PTY exit, its capabilities are atomically revoked, and a valid bounded handover is durably committed. This explicitly discloses that observed process exit is a coding-tool boundary, not OS proof of zero background descendants. Cross-task worktree reuse within a plan remains unchanged and always requires explicit user quiescence acknowledgement.
- **Option B (Rejected — Always require a per-rotation user quiescence click):** Safer against lingering background child processes, but prevents unattended mid-task rotation even when the user explicitly opted in via the exact plan.

## Identifiers, lineage, and state transitions

### Identity model

A fresh-session continuation is **neither** a new task, **nor** an implicit retry, **nor** a successful task result.

| Scope | Identifier | Stability across continuation | Purpose |
| --- | --- | --- | --- |
| Logical task attempt | `workspaceId`, `runId`, `planId`, `planRevision`, `taskId`, `reservationId`, `assignmentTaskVersion`, `configurationDigest` | **Invariant** | Anchors one approved attempt, exact configuration, and evaluation subject. |
| Continuation slot | `continuationIndex` (`0..maxContinuations`), `continuationId` | **New per rotation** | Orders fresh conversations within the logical attempt (`0` = initial launch). |
| Runtime session | `childSessionId`, `nativeSessionId` | **New per rotation** | Keeps each native conversation and OrkWorks session separately inspectable. |
| Active runtime instance | `sidecarGeneration`, `launchGeneration` | **New per launch or resume** | Fences authority on exact resume or sidecar restart within one `continuationIndex`. |

Exact native resume semantics are preserved unchanged:
- Resuming a specific `childSessionId` creates a new `launchGeneration` on the **same** `continuationIndex` and `childSessionId`.
- Once a successor continuation (`continuationIndex + 1`) is durably reserved, resuming any predecessor `childSessionId` (`<= continuationIndex`) is **permanently forbidden**, even after the successor ends.

### Continuation state machine

Within one logical reservation (`reservationId`), the continuation slot tracks an explicit closed state machine serialized with run/plan/task mutations:

| State | Meaning | Permitted transitions |
| --- | --- | --- |
| `active` | Current `continuationIndex` child is live with current-generation capabilities. | `handover_committed` (valid, schema-checked `ContinuationHandoverV1` durably committed via `requestContinuation` or UI); normal task completion/failure/cancellation. |
| `handover_committed` | Immutable `ContinuationHandoverV1` is durably stored and bound to `continuationIndex -> continuationIndex + 1` while the predecessor is still active or ending. | `quiescing` (predecessor exit observed + predecessor capabilities atomically revoked); `active` (user cancels a pending `manual_only` continuation before exit/reservation); `blocked` (plan revoked, conflict, or policy violation). |
| `quiescing` | Predecessor is observed terminal, all predecessor capabilities are revoked, and the committed handover is ready; awaiting gate satisfaction (`manual_only` user quiescence acknowledgement or `auto_on_terminal_checkpoint` policy revalidation). | `successor_reserved` (gate satisfied and atomic continuation reservation committed after fresh revalidation of grant, capacity, digests, and worktree ownership); `blocked` (plan revoked, conflict, or capacity/policy violation). |
| `successor_reserved` | Durable successor reservation exists for `continuationIndex + 1` pinned to the committed `handoverId`/`contentDigest`; predecessor resume is **permanently fenced**. No child PTY spawned yet. | `successor_active` (unique child metadata attached and PTY spawned with qualified handover delivery); `blocked` (interrupted/ambiguous launch recovery). |
| `successor_active` | Successor child (`continuationIndex + 1`) is live with fresh capabilities; becomes the new `active` slot. | Repeats up to `maxContinuations`, or ends normally under existing task result rules. |
| `blocked` | Ambiguous recovery, policy exhaustion, stale binding, or revoked plan halted continuation. | Resolved only through existing explicit UI/recovery-revision procedures; never auto-spawns. |

### Compatibility and migration impact

| Surface / Contract | Impact of bounded continuation | Backward compatibility |
| --- | --- | --- |
| `#741` Role configuration | `AssignmentConfiguration` gains optional `continuationPolicy` (default disabled, `maxContinuations: 0`). Existing configurations without it remain valid with continuation disabled. | Fully additive; existing configuration digests without `continuationPolicy` are unchanged. |
| `#742` Research reports | Version-2 report stream key anchors on `(workspaceId, runId, planId, planRevision, taskId, reservationId, configurationDigest)` so continuations share one logical report stream and its 8-version cap. Each report version records immutable `(continuationIndex, childSessionId, launchGeneration)` provenance. | Legacy v1 single-session streams remain valid and map cleanly as `continuationIndex = 0`; historical records are never rewritten. |
| `#743` Task-state evidence | `expectedTaskVersion` continues to compare live task CAS; `assignmentTaskVersion` remains frozen from the initial reservation (`continuationIndex = 0`). | Unchanged. |
| `#744` Assignment evaluation | `AssignmentIdentity` remains one logical child assignment (`reservationId` + `assignmentTaskVersion`). Each `AssignmentResultCandidate` and finalized result records producing `(continuationIndex, childSessionId, launchGeneration)`. The 32-candidate and 32-result-revision limits are shared across all continuations of the assignment. | Existing single-session evaluations retain `continuationIndex = 0` semantics; no historical identity rehashing. |
| `#745` Configuration learning | Evaluation outcomes attribute to the logical assignment. `continuationCount` is recorded as descriptive metadata only (like time/cost) and never automatically penalizes or promotes a role/skill. | Additive descriptive field only. |
| Replay, history, and SQLite session storage (`specs/session-storage.md`, `#1240`–`#1248`) | Each continuation is stored as an ordinary session row with its own replay log, activity history, and native resume metadata, plus an optional bounded `continuationLineage` object (`lineageId`, `predecessorSessionId`, `continuationIndex`, `handoverDigest`, `logicalReservationId?`). | Optional field; sessions without lineage remain identical. Retention/Forget protects referenced handover/lineage records while any retained consumer depends on them. |

## Minimal handover artifact contract

Grounded in the `#3508` trial ([handing-off-sessions](https://github.com/Rambolarsen/orkworks/blob/main/skills/handing-off-sessions/SKILL.md)), the handover carries **work context, not conversation context**. It is a compact, structured, untrusted-data snapshot bound by content digest to one exact transition.

### Canonical `ContinuationHandoverV1` record

| Field | Type / Bounds | Meaning |
| --- | --- | --- |
| `schemaVersion` | Integer `1` | Fixed v1 schema version. |
| `handoverId` | Bounded ID | Sidecar-assigned or validated unique identifier. |
| `sourceKind` | `"orchestrated_child"` \| `"ordinary_session"` | Distinguishes orchestrated task rotation from manual ordinary continuation. |
| `sourceBinding` | Object | Exact `workspaceId`, `predecessorSessionId`, `predecessorContinuationIndex`, `predecessorLaunchGeneration`, optional `(runId, planId, planRevision, taskId, reservationId, configurationDigest)`, exact `repositoryBindingDigest` and `sourceWorktreeBindingDigest`, and observed `branch`/`headCommit` (or `"unknown"`). |
| `checkpointReason` | `"natural_checkpoint"` \| `"user_requested"` \| `"advisory_context_pressure"` | Closed classification; never implies failure or completion. |
| `advisoryContextEvidence` | Optional object | Descriptive-only telemetry (e.g., reported context fill or turn count); never a mandatory trigger or authority. |
| `slots` | Object | Bounded structured fields matching `#3508`: `objectiveAndCriteria`, `completedVerified`, `decisions`, `triedAndFailed`, `verificationEvidence`, `blockersRemaining`, `nextSafeAction`, and `artifactReferences` (at most 32 repo-relative paths, PR/issue IDs, or server-artifact IDs). |
| `author` | `{"kind":"child"}` \| `{"kind":"user"}` | Sidecar-derived provenance; never caller-selected. |
| `contentDigest` | SHA-256 hex | Hash over `orkworks.continuation-handover.v1\n` (one literal LF) plus canonical JSON excluding `contentDigest`. |

### Bounds, retention, and redaction

- **Size limits:** Canonical `ContinuationHandoverV1` JSON is capped at **8 KiB**; the complete authenticated submission envelope is capped at **16 KiB**. Oversized submissions fail closed (`413`) without advancing state.
- **Redaction & content rules:** No raw transcripts, full prompts, credentials, session tokens, hidden reasoning, or raw command logs. Keep failed approaches and diagnostic evidence concise (`triedAndFailed`), preferring artifact references over restating files.
- **Retention & accounting:** In orchestrated runs, handover records count toward the existing **32 MiB** per-run metadata ceiling. Handover bytes are immutable once committed and retained while any linked session, report, evaluation, or active lineage references them; Forget/deletion obeys existing reference protection.

### Untrusted-data handling and qualified initial-context delivery

- **Not instruction authority:** A handover is untrusted reference data produced by a prior session or user note. It cannot widen permissions, modify the approved plan/role/model, approve commands, assert quiescence, or mark prior checks as passed without revalidation.
- **Exact successor binding:** The successor continuation reservation pins `handoverId` and `contentDigest`. Launch revalidates that the delivered bytes match the pinned digest.
- **Qualified delivery only:** Deliver the handover only through a **qualified initial-context delivery channel** for the target coding tool (a verified structured initial prompt or sidecar-verified reference framed explicitly as untrusted handover context). Raw transcript replay is never required, and blind global `SessionStart` hook injection is prohibited. Unqualified harnesses cannot enable orchestrated `auto_on_terminal_checkpoint`.

## Rotation eligibility, triggers, and policy bounds

### Natural checkpoints and initiation

- **Eligible checkpoints:** Coherent task boundaries (plan ready, implementation slice tested, PR opened, or documented milestone/blocker). Rotation must not interrupt an unrecorded mid-edit state silently.
- **Agent initiation:** A live orchestrated child may call a scoped `requestContinuation` operation using its current-generation capability, supplying the bounded handover and `checkpointReason`. Submitting a checkpoint does **not** self-spawn a successor; the sidecar validates policy, bounds, and state, then waits for predecessor exit and gate satisfaction.
- **User initiation:** The user may request continuation from the UI for an ordinary session or an orchestrated child at any time, optionally editing or supplying the handover note.
- **Context usage:** Context fill, conversation length, or compaction warnings are optional advisory evidence only—never a mandatory or sufficient trigger to rotate.

### Opt-in exact-plan policy (`continuationPolicy`)

For orchestrated tasks, continuation is **opt-in per task** inside the exact immutable plan revision reviewed and approved by Electron main:

```json
{
  "enabled": false,
  "mode": "manual_only",
  "maxContinuations": 0
}
```

- `enabled` defaults to `false`; `maxContinuations` defaults to `0` and is capped by a hard server ceiling of **4** per logical task (a lower plan, role, or verified adapter ceiling wins).
- Exhausting `maxContinuations` rejects further rotation requests (`409` / visible blocker) without wrapping, resetting, or creating a new task.
- Every live child and unattached continuation reservation counts toward the run's immutable live-child ceiling (`1..16`). Because the predecessor must be terminal before successor spawn, steady-state slot usage does not increase; an unattached reservation from an interrupted launch still occupies a slot until resolved.

### Separation from other lifecycle transitions

| Transition | Distinct rule |
| --- | --- |
| **Failure or blocker** | Failed, errored, or blocked tasks pause launches and require an approved recovery revision; they cannot rotate to bypass failure. |
| **Cancellation** | Cancelled tasks or stages revoke authority and cannot rotate. |
| **Retry** | A retry is a newly declared task in a newly approved plan revision, never a continuation. |
| **Exact native resume** | Resumes the same `childSessionId` and native conversation (`continuationIndex` unchanged, new `launchGeneration`). |
| **Scope, model, role, or worktree change** | Requires a newly approved exact plan revision; continuation preserves the immutable `configurationDigest` and worktree group. |

## Ordinary sessions: manual/assisted "Continue in fresh session"

Ordinary (non-orchestrated) sessions support a manual/assisted **"Continue in fresh session"** action:

1. From an active or ended ordinary session, the user invokes **"Continue in fresh session"**.
2. OrkWorks opens the existing Start/launch flow pre-populated with the session's workspace/worktree, harness, model, and an editable compact handover preview (seeded from the `#3508` handover note when present, or blank for user entry).
3. The user reviews/edits the handover, confirms or adjusts target settings, and explicitly clicks **Start** through the existing explicit Start authority (`POST /sessions` / Electron-authorized launch).
4. OrkWorks creates a new ordinary session with optional `continuationLineage` linking back to `predecessorSessionId` and `handoverDigest`.

This flow adds **no** automatic rotation, **no** background polling trigger, **no** orchestration grant, and **no** Taskmaster recommendation producer. The retired ordinary-session recommendation chain (`#66`–`#69`) remains closed.

## Approval, admission, quiescence, recovery, and fencing

### Version-bound admission and serialization

Every continuation transition serializes against run/plan/task mutations, capability revocation, workspace switches, and sidecar generation checks:

1. Authenticate the caller (current-generation child capability for agent checkpoint, or Electron-main `ORKWORKS_OPEN_PLAN_TOKEN` UI authority for manual approval/quiescence).
2. Check rate/request bounds and idempotency key `(reservationId, continuationIndex, operation, requestFingerprint)` before CAS.
3. Revalidate run state, active `PlanExecutionGrant` (for orchestrated auto-rotation), exact `workspaceId`/`repositoryBindingDigest`/`sourceWorktreeBindingDigest`, immutable `configurationDigest`, `continuationIndex < maxContinuations`, and live-child capacity.
4. Commit state transitions and authority fencing atomically before any PTY spawn.

### Predecessor quiescence and exclusive worktree ownership

- **`manual_only` (default):** Requires observed terminal exit of the predecessor child, atomic revocation of all predecessor capabilities, and an explicit Electron-main-authorized user quiescence acknowledgement before reserving the successor continuation.
- **`auto_on_terminal_checkpoint` (opt-in exact-plan amendment):** Permitted **only** when the approved exact plan revision explicitly opted in for that task, the active predecessor committed a valid bounded handover, the sidecar observed the predecessor child's terminal process/PTY exit, and all predecessor capabilities are atomically revoked.
  - **Explicit boundary disclosure:** Observed process exit is a coding-tool/runtime boundary, not OS proof that no detached background descendant still touches the worktree. UI plan approval must disclose this limitation before enabling `auto_on_terminal_checkpoint`.
  - **Cross-task reuse unchanged:** Reusing a worktree group across different tasks in a plan still requires a terminal predecessor and explicit user quiescence acknowledgement per [ADR 0077](../../adr/0077-taskmaster-orchestrated-child-sessions.md).

### Durable reservation, crash recovery, idempotency, and predecessor fencing

- **Reserve before spawn:** Persist the durable successor continuation reservation `(reservationId, continuationIndex + 1, continuationId, handoverId, handoverDigest, configurationDigest)` in `successor_reserved` state before creating child metadata or spawning a PTY.
- **Permanent predecessor fencing:** Committing `successor_reserved` atomically and permanently revokes all predecessor capabilities and sets `predecessorResumeForbidden = true` for every `index <= continuationIndex`. Even after the successor ends, predecessor resume remains permanently denied.
- **Crash and interrupted-launch recovery:** On sidecar restart, attach an existing child **only** when durable records prove exact `(reservationId, continuationIndex, continuationId, configurationDigest)` attachment. If a `successor_reserved` record has no verified child attachment or ambiguous runtime state, transition the task/run to `blocked` and retain the reservation slot; never guess by worktree/timestamp or auto-spawn a duplicate child.
- **Idempotency:** Exact retries of a committed checkpoint or continuation reservation return the stored durable receipt (`200`) without creating a second continuation or advancing counters; differing payloads under the same key fail closed (`409`).

## Evidence applicability and model-free oracles

### Evidence and dependency rules

- **Retained prior evidence:** Accepted `#742` research reports and `#744` immutable artifacts produced by earlier continuations remain durable historical evidence of the logical assignment.
- **Pending candidates superseded:** Any unfinalized path-backed `#744` result candidate from a predecessor continuation is superseded on rotation (matching existing resume semantics); the successor must submit a fresh candidate for finalization.
- **Stale predecessor isolation:** Late or replayed reports, candidates, or checkpoints from a fenced predecessor fail authentication/generation checks (`401`/`409`) and never mutate successor state or report heads.
- **No implicit dependency advancement:** Neither committing a handover nor observing predecessor terminal exit marks the task complete or unlocks downstream dependencies. Dependencies advance **only** under the existing explicit version-bound parent coordination result contract.

### Model-free verification oracles

Before any implementation qualification, deterministic offline fixtures must verify these positive and negative cases:

| Case | Setup / Stimulus | Required outcome |
| --- | --- | --- |
| **Positive: manual orchestrated continuation** | `mode: manual_only`, `maxContinuations: 2`, valid handover committed, predecessor exits, user acknowledges quiescence. | Successor `continuationIndex = 1` reserved and launched with pinned `handoverDigest`; predecessor resume permanently denied; `reservationId` and `assignmentTaskVersion` unchanged. |
| **Positive: opt-in auto continuation** | `mode: auto_on_terminal_checkpoint`, `maxContinuations: 2`, qualified adapter, valid handover committed, predecessor exits cleanly. | Predecessor capabilities revoked; successor `continuationIndex = 1` reserved and launched automatically with pinned `handoverDigest`; no dependency advanced. |
| **Positive: ordinary fresh continuation** | User invokes "Continue in fresh session" on ordinary session, edits handover, clicks Start. | New ordinary session starts via explicit Start with `continuationLineage`; no orchestration run, grant, or Taskmaster recommendation created. |
| **Negative: stale checkpoint** | Predecessor submits checkpoint with outdated `expectedTaskVersion` or superseded `launchGeneration`. | Rejected (`409`/`401`); no state transition, no handover committed, no successor reserved. |
| **Negative: duplicate continuation request** | Exact retry of already-committed checkpoint or reservation; vs. conflicting payload for same `continuationIndex`. | Exact retry returns stored receipt (`200`) with zero duplicate spawns; conflicting payload rejected (`409`). |
| **Negative: missing or conflicting ownership** | Worktree binding digest mismatch, foreign workspace, or predecessor still live when reservation is attempted. | Fails closed; reservation denied; no worktree mutation or spawn. |
| **Negative: capacity or continuation-cap exhaustion** | `continuationIndex == maxContinuations`, or run live-child ceiling reached by unattached reservations/other live children. | Rejected with visible blocker; counter never wraps; no successor spawned. |
| **Negative: plan revocation / cancellation** | Plan grant paused/revoked or run cancelled after handover commit but before `successor_reserved`. | Reservation denied; continuation transitions to `blocked`/stopped; handover retained as history only. |
| **Negative: crash recovery after reservation** | Sidecar restarts while slot is `successor_reserved` with no verified child attachment. | Recovery retains slot in `blocked` state consuming capacity; never auto-spawns a second child or guesses attachment from worktree/timestamp. |
| **Negative: stale predecessor report** | Fenced predecessor attempts to submit a `#742` report or `#744` candidate after `successor_reserved`. | Rejected (`401`/`409`); successor state, report head, and result head remain untouched. |
| **Negative: forbidden predecessor resume** | User or caller attempts exact resume of `continuationIndex = 0` after `continuationIndex = 1` is reserved (including after successor exits). | Permanently denied; predecessor cannot regain capabilities or worktree ownership. |

## Reuse, UI projection, tool-profile evidence, and follow-up breakdown

### Runtime reuse and UI projection

- **Runtime reuse:** Continuations reuse the existing ordinary session runtime (`POST /sessions` lifecycle, runtime-owned PTYs per ADR 0022, workspace metadata lease per ADR 0052) and qualified initial prompt delivery. No child sidecars or second selected terminal are introduced.
- **UI/lineage projection:** Preserves the fixed desktop shell (ADR 0078: single selected terminal, no tab bar). Each continuation appears as a normal inspectable session row in the Sessions list with a compact lineage indicator; Session Details and the Orchestrator hierarchy view display the ordered continuation chain (`0 -> 1 -> ...`), pinned handover summary/digest, and active vs. fenced predecessor status.

### Required coding-tool profile evidence (`#740`)

Before enabling orchestrated `auto_on_terminal_checkpoint` for any coding tool, exact version/profile evidence under `#740` must qualify:
1. Reliable delivery of the framed, digest-bound initial handover context to a fresh native conversation without raw transcript injection or blind global hooks.
2. Reliable observation of terminal process/PTY exit for that coding tool on the target platform.
3. Unqualified adapters remain restricted to ordinary manual Start (or blocked for orchestrated auto-rotation) without silent fallback.

### Scoped follow-up work (create only after spec/ADR acceptance)

1. **Ordinary "Continue in fresh session" UI & lineage flow:** Add optional `continuationLineage` metadata and the manual Start-backed UI flow for ordinary sessions (no orchestration authority).
2. **Orchestrated continuation records, fencing, and model-free oracle suite:** Implement durable `ContinuationHandoverV1`, continuation slot state machine, permanent predecessor fencing, and offline deterministic tests for all 11 oracle cases above.
3. **`#742` / `#744` stream & evaluation provenance extension:** Extend report stream keys and candidate/result provenance to carry `(continuationIndex, childSessionId, launchGeneration)` while preserving v1 backward compatibility.
4. **Adapter initial-context delivery qualification (`#740`):** Qualify digest-bound initial handover delivery and terminal-exit observation per target coding tool/version.
5. **Orchestrator-parent rotation (separate architecture spec):** Independently design and review durable run-state handoff, pending clarification/approval continuity, event cursor transfer, and parent replacement authority.
