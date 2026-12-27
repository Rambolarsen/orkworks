---
type: "Design"
title: "Gated orchestrator cross-tool failover on verified handover and explicit grants"
description: "Proposed authority, state machine, grant schema, receipt verification, and fault-injection oracles for cross-tool orchestrator failover after direct usage-limit caps under #3881."
tags: ["orkworks", "taskmaster", "orchestration", "failover", "design"]
status: draft
workflow_status: proposed
---

# Gated orchestrator cross-tool failover on verified handover and explicit grants

- Status: proposed architecture and authority review; **live dispatch remains disabled**
- Date: 2026-12-27
- Tracking: [#3881](https://github.com/Rambolarsen/orkworks/issues/3881), parent [#3876](https://github.com/Rambolarsen/orkworks/issues/3876)
- Related contracts: [ADR 0160](../../adr/0160-gated-orchestrator-cross-tool-failover.md), [ADR 0146](../../adr/0146-bounded-fresh-session-continuation.md), [ADR 0077](../../adr/0077-taskmaster-orchestrated-child-sessions.md), [bounded fresh-session continuation design](2026-12-16-bounded-fresh-session-continuation-design.md), [continuation provenance contracts](2026-12-16-continuation-provenance-contracts-design.md), [manual worktree transfer](../../agents/runtime-contracts.md#manual-worktree-transfer)
- Prerequisite evidence: [#3533](https://github.com/Rambolarsen/orkworks/issues/3533) ([continuation handover qualification](../../validation/continuation-handover-qualification.md)), [#3877](https://github.com/Rambolarsen/orkworks/issues/3877) (PRs `#3883`, `#3900`, `#3902`, `#3932`), [#3878](https://github.com/Rambolarsen/orkworks/issues/3878) (PRs `#3888`, `#3894`, `#3896`, `#3972`), [#3879](https://github.com/Rambolarsen/orkworks/issues/3879) (PRs `#3915`, `#3927`)

## Outcome, authority, and pass condition

When an orchestrated child coding tool hits a real usage cap mid-task,
OrkWorks must pause dispatch immediately, require a concrete reviewed handover
and an explicit, narrow failover grant before switching to another qualified
coding tool, verify that the destination actually received the handover, and
stop safely with visible recovery on any fault without creating an automatic
tool-switch loop.

**Pass condition for this design slice:** the authority change over
[ADR 0146](../../adr/0146-bounded-fresh-session-continuation.md) is written,
reviewed, and accepted before any failover implementation or live dispatch
activation begins.

### Non-goals and binding gates

- Does **not** enable live orchestrator dispatch or expand `#610`/`#738`
  runtime launch authority.
- Does **not** allow blanket pre-cap automatic tool switching without a
  reviewed handover digest.
- Does **not** transfer source coding-tool credentials, environment tokens, or
  unapproved permissions to the destination tool.
- Does **not** relax `#740`/`#3533` per-tool/version qualification or
  [ADR 0077](../../adr/0077-taskmaster-orchestrated-child-sessions.md)
  exact-plan approval, worktree preservation, or no-auto-integration rules.

## Behavioral acceptance criteria

```gherkin
Feature: Gated orchestrator cross-tool failover on usage cap

  Scenario: Direct usage cap pauses dispatch and requires an explicit grant
    Given an active orchestrated child task running on Codex with no failover grant
    When the sidecar observes direct own-session usage-limit evidence for that child
    Then further dispatch for the logical attempt pauses in paused_on_cap
    And no destination session is spawned until a valid FailoverGrantV1 is issued

  Scenario: Inherited or stale capacity hints do not trigger failover
    Given an active orchestrated child task running on Codex
    When only an inherited peer cap hint, stale latch, or pending capacity recheck is present
    Then the logical attempt does not enter failover or consume any grant

  Scenario: Verified failover grant and destination receipt complete takeover
    Given a paused_on_cap Codex child with a committed ContinuationHandoverV1
    And Codex has exited with capabilities revoked and unchanged worktree ownership
    And an active FailoverGrantV1 matches task, workspace, Claude destination, reviewed digest, and budget
    When the sidecar reserves failover, launches Claude, and verifies destination receipt
    Then the logical attempt transitions to successor_active on continuationIndex + 1
    And logical task identity, lineage, remaining budgets, and retry limits are preserved
    And the Codex predecessor is permanently fenced from resume and reports

  Scenario: Revoked grant or changed handover digest fails closed
    Given a paused_on_cap task with a FailoverGrantV1 bound to digest D1
    When the grant is revoked or the committed handover changes to digest D2
    Then failover reservation fails with 409 Conflict
    And no destination session is spawned and visible manual recovery is surfaced

  Scenario: Both tools capped or already-visited destination stops without looping
    Given a paused_on_cap Codex child whose grant targets Claude Code
    When fresh capacity recheck shows Claude Code is capped, disabled, checking capacity, or already visited in this attempt
    Then failover stops safely in blocked with visible manual recovery
    And no automatic tool-switch loop or fallback spawn occurs

  Scenario: Missing destination receipt or crash before receipt does not mark takeover successful
    Given a failover reservation that launched Claude Code and sent the framed handover
    When the receipt deadline expires or the sidecar crashes before verified destination receipt
    Then the logical attempt enters or recovers to blocked rather than successor_active
    And the worktree and uncommitted edits remain untouched
    And the predecessor remains permanently fenced with zero automatic relaunch

  Scenario: Replayed cap, grant, or receipt events across restart deduplicate cleanly
    Given a durably persisted failover transition and idempotency receipt
    When the sidecar restarts and receives an exact duplicate event
    Then the stored durable receipt is returned with zero duplicate spawns
    And a conflicting payload under the same idempotency key fails with 409 Conflict
```

## Cap evidence classification and dispatch pause

The failover controller reuses the existing session capacity model
(`crates/orkworksd/src/capacity_state.rs` and
`crates/orkworksd/src/session_types.rs`) and accepts **only direct own-session
evidence** as a cap trigger:

| Signal | Required fields | Failover action |
| --- | --- | --- |
| **Direct own-session cap** | `atUsageLimit == true`, `usageLimitInherited != Some(true)`, `capacityCheckPending != Some(true)`, non-empty `usageLimitLatchedAt` within freshness window, and own-session `usageLimitEvidence` provenance (or verified terminal-exit cap record from the same `launchGeneration`). | Immediately transition `Active`/`SuccessorActive` → `PausedOnCap`; pause new dispatch for the logical attempt and request fresh capacity/ownership verification. |
| **Inherited peer cap hint** | `usageLimitInherited == Some(true)` (sibling session hit limit). | **Never** pauses into failover or consumes a grant; surfaces advisory warning only. |
| **Pending recheck / stale latch** | `capacityCheckPending == Some(true)` or `usageLimitLatchedAt` older than the freshness cutoff or from a superseded `launchGeneration`. | **Never** triggers failover; awaits fresh observation or manual operator action. |
| **Advisory `capacityHints`** | Free-form Peon/model hints without own-session latch. | Descriptive only; zero dispatch or failover authority. |

### Mandatory pre-transfer recheck

Before reserving a failover transition (`Quiescing` → `FailoverReserved`), the
sidecar atomically rechecks under the serialized workspace/run lock:

1. **Source state:** source session has observed terminal exit, zero active
   capabilities, and direct cap evidence bound to its final `launchGeneration`.
2. **Destination capacity & qualification:** destination coding tool is
   enabled, detected, carries verified `#740`/`#3533` initial-handover and
   terminal-exit evidence, and has **no** active cap, disabled state, or
   `checking_capacity` state.
3. **Ownership & bindings:** `workspaceId`, `repositoryBindingDigest`,
   `sourceWorktreeBindingDigest`, branch/HEAD expectation (when pinned), and
   exclusive worktree custody match with no competing live session or cleanup
   job (matching [manual worktree transfer](../../agents/runtime-contracts.md#manual-worktree-transfer)).
4. **Loop & budget guards:** destination `harnessId` is **not** in
   `visitedHarnesses` for this logical attempt, `failoverCount < maxFailoverTransfers`,
   `continuationIndex < effectiveMaxContinuations <= 4`, and live-child capacity
   (`1..=16`) has room.

## Explicit failover grant contract (`FailoverGrantV1`)

Without a valid `FailoverGrantV1`, a `PausedOnCap` task remains paused for
manual review. Only Electron-main UI authority (`ORKWORKS_OPEN_PLAN_TOKEN`) may
issue or revoke a grant; child capabilities, parent planning bearers, and
handover notes cannot mint, extend, or reuse grants.

```json
{
  "schemaVersion": 1,
  "grantId": "fg-01J...",
  "workspaceId": "ws-canonical-id",
  "runId": "run-1",
  "planId": "plan-1",
  "planRevision": 3,
  "taskId": "task-1",
  "reservationId": "res-1",
  "sourceContinuationIndex": 0,
  "sourceHarnessId": "codex",
  "sourceConfigurationDigest": "<sha256>",
  "destinationHarnessId": "claude-code",
  "destinationConfigurationDigest": "<sha256>",
  "reviewedHandoverId": "ho-1",
  "reviewedHandoverDigest": "<sha256-over-orkworks.continuation-handover.v1>",
  "remainingContinuationBudget": 2,
  "remainingRetryLimit": 0,
  "maxFailoverTransfers": 1,
  "issuedAt": "2026-12-27T08:00:00Z",
  "expiresAt": "2026-12-27T08:15:00Z",
  "grantDigest": "<sha256-over-orkworks.failover-grant.v1>"
}
```

### Grant invariants and security boundaries

- **Exact scope binding:** every field above is verified before reservation.
  Mismatch on task, workspace, destination, `reviewedHandoverDigest`, or budget
  fails closed (`409 Conflict`) without consuming the grant or spawning.
- **Single-use & bounded TTL:** a grant covers exactly one transition
  (`sourceContinuationIndex -> sourceContinuationIndex + 1`) and expires after
  a bounded TTL (default 15 minutes, max 60 minutes).
- **Immediate revocation:** explicit UI revocation, plan grant revocation, run
  cancellation, workspace switch, or sidecar restart revokes unconsumed grants.
  Consumed grants remain immutable audit records.
- **No credential transfer:** destination launch constructs a clean harness
  environment using only the destination coding tool's independently verified
  host installation and login. Source API keys, session tokens, env vars, and
  child bearer capabilities are never copied.
- **No permission expansion:** `destinationConfigurationDigest` must resolve to
  a role profile whose declared permissions and `#740` guardrails are a subset
  of (or equal to) the approved task role; wider profiles fail closed (`400`/`409`).
- **Untrusted handover context:** the handover payload (`ContinuationHandoverV1`,
  ≤ 8 KiB canonical JSON / ≤ 16 KiB envelope, framed with
  `orkworks.continuation-handover.v1\n` digest header) is delivered strictly as
  untrusted work context. It cannot alter the grant, skip rechecks, or advance
  task dependencies.

## Logical identity, provenance, and failover state machine

### Preserved identity and additive configuration transition

All ADR 0146 invariant identifiers (`workspaceId`, `runId`, `planId`,
`planRevision`, `taskId`, `reservationId`, `assignmentTaskVersion`) remain
unchanged across failover. The successor slot (`continuationIndex + 1`) records
an additive `ConfigurationTransition`:

| Field | Meaning |
| --- | --- |
| `fromHarnessId`, `toHarnessId` | Distinct source and destination coding tools (`fromHarnessId != toHarnessId`). |
| `fromConfigurationDigest`, `toConfigurationDigest` | Exact immutable role/model/skill digests before and after failover. |
| `failoverGrantId`, `grantDigest` | Exact consumed `FailoverGrantV1` identity and digest. |
| `capEvidenceDigest` | Sanitized digest of the direct own-session cap observation that triggered `paused_on_cap`. |

`#742` report streams and `#744` evaluation candidates remain anchored to the
logical `reservationId` and record `(continuationIndex, childSessionId,
launchGeneration, configurationDigest)` as immutable producer provenance; prior
continuation records are never rewritten, and pending unfinalized candidates
from the capped predecessor are superseded on failover reservation.

### Failover state machine (extends ADR 0146)

| State | Meaning | Permitted transitions |
| --- | --- | --- |
| `active` / `successor_active` | Current slot is live with current-generation capabilities. | `paused_on_cap` (direct own-session cap evidence observed); normal ADR 0146 transitions. |
| `paused_on_cap` | Dispatch paused due to direct cap evidence; awaiting handover commit and valid `FailoverGrantV1` (or manual recovery/cancellation). | `handover_committed` (bounded `ContinuationHandoverV1` committed); `blocked` (plan revoked/cancelled). |
| `handover_committed` | Immutable handover stored; awaiting predecessor terminal exit and capability revocation. | `quiescing` (predecessor exit observed + capabilities atomically revoked); `blocked` (revocation/conflict). |
| `quiescing` | Predecessor terminal and revoked; awaiting valid `FailoverGrantV1` + mandatory pre-transfer recheck. | `failover_reserved` (valid grant + clean recheck committed atomically); `blocked` (revoked grant, changed digest, destination capped/visited, ownership drift, or budget exhausted). |
| `failover_reserved` | Durable failover reservation, grant consumption, and permanent predecessor fencing persisted before spawn. No destination PTY exists yet. | `awaiting_destination_receipt` (destination PTY spawned and framed handover delivered); `blocked(InterruptedFailoverRecovery)` (spawn error or crash/restart before spawn confirmation). |
| `awaiting_destination_receipt` | Destination PTY is running and framed handover was sent, but takeover is **not yet marked successful**. | `successor_active` (verified destination receipt matches exact reservation, `continuationIndex`, `continuationId`, `handoverDigest`, and `destinationConfigurationDigest` before deadline); `blocked(FailoverReceiptTimeout \| DestinationDeliveryFailed \| InterruptedFailoverRecovery)` (deadline expiry, mid-paste exit, or sidecar restart before receipt). |
| `blocked(...)` | Safe terminal halt for the failover transition with explicit structured recovery reason. | Resolved only through explicit UI/recovery-revision action; never auto-spawns, never retries automatically, and never un-fences a fenced predecessor. |

### Verified destination receipt contract

A session-created event or live PTY PID alone is **insufficient** to mark
takeover successful. Transitioning `awaiting_destination_receipt` →
`successor_active` requires a verified `DestinationReceiptV1` bound to:

- exact `(reservationId, continuationIndex, continuationId, childSessionId, launchGeneration)`
- exact `handoverId` and `handoverDigest` matching the committed handover and `FailoverGrantV1`
- exact `destinationHarnessId` and `destinationConfigurationDigest`
- qualified delivery confirmation from the destination adapter/runtime channel
  (framed bracketed-paste / initial-context commit completion plus verified
  child receipt or qualified post-delivery settle proof per `#3533`, before the
  bounded `receiptDeadline`, default 30 s).

If the destination exits mid-paste, fails startup, or misses `receiptDeadline`,
the controller records `blocked(...)`, preserves the worktree and all edits,
keeps the predecessor fenced, and surfaces manual recovery options.

### Durable persistence and restart-safe deduplication

Every state transition (`PausedOnCap`, `HandoverCommitted`, `Quiescing`,
`FailoverReserved`, `AwaitingDestinationReceipt`, `SuccessorActive`, `Blocked`)
and every idempotency slot key
`(reservationId, continuationIndex, FailoverOperation, requestFingerprint)` is
persisted atomically (fsynced temp-rename or SQLite transaction inside the
workspace metadata store) **before** external side effects (PTY spawn or prompt
delivery):

- **Exact retry across restart:** returns the stored durable receipt (`200`)
  with zero duplicate spawns or counter increments.
- **Conflicting payload under same key:** fails closed (`409 Conflict`).
- **Restart in `failover_reserved` or `awaiting_destination_receipt`:**
  recovers strictly to `blocked(InterruptedFailoverRecovery)`, retains the
  occupied capacity slot, preserves the worktree, keeps the predecessor fenced,
  and never auto-spawns a replacement.

## Model-free verification oracles (required before live dispatch)

Deterministic offline fixtures (zero live credentials or paid provider runs)
must verify all 12 cases before Slice 3 or any live activation:

| # | Case | Stimulus | Required outcome |
| --- | --- | --- | --- |
| 1 | Direct cap vs. inherited/stale hints | Direct own-session cap vs. `usageLimitInherited = true`, `capacityCheckPending = true`, and stale latch. | Only direct cap pauses into `paused_on_cap`; inherited/stale/pending hints leave state unchanged and consume no grant. |
| 2 | Missing grant | Capped task reaches `quiescing` with no `FailoverGrantV1`. | Stops for manual review; zero spawn. |
| 3 | Valid failover end-to-end | Valid grant + clean recheck + verified `DestinationReceiptV1`. | Reaches `successor_active`, preserves `reservationId`/`assignmentTaskVersion`/remaining budgets/retry limits, records `configurationTransition`, and permanently fences predecessor. |
| 4 | Revoked grant | Grant revoked explicitly or via plan/run cancellation before reservation. | Fails closed (`409`); transitions to `blocked`; zero spawn. |
| 5 | Changed handover digest | Handover modified after grant issuance (`digest D2 != D1`). | Fails closed (`409`); grant rejected; zero spawn. |
| 6 | Both tools capped | Destination reports direct cap, disabled, or `checking_capacity` at pre-transfer recheck. | Transitions to `blocked(DestinationUnavailableOrCapped)`; visible recovery; zero spawn and zero retry loop. |
| 7 | Tool-switch loop prevention | Second failover attempts to return to an already-visited harness (e.g., `codex -> claude-code -> codex`) or exceeds `maxFailoverTransfers`. | Fails closed (`409` / `blocked`); strictly acyclic `visitedHarnesses`; zero ping-pong loop. |
| 8 | Receipt timeout | Destination spawns but fails to emit verified `DestinationReceiptV1` before deadline. | Transitions to `blocked(FailoverReceiptTimeout)`; takeover NOT marked successful; worktree preserved; predecessor stays fenced. |
| 9 | Mid-paste delivery failure | Destination exits mid-paste before verified receipt. | Transitions to `blocked(DestinationDeliveryFailed)`; zero automatic retry; worktree edits preserved; predecessor stays fenced. |
| 10 | Crash and restart recovery | Simulated crash/restart in `failover_reserved` and in `awaiting_destination_receipt` after durable journal write. | Restores durable state and settles to `blocked(InterruptedFailoverRecovery)` retaining slot occupancy; zero duplicate spawn; predecessor stays fenced. |
| 11 | Duplicate events across restart | Exact replay of cap, handover commit, grant reservation, and receipt events before and after restart; plus conflicting payload on same key. | Exact replay returns stored durable receipt (`200`) with zero duplicate spawns; conflicting payload rejected (`409`). |
| 12 | Credential, permission, and ownership boundary | Grant with wider destination role permissions, unqualified `#740` destination adapter, source credential payload, or drifted worktree binding/live predecessor. | Fails closed (`400`/`409`); zero credential forwarding, zero permission expansion, zero worktree mutation or spawn. |
