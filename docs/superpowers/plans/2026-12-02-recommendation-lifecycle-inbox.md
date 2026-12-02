---
type: Implementation Plan
title: Lifecycle-aware Recommendations inbox
description: Proposed scoped read contract and delivery plan for the existing recommendation lifecycle and bounded history.
tags: [orkworks, taskmaster, recommendations, desktop, implementation]
status: draft
workflow_status: accepted
---

# Lifecycle-aware Recommendations inbox

**Outcome:** [#2760](https://github.com/Rambolarsen/orkworks/issues/2760)
can show decisions, work awaiting completion, failures, and retained history
without inferring new lifecycle states or changing action authority. The owner approved the expanded read contract and 50-record window on
2026-12-02 ("sounds good").

## Evidence and boundary

The current `GET /taskmaster/recommendations` deliberately calls
`actionable_recommendations` in `http/taskmaster_handlers.rs`; its test
`list_returns_active_parents_and_unparented_proposals_only` excludes history.
`SessionApplication::list_recommendations` already reads the stored graph
through `assessment_access::with_recommendations(..., false, ...)`. This
guard projects currentness, hides unreconciled records, and redacts assessment
prose when access narrows; the retained store already owns all lifecycle
states. The existing detail route is by exact ID, not an enumeration.

Do not broaden the actionable route consumed by Actions, poll historical
evidence across the app, obtain new context, resume a session, mutate
retention, or add a database/index or new protocol version. Reuse
[Taskmaster lifecycle and presentation](../../../specs/taskmaster.md),
[ADR 0116](../../adr/0116-unverified-improvement-advice.md), and the
existing authenticated Electron advice transport.

## Accepted read contract

Add authenticated GET `/taskmaster/recommendation-inbox/:view`, where
`view` is exactly `to-review`, `in-progress`, `needs-attention`, or
`history`. New route requires the existing advice protocol 3. Other views
and legacy route semantics remain unchanged. Main selects the fixed path
from that closed enum; the renderer supplies only the selector, current
workspace identity and expected backend equality selector, never a URL,
credential or arbitrary resource. Keep existing timeout and streamed
8 MiB + 128 KiB recommendation-list response ceiling. A transport overflow
or failed guarded read is unavailable rather than an empty result.

One existing currentness/access-guarded workspace read produces both totals
and the requested view; never scan raw recommendation files or read
unreconciled records. Return the exact workspace identity, echoed view,
four unfiltered totals, selected recommendations (existing redacted v3
card presentation), existing diagnostics, and history-window limit/hasOlder
when applicable. All totals concern the records available in this guarded
snapshot, not a promise that every historical record survives or is accessible.

| View | Existing record states |
| --- | --- |
| To review | Proposed, using the existing actionable projection and excluding rollup members |
| In progress | Accepted or executing, including exact and rollup parents |
| Needs attention | Failed |
| History | Completed, dismissed, superseded, expired |

Rolled-up members are internal to parent records, not duplicate inbox rows.
Exact-ID links remain available through the established detail route and
privacy fence. No inferred expiry, orphan recovery, progress, completion,
success or failure. In particular executing is a delivery reservation and
accepted means delivery/approval recorded, not proof a coding tool is live
or a result is verified. Preserve the stored status labels and unverified
advice warning. Stale proposals are never approval-enabled.

History is a recent window: at most **50** accessible terminal records,
newest reported update time first, stable ID tie-break, invalid timestamp
last (normalize the invalid timestamp in the selected-view response only and display unknown). Display the actual number loaded out of the guarded
history total and explicitly indicate older entries when present. Origins
and problem-area counts/filters apply to loaded cards in the selected view,
not all older entries. No implicit paging or retention deletion. All active
views retain their complete eligible list within the existing response
ceiling; if the ceiling is exceeded report unavailable/refresh rather than
silently discard an active decision. Further paging is a separate scope if
needed. A missing/unsupported route on an older sidecar leaves the existing
actionable inbox usable and clearly marks other views unavailable.

## Accepted renderer behavior

Add the four lifecycle controls in the existing central Recommendations
surface; totals span all origins/areas, with labels explaining the loaded
window. Reuse #2761's origin, area, clear and group controls on the selected
view, retaining their scoped workspace behavior. On explicit action navigation,
select To review and clear incompatible filters; when a card transitions after
an action, show the actual new status from a fresh read, not an optimistic
completion. Linked and blocking recommendations remain visible outside
filters even when limited history omits their ID. A successful action retains
its exact ID for a fresh detail read in the current view; show unavailable
when this read is withheld. All exceptions have an explicit notice and no
extra count, and explicit view navigation clears the action-result exception.

The new view read belongs to the visible Recommendations panel only. Reuse
the shared actionable source invalidation signal for refresh, without requiring
that independently bounded lifecycle views wait for it to succeed, and keep one
in-flight request per current view/generation; coalesce refreshes and discard
obsolete responses (including same-workspace generation changes, switching
views, context/access changes, unmount and backend replacement). While a
read is pending or fails, display truthful loading/unavailable state instead
of stale counts or actionable evidence. Preserve Actions' original source and
approval routes; no new provider calls merely to inspect a view.

For accepted/executing records, explicitly link the recorded `targetSessionId`
as the handling session only when it is present in the current authoritative
session list; show known source IDs separately. Missing/unknown targets are
unavailable, not presumed deleted or inferred from titles/branches. Links use
ordinary explicit session selection, never automatic resume or prompt delivery.
Do not add new retry/dismiss/completion authority for non-proposed records;
keep the existing scoped recovery action where already available.

## Implementation units and checks

1. **Source-owned projection and transport.** In the existing recommendation
   handler/application read boundary, add the four-view projection, counts,
   stable history window and explicit v3 route. Keep the previous list/get
   output unchanged. Test all nine stored statuses, rollup parent/member,
   redacted/hidden pending records, guard failure, history sort/ties/window,
   workspace identity and v3/legacy rejection. Add narrow main/preload
   resource and renderer API types separately at their existing boundary;
   test exact path/GET/selector, finite response and timeout, invalid
   workspace/backend/view, stale response and older-sidecar fallback.
2. **Inbox renderer.** Add current lifecycle view selection, bounded history
   display and exact counts from the view response; preserve origin/area
   filters, deep-linked and blocking exceptions, focused card keys and
   authenticated action reconciliation. Test loading/failure vs no records,
   all four views, history truncation, lifecycle changes after action,
   multi-area rollups, exact session link availability, no side effects from
   inspection, delayed refresh/view switches and workspace-generation reset.
   Exercise actual Electron narrow/wide and keyboard navigation.
3. **Contract and verification.** After owner acceptance, update Taskmaster
   spec, ADR 0116's scoped public-view amendment, and current-source user
   guide. Keep existing protocol and storage bytes unchanged. Run focused
   Rust/router, main/renderer and Electron tests, typecheck, builds, docs,
   full verifier, current-head review and required CI before merge.

## Inline plan review

Dependencies 3 (sidecar read, narrow IPC, renderer); blast radius 3 (additive
read alongside shared Actions source; old route remains unchanged); state
changes 1 (read only, no persistence); reversibility 1 (revert additive route
and UI together, old clients uninterrupted); uncertainty 3 (current guarded
projection is known; stale/delivery and response-limit cases need test
qualification). Total 11/25. Important blind spot: history must not bypass
settings/access redaction or treat a missed store record as absence. Guarded
read, exact v3 negotiation, explicit unavailable states, and finite recent
window address this before any dependent runtime code. No separate storage
migration or new lifecycle authority is proposed.

**Disposition:** Ready for scoped implementation. Owner accepted the read-only
contract, 50-record window, exact accessible counts, and unchanged retention
and action authority on 2026-12-02.
