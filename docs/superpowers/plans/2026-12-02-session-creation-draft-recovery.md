---
type: Implementation Plan
title: Recover interrupted ordinary text session drafts
description: Deliver bounded renderer recovery of attempted New session drafts with generation-fenced outcome evidence.
tags: [orkworks, desktop, sessions, implementation]
status: draft
---

# Recover interrupted ordinary text session drafts

**Outcome:** A user returning to the original workspace can explicitly recover
the last attempted text-only draft after interrupted or rejected creation without
launching or replaying the old attempt. Follow the [accepted recovery contract](../specs/2026-12-02-session-creation-draft-recovery-design.md)
and [#1009](https://github.com/Rambolarsen/orkworks/issues/1009). The historical
launch attribution, unsent drafts, image/worktree attempts, and app restarts
remain outside this delivery.

## Deliverable 1 — renderer attempt ownership and receipt evidence

- Introduce a small renderer-owned, in-memory recovery state in
  `apps/desktop/src/creationDraftRecovery.ts` (no persistence, IPC or backend
  changes). A ready workspace identity/generation is the admission key. Reserve
  exact text and explicit tool/model/effort selection at Start, including before
  availability checks. Track one original attempt per workspace, eight identities,
  256 KiB per snapshot and 1 MiB aggregate. Do not evict on failed reservation.
  Park on lifecycle transition; explicit cancellation/navigation abandons a
  visible attempt, not an un-restored record. Retain attempt identity through
  restore, late result, and replacement; clear draft contents on acceptance.
  The owner exposes transition, start reservation, observe outcome, recover,
  discard, abandon and a current-scope view. Keep accepted metadata for a
  restored visible composer only, without the retained text.
- Extend the ordinary create flow's internal outcome notification in
  `workspaceSessionController.ts` and `api.ts` so dispatch, definitive 409,
  valid receipt, and unknown outcome can be observed independently of stale
  UI publication. Preserve the existing boolean result, typed errors, selection,
  generation fences, request bodies and managed/image paths. The observer is
  presentation-only, never launch authority. Local failure before dispatch
  retains not-submitted status. A receipt must carry a valid session identity.
  The existing `createSession` promise keeps its return contract; an optional
  callback reports dispatched (unconfirmed), accepted, or definitive conflict.
  No callback may grant admission or publish stale runtime state.
- Add focused state and controller regressions first: original workspace A/B
  including similar display names, same-identity generation replacement,
  predispatch invalidation, 409, delayed successful/unknown reply, stale
  attempt replacement, explicit abandonment vs park, cap/byte limits and
  destruction of the owner. Verify no late result publishes stale rows or
  changes selection and no recovery path emits a create request.

## Deliverable 2 — composer and workspace lifecycle integration

- Reuse `App.tsx` lifecycle owner and `NewSessionDialog.tsx` for the recovery
  affordance. Separate workspace lifecycle parking from intentional composer
  cancellation. Keep the restored draft associated with its original attempt
  until fresh Start or explicit abandonment, including same-workspace recovery
  and a subsequent transition. A Start in an excluded mode does not reserve
  a recovery record. All other composer behavior remains in its existing owner.
- Present Recover/Discard only in a ready matching workspace, with original
  workspace and outcome status. Restore only on explicit choice; require
  confirmation to replace existing input. Preserve exact prompt and selections,
  validate tool/model/effort again, require explicit changes for unavailable
  choices, and visibly support Start without recovery when capacity is exhausted.
  Acknowledge uncertain or late-accepted outcome before another explicit Start.
  A late success after recovery preserves visible edits but clears the saved
  record; an older attempt cannot alter newer selections or the new draft.
- Extend rendered shell and existing controller fixtures (synthetic workspace
  and delayed API responses, no real coding tool) to prove the interaction:
  recovery makes zero POSTs, the matching original prompt survives closure,
  switching away never reveals it, new Start uses current validation, rejected
  launch creates no row, late success clears recovery, ordinary unsent draft
  still discards, no persisted prompt contents. Cover unavailable model/tool,
  replacement confirmation, overflow, explicit discard, and duplicate Start.
  Keep existing image/worktree and terminal/session-navigation tests passing.

## Plan review

Ready for the scoped renderer implementation. The plan covers the accepted
outcome table, capacity, exact identity, explicit recovery, late status and
old-generation fencing. The material risk is misclassifying a dispatched
request as rejected or allowing silent tool/effort fallback after restore;
receipt-specific and rendered validation tests own those cases. No migration
or production API changes are required. Historical attribution stays separate.

## Verification and boundaries

Run the focused failing tests, then the passing state/controller/renderer
suites, Desktop type-check, all required repository verification stages, docs
checks and current-diff review. Native live launch evidence is separate. No
new provider calls, process types, persistence, sidecar protocol, or workspace
identity authority is introduced. Roll back this renderer-only behavior with
its spec links if it fails qualification. Keep issue #1009 open until historical
launch attribution is independently established.
