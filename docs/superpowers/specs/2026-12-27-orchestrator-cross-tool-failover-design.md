---
type: "Design"
title: "Gated orchestrator cross-tool failover on verified handover and explicit grants"
description: "Proposed authority, state machine, grant schema, provenance compatibility, receipt verification, and fault-injection oracles for cross-tool orchestrator failover after direct usage-limit caps under #3881."
tags: ["orkworks", "taskmaster", "orchestration", "failover", "design"]
status: stable
workflow_status: accepted
---

# Gated orchestrator cross-tool failover on verified handover and explicit grants

- Status: accepted on 2026-12-27 (ADR 0160); Slice 2 offline implementation underway, **live dispatch remains disabled**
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
[ADR 0146](../../adr/0146-bounded-fresh-session-continuation.md) and
[ADR 0077](../../adr/0077-taskmaster-orchestrated-child-sessions.md) is written,
reviewed, and accepted before any failover implementation or live dispatch
activation begins.

### Non-goals and binding gates

- Does **not** enable live orchestrator dispatch or expand `#610`/`#738`
  runtime launch authority.
- Does **not** cover orchestrator **parent** rotation or failover, which stays
  governed separately by [ADR 0147](../../adr/0147-bounded-orchestrator-parent-rotation.md)
  ([#3534](https://github.com/Rambolarsen/orkworks/issues/3534)).
- Does **not** allow blanket pre-cap automatic tool switching without a
  reviewed handover digest.
- Does **not** transfer source coding-tool credentials, environment tokens, or
  unapproved permissions to the destination tool.
- Does **not** relax `#740`/`#3533` per-tool/version qualification (all five
  active adapters currently remain `unqualified_blocked` for orchestrated
  handover delivery and lack native delivery receipts) or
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

  Scenario: Inherited, stale, or pending capacity signals do not trigger failover
    Given an active orchestrated child task running on Codex
    When only an inherited peer cap hint, stale latch, active capacity_check_pending, or unconfirmed armed resume_scan_origin is present
    Then the logical attempt does not enter failover or consume any grant

  Scenario: Verified failover grant and destination receipt complete takeover
    Given a paused_on_cap Codex child with a committed ContinuationHandoverV1
    And Codex has exited with capabilities revoked and unchanged worktree ownership
    And an active FailoverGrantV1 matches task, workspace, Claude destination, reviewed digest, and budget
    When the sidecar reserves failover, launches Claude, and verifies DestinationReceiptV1
    Then the logical attempt transitions to successor_active on continuationIndex + 1
    And logical task identity, lineage, remaining budgets, and retry limits are preserved
    And the Codex predecessor is permanently fenced from resume and reports

  Scenario: Revoked grant or changed handover digest fails closed
    Given a quiescing task with a FailoverGrantV1 bound to digest D1
    When the grant is revoked or a submission presents a handover with digest D2
    Then failover reservation fails with 409 Conflict and transitions to blocked
    And no destination session is spawned and visible manual recovery is surfaced

  Scenario: Both tools capped, degraded, unknown, or already visited stops without looping
    Given a quiescing Codex child whose grant targets Claude Code
    When fresh capacity recheck shows Claude Code is capped, disabled, checking_capacity, degraded, unknown, or already visited in this attempt
    Then failover stops safely in blocked with visible manual recovery
    And no automatic tool-switch loop or fallback spawn occurs

  Scenario: Missing destination receipt or crash before receipt does not mark takeover successful
    Given a failover reservation that launched Claude Code and sent the framed handover
    When the receipt deadline expires or the sidecar crashes before verified DestinationReceiptV1
    Then the logical attempt enters or recovers to blocked rather than successor_active
    And any late receipt is rejected with 409 Conflict
    And the worktree and uncommitted edits remain untouched with the predecessor permanently fenced

  Scenario: Replayed cap, grant, or receipt events across restart deduplicate cleanly
    Given a durably persisted failover transition and idempotency entry keyed by (reservationId, continuationIndex, FailoverOperation)
    When the sidecar restarts and receives an exact duplicate event
    Then the stored durable receipt is returned with zero duplicate spawns
    And a conflicting payload under the same key fails with 409 Conflict
```

## Cap evidence classification and dispatch pause

The failover controller reads `CapacityState` (`crates/orkworksd/src/capacity_state.rs`)
and eager runtime cap provenance directly—never relying solely on
projection-only `SessionInfo` fields such as `rendered_check_pending()` (which
hides `capacity_check_pending` after one display) or UI `GET /sessions` polls:

- **Eager provenance capture:** when the PTY scanner latches a usage limit on a
  live child (or observes a quota message immediately before process exit), the
  runtime records `(latchedAt, launchGeneration, sessionOnlyLatch,
  UsageLimitEvidenceSource, matchedPattern)` on the child's runtime/session
  state immediately, independent of UI polling.

| Signal | Required state | Failover action |
| --- | --- | --- |
| **Direct broad own-session cap** | `CapacityState.at_usage_limit_latched == true`, `!capacity_check_pending`, `resume_scan_origin.is_none()` (no unconfirmed post-input recheck window), `!session_only_latch`, `usageLimitInherited != Some(true)`, eager own-session provenance bound to the active `launchGeneration`, and `latchedAt` within the freshness window (default 30 minutes). | Immediately transition `Active`/`SuccessorActive` → `PausedOnCap`; pause new dispatch for the logical attempt and prepare for explicit handover and grant review. |
| **Session-only own-session cap (`session_only_latch == true`)** | Own-session latch scoped only to the current native conversation (does not exhaust the harness account). | Transition to `PausedOnCap` for manual review, recommending same-tool fresh-session continuation (ADR 0146) rather than marking the source harness exhausted; cross-tool failover requires explicit operator disclosure (`allowSessionOnlyFailover: true` in the grant). |
| **Inherited peer cap hint** | `usageLimitInherited == Some(true)` (sibling session hit limit). | **Never** pauses into failover or consumes a grant; advisory warning only. |
| **Pending recheck / stale latch** | `capacity_check_pending == true`, `resume_scan_origin.is_some()`, `latchedAt` older than the freshness cutoff, or provenance from a superseded `launchGeneration`. | **Never** triggers failover; awaits fresh observation or manual operator action. |
| **Advisory `capacityHints`** | Free-form Peon/model hints without own-session latch. | Descriptive only; zero dispatch or failover authority. |

### Mandatory pre-transfer recheck

Before reserving a failover transition (`Quiescing` → `FailoverReserved`), the
sidecar atomically rechecks under the serialized workspace/run lock:

1. **Source state:** source session has observed terminal exit, zero active
   capabilities, and direct cap evidence bound to its final `launchGeneration`.
2. **Destination capacity & qualification:** destination coding tool is
   enabled, detected, carries verified `#740`/`#3533` initial-handover and
   terminal-exit evidence, and its `ProviderEffectiveState`
   (`crates/orkworksd/src/providers.rs`) is strictly `healthy`. Any of
   `capped`, `disabled`, `checking_capacity`, `degraded`, or `unknown` fails
   closed into `blocked(DestinationUnavailableOrCapped)`.
3. **Ownership & bindings:** `workspaceId`, `repositoryBindingDigest`,
   `sourceWorktreeBindingDigest`, branch/HEAD expectation (when pinned), and
   exclusive worktree custody match with no competing live session or cleanup
   job (matching [manual worktree transfer](../../agents/runtime-contracts.md#manual-worktree-transfer)).
4. **Loop & budget guards:** destination `harnessId` is **not** in
   `visitedHarnesses` for this logical attempt, `failoverCount < planMaxFailoverTransfers`,
   `continuationIndex < HARD_MAX_CONTINUATIONS` (`4`), and live-child capacity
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
  "assignmentTaskVersion": 1,
  "sidecarGeneration": 4,
  "repositoryBindingDigest": "<sha256>",
  "sourceWorktreeBindingDigest": "<sha256>",
  "sourceContinuationIndex": 0,
  "sourceChildSessionId": "child-0",
  "sourceLaunchGeneration": 1,
  "sourceHarnessId": "codex",
  "sourceConfigurationDigest": "<sha256>",
  "destinationHarnessId": "claude-code",
  "destinationConfigurationDigest": "<sha256>",
  "reviewedHandoverId": "ho-1",
  "reviewedHandoverDigest": "<sha256-over-orkworks.continuation-handover.v1>",
  "allowSessionOnlyFailover": false,
  "remainingContinuationBudget": 2,
  "remainingRetryLimit": 0,
  "planMaxFailoverTransfers": 1,
  "issuedAt": "2026-12-27T08:00:00Z",
  "expiresAt": "2026-12-27T08:15:00Z",
  "grantDigest": "<sha256-over-orkworks.failover-grant.v1>"
}
```

### Grant canonicalization, budget rules, and security boundaries

- **Canonicalization & digest:** `FailoverGrantV1` rejects unknown fields
  (`deny_unknown_fields`) and is capped at **4 KiB** canonical UTF-8 JSON.
  `grantDigest` is sidecar-derived and verified as SHA-256 hex over
  `orkworks.failover-grant.v1\n` (one literal LF) followed by canonical
  sorted-key JSON **excluding `grantDigest`**.
- **Exact scope binding:** every identity, generation, binding-digest,
  destination, handover-digest, and budget field is verified before reservation.
  Mismatch fails closed (`409 Conflict`) without consuming the grant or spawning.
- **Budget semantics (`maxContinuations = 0` compatibility):** cross-tool
  failover does **not** require pre-enabled voluntary `continuationPolicy`
  (`auto_on_terminal_checkpoint`), because `FailoverGrantV1` is an explicit
  post-cap UI grant. When `continuationPolicy.enabled == false`, a valid
  failover grant may still allocate one slot within the hard server ceiling
  `HARD_MAX_CONTINUATIONS = 4` (`sourceContinuationIndex < 4`).
  `remainingContinuationBudget` records the **pre-consumption** remaining slots
  for the logical attempt (decremented by 1 on `failover_reserved`),
  `remainingRetryLimit` is explicitly tracked in `FailoverBudget` and preserved
  at `0` (zero implicit retries; retries remain new tasks in new plans per ADR
  0077), and `planMaxFailoverTransfers` is anchored to the run/plan ceiling
  (default `1`, hard server cap `2`; a later grant can never raise it).
- **Single-use, bounded TTL, and revocation:** a grant covers exactly one
  transition (`sourceContinuationIndex -> sourceContinuationIndex + 1`) and
  expires after a bounded TTL (default 15 minutes, max 60 minutes). Explicit UI
  revocation, plan revocation, run cancellation, workspace switch, or
  `sidecarGeneration` change revokes unconsumed grants immediately.
- **No credential transfer:** destination launch constructs a clean harness
  environment using only the destination coding tool's independently verified
  host installation and login. Source API keys, session tokens, env vars, and
  child bearer capabilities are never copied.
- **No permission expansion:** `destinationConfigurationDigest` must resolve to
  a role profile whose declared permissions and `#740` guardrails are a subset
  of (or equal to) the approved task role; wider profiles fail closed (`400`/`409`).
- **Untrusted handover context:** `ContinuationHandoverV1` (≤ 8 KiB canonical
  JSON / ≤ 16 KiB envelope, framed with `orkworks.continuation-handover.v1\n`)
  is delivered strictly as untrusted work context. It cannot alter the grant,
  skip rechecks, or advance task dependencies.

## Logical identity, `#742`/`#744`/`#745` provenance compatibility, and state machine

### Preserved logical identity and per-slot configuration provenance

All ADR 0146 logical identifiers (`workspaceId`, `runId`, `planId`,
`planRevision`, `taskId`, `reservationId`, `assignmentTaskVersion`) remain
invariant across failover. To stay compatible with existing `#742`, `#744`,
`#745`, and `ContinuationMachine` contracts without rewriting historical
records or splitting logical streams:

1. **`ContinuationMachine` (`crates/orkworksd/src/taskmaster/continuation/`):**
   - `LogicalAttemptIdentity.configuration_digest` remains the immutable
     **initial** configuration digest (`initialConfigurationDigest`).
   - `SlotRuntimeSession` gains per-slot `harness_id` and `configuration_digest`
     (defaulting to the initial values at `continuationIndex = 0`) plus an
     optional `ConfigurationTransition` (`fromHarnessId`, `toHarnessId`,
     `fromConfigurationDigest`, `toConfigurationDigest`, `failoverGrantId`,
     `grantDigest`, `capEvidenceDigest`).
   - `verify_handover_binding` validates `orch.configuration_digest` against
     the **active slot's** `configuration_digest` (supporting multi-hop
     `maxFailoverTransfers = 2` or post-failover continuation cleanly).
2. **`#742` Research reports (`crates/orkworksd/src/taskmaster/continuation_provenance/report_stream.rs`):**
   - `ResearchReportStreamKeyV2` keeps `initialConfigurationDigest` as its
     invariant stream anchor (preserving the single 8-version logical stream).
   - `ContinuationProducerProvenance` gains optional additive
     `producerConfigurationDigest` and `failoverGrantId` (omitted when equal to
     the initial configuration, keeping all existing v2 digests byte-identical
     for non-failover continuations). Subsequent same-tool continuation slots
     (`m > k`) inherit the active slot's effective `(harnessId,
     configurationDigest)` and authorizing `failoverGrantId` from the latest
     `ConfigurationTransition` at slot `<= m`. `ReportEvidenceSourceV2` accepts
     a report for slot `m` when its `producerConfigurationDigest` matches that
     slot's effective configuration (either `initialConfigurationDigest` when
     no failover occurred at `<= m`, or `toConfigurationDigest` of the latest
     recorded `ConfigurationTransition` at `<= m` with matching
     `failoverGrantId`).
3. **`#744` Evaluations and `#745` Configuration learning (`evaluation.rs`):**
   - `ChildAssignmentIdentity` stays anchored on `initialConfigurationDigest`,
     each candidate/result carries the updated `ContinuationProducerProvenance`,
     and failover follows `#3532`'s exact superseding rule: unfinalized
     **path-backed** predecessor candidates are superseded on
     `failover_reserved`, while immutable artifact-only candidates remain
     historical evidence.
   - Any logical assignment that executes a cross-tool failover sets
     `mixedToolFailover = true`. `#745` `project_learning_observation`
     records `mixedToolFailover` descriptively and **excludes** mixed-tool
     outcomes from single-configuration scoring attribution so cross-tool
     takeovers never corrupt single-tool role/model learning.

### Failover state machine (extends ADR 0146)

| State | Meaning | Permitted transitions |
| --- | --- | --- |
| `active` / `successor_active` | Current slot is live with current-generation capabilities. | `paused_on_cap` (direct own-session cap evidence observed); normal ADR 0146 transitions. |
| `paused_on_cap` | Dispatch paused due to direct cap evidence; child exit + capability revocation may occur while paused. | `handover_committed` (`ContinuationHandoverV1` committed while child is still live; `UserUi` permitted because a capped child cannot run further turns); `quiescing` (`UserUi` handover commit when `terminal_exit_observed && !capabilities_active`, avoiding deadlock when a capped CLI already exited); `active` / `successor_active` (operator cancels failover before reservation or performs exact native resume after quota reset, revoking any unconsumed grant); `blocked` (plan revoked/cancelled). |
| `handover_committed` | Immutable handover stored (also records direct cap provenance if a cap arrives here); awaiting predecessor terminal exit and capability revocation. | `quiescing` (predecessor exit observed + capabilities atomically revoked); `active` / `successor_active` (pre-reservation operator cancel or exact resume); `blocked` (revocation/conflict). |
| `quiescing` | Predecessor terminal and revoked (also records direct cap provenance if observed at exit); awaiting valid `FailoverGrantV1` + mandatory pre-transfer recheck. | `failover_reserved` (valid grant + clean recheck committed atomically); `active` / `successor_active` (exact native resume **only** before `failover_reserved`, revoking any unconsumed grant); `blocked(GrantRevokedOrDigestMismatch \| DestinationUnavailableOrCapped \| LoopOrBudgetExhausted \| OwnershipConflict \| PlanRevokedOrCancelled)` (any failed grant, digest, capacity, loop, budget, or ownership check). |
| `failover_reserved` | Durable failover reservation, grant consumption, and permanent predecessor fencing persisted before spawn. No destination PTY exists yet. | `awaiting_destination_receipt` (destination PTY spawned and framed handover delivered); `blocked(InterruptedFailoverRecovery)` (spawn error or crash/restart before spawn confirmation). |
| `awaiting_destination_receipt` | Destination PTY is running and framed handover was sent, with **zero active `#742`/`#744` producer capabilities**; takeover is **not yet marked successful**. | `successor_active` (verified `DestinationReceiptV1` matches exact reservation, `continuationIndex`, `continuationId`, `childSessionId`, `launchGeneration`, `handoverDigest`, and `destinationConfigurationDigest` before `receiptDeadline`, activating successor capabilities); `blocked(FailoverReceiptTimeout \| DestinationDeliveryFailed \| InterruptedFailoverRecovery)` (deadline expiry, mid-paste exit, or sidecar restart before receipt). |
| `blocked(...)` | Safe terminal halt for the failover transition with explicit structured recovery reason. | Resolved only through explicit UI/recovery-revision action; never auto-spawns, never retries automatically, never un-fences a fenced predecessor, and rejects any late `DestinationReceiptV1` (`409`). |

### Verified destination receipt contract (`DestinationReceiptV1`)

A session-created event, live PTY PID, or unverified PTY paste settle
(`pty_paste_unverified`, explicitly forbidden under `#3533`) is **insufficient**
to mark takeover successful. Transitioning `awaiting_destination_receipt` →
`successor_active` requires an explicit verified `DestinationReceiptV1` from a
`#3533`-qualified delivery channel bound to:

- exact `(reservationId, continuationIndex, continuationId, childSessionId, launchGeneration)`
- exact `handoverId` and `handoverDigest` matching the committed handover and `FailoverGrantV1`
- exact `destinationHarnessId` and `destinationConfigurationDigest`
- arrival before `receiptDeadline` (default 30 s) while the slot is still in
  `awaiting_destination_receipt`.

**Timeout and late-receipt handling:** when `receiptDeadline` expires (for
example, a destination CLI hung on a trust prompt), the sidecar transitions to
`blocked(FailoverReceiptTimeout)`, terminates the unverified destination PTY
(retaining its live-child capacity slot until terminal exit is observed),
preserves the worktree and uncommitted edits, keeps the predecessor permanently
fenced, and rejects any late `DestinationReceiptV1` with `409 Conflict` so
`blocked` can never resurrect into `successor_active`.

### Durable persistence and restart-safe deduplication

Every failover transition and idempotency entry is persisted atomically
(fsynced temp-rename or SQLite transaction inside the workspace metadata store)
**before** external side effects (PTY spawn or prompt delivery):

- **Idempotency key & value (matching `ContinuationMachine`):** keyed strictly
  on `(reservationId, continuationIndex, FailoverOperation)` where
  `FailoverOperation` is one of:
  - `PauseOnCap` (indexed by source slot `k`)
  - `CommitFailoverHandover` (indexed by source slot `k`)
  - `ReserveFailover` (indexed by source slot `k`)
  - `ConfirmDestinationReceipt` (indexed by target slot `k + 1`)
  The stored entry holds `(requestFingerprint, durableReceipt)`. An exact retry
  matching `requestFingerprint` returns the stored receipt (`200`) with zero
  duplicate spawns; any differing payload under the same key fails closed with
  `409 Conflict`. When an operator cancels failover or performs exact native
  resume **before** `failover_reserved` (returning slot `k` to `active` or
  `successor_active`), the sidecar atomically clears the unconsumed
  pre-reservation `PauseOnCap` and `CommitFailoverHandover` idempotency entries
  for slot `k` (mirroring `ContinuationMachine::cancel_pending_manual_continuation`
  while preserving append-only audit records) so a subsequent cap and
  replacement handover on slot `k` are accepted; `ReserveFailover` and
  `ConfirmDestinationReceipt` entries are never cleared once committed.
- **Stricter crash recovery than ADR 0146:** unlike ADR 0146's
  `recover_after_restart` (which may attach a verified child in same-tool
  `successor_reserved`), failover recovery after a sidecar restart in
  `failover_reserved` or `awaiting_destination_receipt` **always** settles to
  `blocked(InterruptedFailoverRecovery)` without auto-attaching a surviving
  child, because verified `DestinationReceiptV1` is mandatory before
  `successor_active`. The capacity slot remains occupied until resolved, the
  worktree stays untouched, and the predecessor stays permanently fenced.

## Model-free verification oracles (required before live dispatch)

Deterministic offline fixtures (zero live credentials or paid provider runs)
must verify all 12 cases before Slice 3 or any live activation:

| # | Case | Stimulus | Required outcome |
| --- | --- | --- | --- |
| 1 | Direct cap vs. inherited/stale/pending/session-only signals | Broad direct own-session cap vs. `usageLimitInherited = true`, `capacity_check_pending = true`, armed `resume_scan_origin`, stale latch, and `session_only_latch = true`. | Only broad direct cap opens cross-tool failover (`paused_on_cap`); `session_only_latch` pauses for manual/same-tool review unless explicitly disclosed; inherited/stale/pending signals leave state unchanged and consume no grant. |
| 2 | Missing grant, already-exited capped child, & pre-reservation reset | Capped child reaches `paused_on_cap` (both live and already-exited before `UserUi` handover commit) with no `FailoverGrantV1`; then operator cancels or exact-resumes before reservation, followed by a second cap and replacement handover on the same slot `k`. | Already-exited child transitions cleanly `paused_on_cap -> quiescing` without deadlock; missing grant stops for manual review with zero spawn; pre-reservation cancel/exact-resume restores `active` and atomically clears unconsumed `PauseOnCap`/`CommitFailoverHandover` idempotency entries so the later cap and replacement handover succeed on slot `k`. |
| 3 | Valid failover end-to-end, post-failover continuation, & `#742`/`#744`/`#745` provenance | Valid `FailoverGrantV1` + clean `ProviderEffectiveState::Healthy` recheck + verified `DestinationReceiptV1` (`codex` slot 0 -> `claude-code` slot 1), followed by an ordinary same-tool `claude-code` continuation (slot 2) submitting a `#742` report. | Slot 1 reaches `successor_active`, preserves `reservationId`/`assignmentTaskVersion`/remaining budgets/retry limits, records `ConfigurationTransition` + `producerConfigurationDigest`, marks `mixedToolFailover = true` (excluded from `#745` single-config attribution), supersedes path-backed candidates only, and permanently fences predecessor; slot 2 inherits Claude's effective configuration and authorizing `failoverGrantId` so its `#742` report is accepted under the anchored v2 stream. |
| 4 | Revoked or expired grant | Grant revoked explicitly, via plan/run cancel, TTL expiry, or `sidecarGeneration` mismatch before reservation. | Fails closed (`409`); transitions to `blocked(GrantRevokedOrDigestMismatch)`; zero spawn. |
| 5 | Changed handover digest | Submission presents a grant bound to `D1` while committed handover has digest `D2` (e.g., tampered grant or handover replaced after pre-reservation cancel/resume). | Fails closed (`409`); grant rejected without consumption; transitions to `blocked(GrantRevokedOrDigestMismatch)` with visible manual recovery (a fresh grant bound to `D2` is required); zero spawn. |
| 6 | Both tools capped or destination unhealthy | Destination reports `capped`, `disabled`, `checking_capacity`, `degraded`, or `unknown` at pre-transfer recheck. | Transitions to `blocked(DestinationUnavailableOrCapped)`; visible recovery; zero spawn and zero retry loop. |
| 7 | Tool-switch loop prevention & budget cap | Second failover attempts to revisit an already-used harness (`codex -> claude-code -> codex`) or exceeds `planMaxFailoverTransfers` / `HARD_MAX_CONTINUATIONS`. | Fails closed (`409` / `blocked(LoopOrBudgetExhausted)`); strictly acyclic `visitedHarnesses`; zero ping-pong loop. |
| 8 | Receipt timeout & late receipt rejection | Destination spawns without active producer capabilities and fails to emit verified `DestinationReceiptV1` before deadline; a late receipt then arrives. | Transitions to `blocked(FailoverReceiptTimeout)`; unverified PTY terminated/tracked; takeover NOT marked successful; late receipt rejected (`409`); worktree preserved; predecessor stays fenced. |
| 9 | Mid-paste delivery failure | Destination exits mid-paste before verified `DestinationReceiptV1`. | Transitions to `blocked(DestinationDeliveryFailed)`; zero automatic retry; worktree edits preserved; predecessor stays fenced. |
| 10 | Crash and restart recovery | Simulated crash/restart in `failover_reserved` and in `awaiting_destination_receipt` after durable journal write (even with a surviving child process). | Restores durable state and settles to `blocked(InterruptedFailoverRecovery)` without auto-attach, retaining slot occupancy; zero duplicate spawn; predecessor stays fenced. |
| 11 | Duplicate events across restart | Exact replay of `PauseOnCap`, `CommitFailoverHandover`, `ReserveFailover`, and `ConfirmDestinationReceipt` before and after restart; plus conflicting payload under same `(reservationId, continuationIndex, FailoverOperation)` key. | Exact replay returns stored durable receipt (`200`) with zero duplicate spawns; conflicting payload rejected (`409`). |
| 12 | Credential, permission, adapter, and ownership boundary | Grant with wider destination role permissions, unqualified `#740`/`#3533` destination adapter, unverified PTY-paste-only receipt claim, source credential payload, or drifted worktree binding/live predecessor. | Fails closed (`400`/`409`); zero credential forwarding, zero permission expansion, zero worktree mutation or spawn. |
