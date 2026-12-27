---
type: "Architecture Decision"
title: "ADR 0160: Gate orchestrator cross-tool failover on verified handover and explicit grants"
description: "Accepted authority amendment to ADR 0146 and ADR 0077 gating cross-tool orchestrator failover on direct cap evidence, digest-bound grants, verified destination receipts, and loop-free recovery."
tags: ["orkworks", "architecture", "taskmaster", "orchestration", "failover"]
status: stable
---

# ADR 0160: Gate orchestrator cross-tool failover on verified handover and explicit grants

- Status: accepted on 2026-12-27; Slice 2 offline state machine and fault oracles underway, live dispatch remains gated
- Deciders: owner (approved ADR 0160 and authorized Slice 2 on 2026-12-27 after [PR #3981](https://github.com/Rambolarsen/orkworks/pull/3981) merged)
- Date: 2026-12-27
- Tracking: [#3881](https://github.com/Rambolarsen/orkworks/issues/3881), parent [#3876](https://github.com/Rambolarsen/orkworks/issues/3876)
- Builds on: [ADR 0146](0146-bounded-fresh-session-continuation.md), [ADR 0077](0077-taskmaster-orchestrated-child-sessions.md), [#3533](https://github.com/Rambolarsen/orkworks/issues/3533) ([handover qualification](../validation/continuation-handover-qualification.md)), [#3877](https://github.com/Rambolarsen/orkworks/issues/3877), [#3878](https://github.com/Rambolarsen/orkworks/issues/3878), [#3879](https://github.com/Rambolarsen/orkworks/issues/3879)
- Specification: [Orchestrator cross-tool failover design](../superpowers/specs/2026-12-27-orchestrator-cross-tool-failover-design.md)
- Delivery plan: [Orchestrator cross-tool failover plan](../superpowers/plans/2026-12-27-orchestrator-cross-tool-failover.md)

## Context

[ADR 0146](0146-bounded-fresh-session-continuation.md) defines bounded
fresh-session continuation for a single orchestrated task attempt while keeping
`configurationDigest` (coding tool, model, role, and skills) immutable. Any
tool change currently requires a newly approved plan revision.

In practice, an orchestrated child session can hit its coding tool's usage cap
mid-task while another installed, qualified coding tool (for example Claude Code
after Codex) still has available capacity. Manual cross-tool handover and linked
worktree transfer now have deterministic sidecar, desktop, and PTY coverage
([#3877](https://github.com/Rambolarsen/orkworks/issues/3877),
[#3878](https://github.com/Rambolarsen/orkworks/issues/3878),
[#3879](https://github.com/Rambolarsen/orkworks/issues/3879)). Enabling
orchestrated failover without an explicit authority amendment would silently
bypass ADR 0146's immutable configuration rule, corrupt `#742`/`#744`/`#745`
provenance and learning attribution, risk automatic tool-switch loops when both
tools are capped, or mark a takeover complete before the destination actually
received the reviewed handover.

## Decision

Amend [ADR 0146](0146-bounded-fresh-session-continuation.md) and
[ADR 0077](0077-taskmaster-orchestrated-child-sessions.md) with a **strictly
gated cross-tool child failover path** as specified in the
[orchestrator cross-tool failover design](../superpowers/specs/2026-12-27-orchestrator-cross-tool-failover-design.md):

1. **Pause dispatch on direct own-session cap evidence only:**
   - Read direct `CapacityState` (`at_usage_limit_latched == true`,
     `!capacity_check_pending`, `resume_scan_origin.is_none()`), own-session
     non-inherited provenance (`usageLimitInherited != Some(true)`), eager
     PTY/exit provenance capture, and active `launchGeneration` freshness.
   - Direct cap evidence on an orchestrated child immediately pauses further
     launches for that logical attempt (`paused_on_cap`). Inherited peer hints,
     stale latches, pending capacity rechecks, and advisory `capacityHints`
     never trigger failover or consume any grant. A `session_only_latch` pauses
     for manual review / same-tool continuation rather than marking the whole
     source harness exhausted.
   - Before any transfer reservation, recheck source cap/terminal status,
     destination tool health (`ProviderEffectiveState::Healthy` only; `capped`,
     `disabled`, `checking_capacity`, `degraded`, and `unknown` all fail
     closed), workspace identity, repository/worktree binding digests, and
     exclusive worktree ownership.
2. **Require an explicit, digest-bound failover grant (`FailoverGrantV1`):**
   - Without a valid, active grant issued through Electron-main
     `ORKWORKS_OPEN_PLAN_TOKEN` authority, a capped orchestrated task stops in
     `paused_on_cap` for manual review. Neither a child session, the parent
     planning bearer, nor handover text can mint or expand a failover grant.
   - Each grant binds strictly to `(grantId, workspaceId, runId, planId,
     planRevision, taskId, reservationId, assignmentTaskVersion,
     sidecarGeneration, repositoryBindingDigest, sourceWorktreeBindingDigest,
     sourceContinuationIndex, sourceChildSessionId, sourceLaunchGeneration,
     sourceHarnessId, sourceConfigurationDigest, destinationHarnessId,
     destinationConfigurationDigest, reviewedHandoverId,
     reviewedHandoverDigest, allowSessionOnlyFailover,
     remainingContinuationBudget, remainingRetryLimit,
     planMaxFailoverTransfers, issuedAt, expiresAt)` sealed by a sidecar-derived
     SHA-256 `grantDigest` (`orkworks.failover-grant.v1\n` + canonical JSON
     excluding `grantDigest`, `deny_unknown_fields`, ≤ 4 KiB).
   - Any digest change, revocation, expiry, workspace switch, plan
     cancellation, or sidecar restart invalidates unconsumed grants and forces
     manual recovery.
   - Destination launches use only the destination tool's own host login and
     verified `#740`/`#3533` role guardrails. Source credentials, tokens, and
     capabilities are never transferred, and permissions never expand.
3. **Preserve logical identity, provenance compatibility, budgets, and acyclic tool order:**
   - Preserve the logical reservation (`reservationId`), frozen
     `assignmentTaskVersion`, initial `initialConfigurationDigest` (anchoring
     `#742` `ResearchReportStreamKeyV2` and `#744` `ChildAssignmentIdentity`
     with zero historical rehashing), ordered `continuationIndex`, remaining
     slots under `HARD_MAX_CONTINUATIONS = 4` (without requiring pre-enabled
     voluntary `auto_on_terminal_checkpoint`), live-child ceiling (`1..=16`),
     and zero implicit retries.
   - Track per-slot `configurationDigest` and `harnessId` on
     `SlotRuntimeSession` (with subsequent same-tool continuation slots
     inheriting the effective configuration and authorizing `failoverGrantId`
     from the latest prior `ConfigurationTransition`), record an additive
     `ConfigurationTransition` on the failover slot, add optional
     `producerConfigurationDigest` + `failoverGrantId` on
     `ContinuationProducerProvenance`, and mark mixed-tool failover evaluations
     (`mixedToolFailover: true`) so `#745` configuration learning excludes them
     from single-configuration attribution.
   - Treat handover text (`ContinuationHandoverV1`, ≤ 8 KiB canonical JSON /
     ≤ 16 KiB envelope) strictly as untrusted context.
   - Track the visited coding-tool set per logical attempt and cap cross-tool
     failover transfers by the run/plan ceiling (`1` default, hard server cap
     `2`, bounded by `HARD_MAX_CONTINUATIONS = 4`). Revisiting an already-used
     tool in the same attempt is forbidden, preventing automatic A → B → A
     ping-pong loops.
4. **Require verified destination receipt and durable restart-safe transitions:**
   - Persist `failover_reserved` (permanently fencing the predecessor and
     consuming the grant slot) before spawning the destination PTY.
   - After spawn and qualified framed handover delivery, enter
     `awaiting_destination_receipt` with **zero** active `#742`/`#744` producer
     capabilities. Transition to `successor_active` only on an explicit
     verified `DestinationReceiptV1` from a `#3533`-qualified channel (never
     unverified PTY paste settle) bound to exact `(reservationId,
     continuationIndex, continuationId, childSessionId, launchGeneration,
     handoverId, handoverDigest, destinationHarnessId,
     destinationConfigurationDigest)` before `receiptDeadline`.
   - Persist every transition and idempotency entry keyed on
     `(reservationId, continuationIndex, FailoverOperation)` (storing
     `requestFingerprint` in the value) durably before side effects so replayed
     events across restart deduplicate cleanly (`200`) while conflicting
     payloads fail closed (`409`). Pre-reservation cancel or exact native
     resume atomically clears unconsumed `PauseOnCap` /
     `CommitFailoverHandover` entries for that slot while preserving committed
     `ReserveFailover` / `ConfirmDestinationReceipt` entries permanently.
   - Timeout, mid-paste crash, revoked grant, changed digest, restart before
     receipt, or both tools capped stops safely in `blocked(...)` with visible
     manual recovery, rejects any late receipt (`409`), preserves the worktree
     and uncommitted edits, and keeps the predecessor permanently fenced.

## Consequences

- Orchestrated child tasks gain a concrete, auditable design for recovering
  from a direct usage cap across coding tools without breaking `#742`/`#744`
  provenance, `#745` configuration learning, credential boundaries, or
  predecessor fencing.
- Because `FailoverGrantV1` binds to `reviewedHandoverDigest`, unattended
  pre-cap automatic tool switching remains disallowed; every cross-tool
  failover requires explicit approval over the concrete reviewed handover.
- Orchestrator **parent** rotation/failover remains out of scope and governed
  separately by [ADR 0147](0147-bounded-orchestrator-parent-rotation.md).
- Automatic live dispatch remains **disabled** until the owner accepts this
  ADR, the offline failover state machine and 12-case fault-injection oracle
  suite pass, and `#3533` native receipt qualification, `#3878`'s live real-CLI
  witness, and `#610` runtime gates are satisfied.
