---
type: Implementation Plan
title: Complete verified indirect workflow improvements without PTY delivery
description: Owner-approved bounded reporting exception for issue 3167.
tags: [orkworks, taskmaster, workflow, verification]
status: draft
workflow_status: completed
---

# Complete verified indirect workflow improvements without PTY delivery

Issue [#3167](https://github.com/Rambolarsen/orkworks/issues/3167); [claim](https://github.com/Rambolarsen/orkworks/issues/3167#issuecomment-7580672424). **Completed:** implemented and merged in [PR #3170](https://github.com/Rambolarsen/orkworks/pull/3170) on 2026-12-10. This retained plan records historical execution scope; consult the [Taskmaster spec](../../../specs/taskmaster.md), [ADR 0048](../../adr/0048-improve-workflow-accept-sends-fix-prompt-to-active-session.md), and [ADR 0050](../../adr/0050-taskmaster-recommendation-aware-agent-handoff.md) for the current authoritative Taskmaster contract. Owner approved the concrete direction on 2026-12-10. The [Taskmaster spec](../../../specs/taskmaster.md) and [ADR 0048](../../adr/0048-improve-workflow-accept-sends-fix-prompt-to-active-session.md) retain the user-initiated Fix with AI delivery contract.

## Decision and boundaries

Use explicit, default-off `indirect: true` on the existing authenticated completion request. Require a nonempty bounded summary of verified disposition. Only an ordinary, unbound Proposed improve_workflow card without completion packet or legacy assessment provenance is eligible; no user approval is inferred, and no action is performed. Bind the authenticated live session in the active workspace at mutation time, transition directly to Completed, and append the existing agent completion event. Duplicate same-session reports return the existing completion; other sessions and ineligible states conflict. Successful completion and retries append only one event; retain the existing best-effort rollback on history-write failure, not a new crash-atomic guarantee. No packet approval is manufactured: packet-backed work follows the genuine user approval and existing accepted completion path with current revision, fingerprint, and approval idempotency key. Remove session-only acceptance authorization; existing desktop acceptance and its reservation/delivery semantics remain. Old agents must update their tie-off procedure; never fall back to accept to complete indirectly.

## Delivery and checks

- Record the narrow lifecycle exception in ADRs 0048/0050 and the authoritative Taskmaster spec; update the indirect tie-off procedure in the guide and skill.
- Test the real HTTP/application/store seams first: default completion refuses Proposed; explicit valid no-prompt report succeeds with live reporting capability, no runtime input; repeat and competing/different session reports do not change ownership or add history; no live session, unknown mode, packet fields/approval, unsuitable status/type or legacy assessment are refused. Test history-write failure preserves original Proposed state. Router test refuses session-only accept while retaining authenticated completion.
- Implement the smallest dedicated store transition and reuse the existing completion event and rollback logic; no schema change, native launches, new dependencies, or work on #3168.
- Run focused red/green Rust tests, formatting, repository verification, docs checks and current-code low review before PR merge. Check ownership before costly verification and PR opening.

## Risk review

Dependencies 2 (HTTP/application/store + docs); blast radius 3 (shared lifecycle route); state changes 2 (new transition, existing fields); reversibility 2 (no migration, old readers understand completed records; old agents fail closed); uncertainty 2 (existing serialization and rollback reused, not crash-atomic). Total 11/25. Fresh-context read-only review confirmed the proposal subject to excluding legacy assessment proposals, checking current live session/token at mutation, preserving packet approval, and qualifying the event guarantee. Disposition: Ready for bounded test-first implementation after these constraints are incorporated.
