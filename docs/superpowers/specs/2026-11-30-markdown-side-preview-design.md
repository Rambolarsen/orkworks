---
type: Design
title: Read-only Markdown preview in the shared right panel
description: Bounded plan and specification preview beside the selected terminal, with shared inspector, focus, and artifact-access contracts.
tags: [orkworks, desktop, markdown, shell, review]
status: stable
---

# Read-only Markdown preview in the shared right panel

[Issue #18](https://github.com/Rambolarsen/orkworks/issues/18) records the
owner's side-view direction and the decision to share the fixed right panel
with Details and the future local app preview. The owner approved continuing
with the plan/spec-only first delivery in the originating conversation on
2026-11-30. The earlier
[document-tab design](2026-07-23-terminal-markdown-document-tabs-design.md) is
historical, not an implementation plan.

## Existing contracts and choice

The [MVP shell](../../../specs/orkworks-mvp.md) has one central context and an
optional inspector. [ADR 0083](../../adr/0083-inspector-overlay-and-pin.md)
already defines overlay, pin, resize, and narrow behavior. The accepted
[session document spec](../../../specs/session-plan-review.md) gives the selected
session two branch-associated document slots and opens a chosen step in central
Review. Printed eligible paths use a narrow selection endpoint; each read
revalidates the artifact. The renderer receives content and opaque selection
identity, not a filesystem path. The current Review renderer supports Markdown
and same-document anchors; non-anchor links go to the HTTP(S) external-link
bridge, where relative links do not open.

The first delivery previews **only validated design/specification and
implementation-plan Markdown** supported by that contract:
`docs/superpowers/specs/`, `docs/superpowers/plans/`, and `specs/`. An explicit
printed link may select one of these; an available Details step may open its
current selection. This meets the immediate plan/spec reading need with the
existing artifact authority and 1 MiB per-document read limit. Other workspace
Markdown needs a separately reviewed eligibility and selection contract. No
renderer-provided arbitrary path is accepted for reading, and no general file
browser or filesystem-read IPC is added.

The existing terminal selection endpoint can also return no opaque branch
selection for a validated legacy session association. Keep that link's current
central Review behavior, since this profile cannot promise exact side-preview
identity or exact promotion without a selection ID. This compatibility path
does not expand file eligibility or grant review-prompt authority.

The alternatives were (1) allow every workspace Markdown path immediately,
which would need new link resolution and read authority; and (2) use a central
document view or document tabs, which would lose the terminal-plus-document
experience or change the fixed shell. The bounded profile above is the
recommended first delivery. It does not claim to satisfy arbitrary Markdown
eligibility.

## Surface and layout

The side preview is a **Document** mode of the one fixed right panel. Its
header identifies the document kind and readable title, and offers **Details**,
**Document** when a target exists, **App preview** when #19 supplies a target,
pin/unpin, and close. These are mode switches for one panel, not document tabs
or separate sidebars. The active mode is labeled and exposed to assistive
technology. Opening Document replaces Details or App preview in that panel;
opening either other mode replaces Document. A document never creates another
terminal or central surface. The existing pin preference applies to the whole
panel and remains the only durable presentation setting.

Use ADR 0083 geometry without changing its thresholds: 280-420 CSS px width;
unpinned, 96%-opaque overlay that leaves central width intact; pinned, opaque
reserved width with a 560 CSS px central minimum; below 1180 CSS px, the same
temporary full-width inspector page regardless of pin. Long lines wrap or
scroll *within the preview*; controls stay reachable at 200% zoom. The
document body scrolls independently from the panel header and terminal. The
resize handle belongs to the shared panel, so switching modes retains width.

| Example viewport | Visible arrangement | User path back |
| --- | --- | --- |
| 1440 CSS px, unpinned | Terminal remains central; 360 px Document overlays its right edge. | Pin to reserve space, or close Document to uncover the terminal. |
| 1440 CSS px, pinned | Sessions, one central terminal (at least 560 px), and a 360 px Document appear side by side. | Unpin or resize within the shared bounds. |
| 1100 CSS px, or a 2200 device-pixel window at 200% zoom | Document uses the temporary inspector page; the terminal remains attached but is hidden while the page is open. | **Back to Terminal** and focus-scoped Escape return to it. |

This first version does not promise simultaneous visible terminal and document
below the existing threshold. The user can always return without changing the
selected session or terminal runtime. If real zoom testing shows controls or
terminal access unreachable, revise the responsive design before shipping.

## Activation and lifetime

| Event | Document and panel result | Focus result |
| --- | --- | --- |
| Click an eligible printed path in the selected terminal | Reuse the explicit selection and validation flow, then open Document in the inspector; keep central Terminal. The selection still pins the appropriate branch slot under the accepted document contract. | Move to the Document heading after content or a loading status appears. |
| Choose **Preview beside terminal** on an available Details step | Open that exact selected document in Document. The existing step action **Review plan** continues to open central Review. | Move to the Document heading. |
| Activate the same target again | Keep its current reading position; focus the existing preview. Do not duplicate a pane or repeat a review request. | Move to the Document heading without scrolling it to top. |
| Activate a different eligible target | Replace the single target, clear old bytes immediately, and start at the new document's top. | Move to the new heading. |
| Switch to Details or App preview and back | Retain one Document target and its in-memory reading position while the same session/workspace remains selected. Revalidate on return. | Move to the new mode's heading; never leave focus in hidden content. |
| Close the panel or press Escape while focus is inside it | Close the panel; no document becomes a central destination. A nested dialog handles its own Escape; Escape outside the panel does not close it. | Return to the live invoker if it still belongs to the same selection; otherwise focus a safe Terminal heading or toolbar control, not terminal input. |
| Select another session | Discard the Document target, pending response, and reading position. If the panel stays open, show Details for the new visible subject. | Use the existing session-selection focus behavior. |
| Switch workspace, reset layout, or restart | Discard the target and pending response; workspace switch closes the panel. Reset/restart retains only the existing pin/width preferences where applicable. | Follow the existing workspace or shell return path. |

Document identity includes workspace generation, selected session, document
kind, opaque selection ID, and validated branch identity. A request completion
for an earlier identity cannot publish bytes or change focus after replacement,
selection change, workspace switch, or close. Opening never silently selects a
different session, resumes one, acknowledges attention, or writes to a PTY.

Reading position is an in-memory anchor/scroll offset for the one retained
target, not durable multi-document history. Refresh and a mode round trip may
restore it only after the *same* identity is revalidated and rendered. If the
anchor disappeared, use a bounded nearest visible position or top; never apply
an old offset to replacement content. A new document starts at top. Closing the
panel may retain the target only until the selected session changes, so an
explicit Document mode switch can reopen it; closing does not pin additional
documents.

## Read, render, and review authority

Read through the existing exact-session document API. The sidecar remains the
owner of canonicalization, Git common-directory/worktree-family containment,
supported Markdown roots, regular-file checks, size bound, branch binding,
and revalidation on every read. A missing, moved, changed, oversized, or
outside-repository target becomes unavailable; old bytes are removed before a
new read. Refresh retries the same opaque selection after revalidation. It
does not silently choose a new latest document or rebind to another branch.
Failed explicit selection leaves the previous preview untouched and reports
the error at the activation point; a failed refresh clears the displayed body
and offers Retry. Loading, empty valid document, unavailable document,
disconnected backend, and unexpected error have distinct status text. A
disconnected backend cannot serve cached document bytes as if current.

Render Markdown as text/React elements with the existing Review Markdown
pipeline; do not render raw HTML, executable embeds, scripts, or Markdown
images that fetch local or remote resources automatically. Same-document
fragment links scroll within the preview and update its reading position.
HTTP(S) links require a deliberate click and use the existing external-link
bridge. Reject other schemes. Relative document and image links display as
non-navigating text in this first version; they do not resolve through the
renderer or acquire broader filesystem access. Show a small explanation for
inert links instead of silently doing nothing. Navigation to another document
is through an eligible terminal link or available Details step.

Central Review remains the selected session's review surface and return
destination. **Review plan** on a Details step keeps its existing action. A
Document header **Open in Review** action promotes the same currently
validated selection to central Review, preserving the central return contract;
the renderer must pass the exact opaque selection rather than asking Review to
choose the branch's latest document again. Promotion does not run independent
review. **Request independent review** remains a
separate explicit action in central Review for a live selected session,
through its existing authenticated sidecar route and path revalidation. Merely
opening, scrolling, refreshing, or closing Document does not change approval
state, submit a prompt, or mark a review complete. If the selection is no
longer valid, promotion fails closed rather than choosing another artifact.

The terminal's xterm instance, WebSocket attachment, PTY, replay, scrollback,
selection, and input path retain their existing ownership. Opening the side
preview changes shell presentation only. The temporary narrow page hides the
terminal visually without disconnecting it; return shows the same runtime.

## Proposed canonical amendments and implementation plan

After owner approval, amend the [MVP shell and artifact section](../../../specs/orkworks-mvp.md),
the [session document spec](../../../specs/session-plan-review.md), and
[ADR 0083](../../adr/0083-inspector-overlay-and-pin.md) to record Document as
another content mode of the fixed inspector, its narrow presentation, and its
exact-session read/review boundary. ADR 0083's geometry and preference decision
remain intact. Update the accepted
[application-shell navigation design](2026-10-05-application-shell-navigation-design.md)
only where its terminal-link and focus wording conflicts; keep this design as
the detailed design record. These amendments precede runtime implementation.

Implementation is scoped to three reviewable steps:

1. Add a transient Document mode and exact target/identity state to shell
   navigation. Route eligible terminal links and a separate Details preview
   control through the existing validated selection/read operations, while
   leaving **Review plan** central. Fence asynchronous results by workspace,
   session, branch, and selection.
2. Reuse the Review Markdown renderer in a read-only inspector body with
   explicit link policy, loading/error/refresh states, independent scroll,
   mode switching, and focus return. Keep the shared resize/pin/compact path.
3. Verify terminal link and Details activation, invalid/oversized/escaping
   artifacts, same and replacement targets, stale responses, branch/session/
   workspace changes, Review promotion and independent-review separation,
   keyboard/assistive behavior, wide/narrow/200% zoom, and uninterrupted PTY
   attachment/replay. Run the repository verification and required desktop code
   review before PR merge.

Plan review disposition: **Ready for implementation** after owner approval.
Dependencies 3/5 (shared shell and existing sidecar document API);
blast radius 3/5 (shared inspector and terminal-link route); state changes 2/5
(transient target plus existing explicit document pin); reversibility 2/5
(source/UI revert, no migration); uncertainty 3/5 (responsive and focus
behavior need live verification). Total 13/25. The first implementation step
must confirm that exact-selection Review promotion can use the existing
document read and review routes without a new filesystem authority. If it
cannot, revise this design before adding an endpoint.

The approved scope adds no general filesystem authority or new document
protocol. Any need for one requires a separate review before dependent work.
