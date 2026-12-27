---
type: "Architecture Decision"
title: "ADR 0160: Gate orchestrator cross-tool failover on verified handover and explicit grants"
description: "Proposed authority amendment to ADR 0146 and ADR 0077 gating cross-tool orchestrator failover on direct cap evidence, digest-bound grants, verified destination receipts, and loop-free recovery."
tags: ["orkworks", "architecture", "taskmaster", "orchestration", "failover"]
status: draft
---

# ADR 0160: Gate orchestrator cross-tool failover on verified handover and explicit grants

- Status: proposed; runtime implementation and live dispatch remain gated
- Deciders: owner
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
bypass ADR 0146's immutable configuration rule, risk automatic tool-switch loops
when both tools are capped, or mark a takeover complete before the destination
actually received the reviewed handover.

## Decision

Amend [ADR 0146](0146-bounded-fresh-session-continuation.md) and
[ADR 0077](0077-taskmaster-orchestrated-child-sessions.md) with a **strictly
gated cross-tool failover path** as specified in the
[orchestrator cross-tool failover design](../superpowers/specs/2026-12-27-orchestrator-cross-tool-failover-design.md):

1. **Pause dispatch on direct cap evidence only:**
   - Distinguish **direct own-session usage-limit evidence** (`atUsageLimit == true`,
     not inherited from a sibling session, no pending capacity recheck, fresh
     own-session latch provenance) from inherited peer hints, stale latches, and
     advisory capacity hints.
   - Direct cap evidence on an orchestrated child immediately pauses further
     launches for that logical attempt (`paused_on_cap`). Inherited or stale
     hints never trigger failover or consume any grant.
   - Before any transfer reservation, recheck source cap/terminal status,
     destination tool health/capacity, workspace identity, repository binding,
     and exclusive worktree ownership.
2. **Require an explicit, digest-bound failover grant (`FailoverGrantV1`):**
   - Without a valid, active grant issued through Electron-main
     `ORKWORKS_OPEN_PLAN_TOKEN` authority, a capped orchestrated task stops in
     `paused_on_cap` for manual review. Neither a child session, the parent
     planning bearer, nor handover text can mint or expand a failover grant.
   - Each grant binds strictly to `(workspaceId, runId, planId, planRevision,
     taskId, reservationId, sourceConfigurationDigest,
     destinationConfigurationDigest, reviewedHandoverDigest, remainingBudget,
     expiresAt)`. Any digest change, revocation, expiry, workspace switch, or
     plan cancellation invalidates the grant and forces manual recovery.
   - Destination launches use only the destination tool's own host login and
     verified `#740`/`#3533` role guardrails. Source credentials, tokens, and
     capabilities are never transferred, and permissions never expand.
3. **Preserve logical task identity, lineage, budgets, and acyclic tool order:**
   - Preserve the logical reservation (`reservationId`), frozen
     `assignmentTaskVersion`, ordered `continuationIndex`, remaining
     continuation slots, live-child ceiling (`1..=16`), and retry limit (zero
     implicit retries).
   - Record an immutable `configurationTransition` (`fromConfigurationDigest`,
     `toConfigurationDigest`, `fromHarnessId`, `toHarnessId`, `failoverGrantId`)
     on the successor slot so `#742` report streams and `#744` evaluation
     provenance stay anchored to the logical reservation without rewriting
     historical records.
   - Treat handover text (`ContinuationHandoverV1`, ≤ 8 KiB canonical JSON /
     ≤ 16 KiB envelope) strictly as untrusted context.
   - Track the visited coding-tool set per logical attempt and cap cross-tool
     failover transfers at `1` by default (hard server ceiling `2`, bounded by
     `HARD_MAX_CONTINUATIONS = 4`). Revisiting an already-used tool in the same
     attempt is forbidden, preventing automatic A → B → A ping-pong loops.
4. **Require verified destination receipt and durable restart-safe transitions:**
   - Persist `failover_reserved` (permanently fencing the predecessor and
     consuming the grant slot) before spawning the destination PTY.
   - After spawn and qualified framed handover delivery, enter
     `awaiting_destination_receipt`. Transition to `successor_active` only when
     the destination produces a verified receipt bound to exact
     `(reservationId, continuationIndex, continuationId, handoverDigest,
     destinationConfigurationDigest)` within a bounded timeout.
   - Persist every transition and idempotency key durably before side effects so
     replayed cap, grant, or receipt events across sidecar restart deduplicate
     cleanly without spawning duplicates.
   - Timeout, mid-paste crash, revoked grant, changed digest, or both tools
     capped stops safely in `blocked(...)` with visible manual recovery,
     preserving the worktree and uncommitted edits while keeping the predecessor
     fenced.

## Consequences

- Orchestrated tasks gain a concrete, auditable design for recovering from a
  direct usage cap across coding tools without weakening exact-plan approval,
  credential boundaries, or predecessor fencing.
- Because `FailoverGrantV1` binds to `reviewedHandoverDigest`, unattended
  pre-cap automatic tool switching remains disallowed; every cross-tool
  failover requires explicit approval over the concrete reviewed handover.
- Automatic live dispatch remains **disabled** until the owner accepts this
  ADR, the offline failover state machine and 12-case fault-injection oracle
  suite pass, and `#3878`'s live real-CLI witness and `#610` runtime gates are
  satisfied.
