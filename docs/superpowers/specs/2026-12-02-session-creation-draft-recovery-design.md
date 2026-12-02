---
type: Design Spec
title: Recover interrupted New session drafts
description: Accepted workspace-scoped, memory-only recovery of explicitly attempted ordinary text session drafts.
tags: [orkworks, desktop, sessions, drafts]
status: stable
---

# Recover interrupted New session drafts

**Status:** Accepted for this limited recovery scope on 2026-12-02. The owner
replied “keep going” to the concrete approval request following PR #2777. The
[creation refinement](2026-10-05-application-shell-navigation-design.md#ordinary-session-creation-refinement-845)
now links this exception. Tracking: [#1009](https://github.com/Rambolarsen/orkworks/issues/1009).

## Problem and decision

The current composer retains its input after a rejected Start while the
workspace stays open. [#2739](https://github.com/Rambolarsen/orkworks/pull/2739)
rejects creation when the workspace is absent or its owner changes, and
[#2749](https://github.com/Rambolarsen/orkworks/pull/2749) explains that rejection
in the current composer. A workspace lifecycle transition still unmounts that
composer and discards its draft. None of these findings determines the fate of
the three originally reported October 24 launches.

Accepted first slice: recover the last explicitly attempted, ordinary text-only
New session draft when a workspace transition interrupts it or follows an
unresolved rejection. Ordinary unsent drafts continue to follow the existing
discard-on-switch behavior. Retain the exact prompt text, coding tool ID, model
ID and optional reasoning effort in the desktop renderer's memory for the
original workspace. The user chooses whether to restore it. Start remains an
explicit new user action using current workspace and tool validation.

The alternative of retaining every unsent draft would change the scope of
workspace switching and editing. Persisting drafts across app restart would
add a storage and privacy contract. Both are separate decisions. The proposed
slice excludes attached images, managed-worktree creation, restart recovery,
new APIs, and any automatic retry or inferred launch success.

## Draft lifetime and identity

- Capture the text and selections at a valid explicit Start activation before
  asynchronous launch checks begin. The snapshot represents that attempt even
  if the user later edits the composer. A later explicit Start captures the new
  version. Cancel, selecting a session, or explicitly leaving creation within
  the same ready workspace abandons the visible draft and any retained attempt
  it represents. The workspace lifecycle transition itself does not count as
  explicit abandonment.
- Bind the snapshot to the nonempty, canonical workspace identity delivered by
  the existing ready lifecycle and a local attempt identifier. The generation
  remains a fence for runtime effects. An explicit ready event for the same
  identity permits presenting the recovery affordance, never replaying the
  original generation's request. No basename, display path, Git branch or
  inferred identity fallback is allowed.
- A matching successful creation receipt clears that attempt's draft, including
  a receipt that arrives after its workspace transition. A confirmed rejection
  stays recoverable until explicitly discarded, replaced by a later Start from
  the same workspace, or the app closes. An uncertain outcome remains marked
  uncertain. A late result may update only its own retained attempt; it cannot
  update another draft, select a session, create a row in another workspace,
  display a prompt in another workspace or cause a runtime action. If the
  matching receipt arrives after recovery has populated the current composer
  but before a fresh Start, keep the visible text and edits. For successful
  creation, clear the retained entry, tell the user the previous start was
  accepted, and require explicit acknowledgment that a fresh Start would create
  another session. For a definitive rejection, update the status and remove an
  obsolete uncertainty acknowledgment. Once the user has explicitly started a
  new attempt, an older receipt cannot alter that new composer or attempt.
- Keep at most one snapshot per workspace identity, up to eight workspaces, with
  a 256 KiB UTF-8 snapshot limit and 1 MiB total draft-content budget. These are
  renderer recovery limits, independent of ordinary creation limits.
  Preserve previous recovery entries when a new reservation cannot fit. Before
  submitting a draft without a recovery reservation, communicate that recovery
  will be unavailable and let the user explicitly proceed or copy their text.
  Neither budget exhaustion nor missing identity silently evicts a draft or
  increases ordinary launch authority. Clear retained content on renderer exit;
  never write it to localStorage, settings, navigation memory, logs, telemetry,
  sidecar metadata or provider requests except when the user later presses Start.

## Outcome evidence and interaction

| Attempt outcome | Recovery status on returning to the original workspace |
| --- | --- |
| Local checks reject or are invalidated before the create request is dispatched | **Not submitted.** Restore the text; a fresh Start reruns current checks. |
| The ordinary creation route returns the definitive workspace-conflict rejection (HTTP 409) | **Workspace unavailable.** The attempt was rejected; restore the text and retry after opening the intended workspace. |
| A valid successful creation receipt is obtained for this attempt | Clear the recovery entry. The existing list/runtime reconciliation owns the session. |
| A request was dispatched and no definitive receipt was obtained, including transport loss or ambiguous failure | **Start outcome unconfirmed.** Restore only for inspection and editing. Before another explicit Start, tell the user to check Sessions for an existing launch. Acknowledging this uncertainty is required before resubmitting the recovered prompt. |

Treat HTTP status and receipt evidence conservatively; the local renderer's
current `false` return after invalidation cannot by itself determine whether a
request reached the backend. A missing reply or an empty visible session list
is not proof that no session exists. If another definitive rejection is claimed,
its route contract must establish that it could not accept a creation.

After reopening the matching ready workspace, the user can open New session and
choose **Recover draft** or **Discard draft**. Display the original workspace and
outcome status before restoration. A recovery action fills the existing composer
only, with current tool/model/effort availability rechecked. Recovery leaves the
retained attempt available until explicit abandonment, a fresh Start, successful
receipt or renderer exit. A workspace transition without a fresh Start preserves
the last attempted snapshot, discarding later unsent edits under the existing
policy. Preserve the literal text when the original tool or model no longer qualifies; require an explicit
supported selection before Start. Restoring a draft into a nonempty composer
requires explicit replacement confirmation. Do not change the existing navigation
restoration or still-running terminals. Other workspaces may use New session
normally and cannot see the recovered prompt or launch it. No recovery appears
in the picker or an unresolved workspace.

## Acceptance and handoff

- Exercise pre-dispatch interruption, definitive rejection, successful receipt
  after closure and an ambiguous delayed response. Restore only the correct
  workspace's text and selections; late results cannot change a newer attempt.
  A late success after recovery but before Start preserves the current edits,
  clears recovery and requires an acknowledgment before another launch.
- Verify same-workspace recovery, distinct-workspace isolation, explicit discard,
  explicit replacement, navigation abandonment, repeated recovery after a
  workspace transition, budget handling, renderer exit, and ordinary unsent
  draft disposal. Ensure no prompt bytes occur in persisted settings, logs, or data
  sent merely by viewing/restoring a draft.
- In the rendered composer, keep the old prompt on an inline 409, retain the
  interrupted attempt after closure, restore its exact text with the correct
  status, and use fresh validation for an explicit Start. Verify that restoring
  never sends a creation request, creates a row, changes selection or opens a
  terminal; successful new Start follows the existing normal flow.
- Cover cancellation, navigation, workspace switch/reopen at the same identity,
  another identity with a similar display name, stale responses and double Start
  without weakening the admitted-workspace or existing image/worktree guards.
- Keep the historical #1009 attribution and native launch qualification open.
  The authoritative shell refinement and MVP link this accepted exception.
  Follow the [implementation plan](../plans/2026-12-02-session-creation-draft-recovery.md)
  for the bounded renderer change.
