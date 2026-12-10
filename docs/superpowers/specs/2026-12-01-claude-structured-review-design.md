---
type: Design Proposal
title: Structured Claude plan review
description: Proposed separate approved snapshot review with a fresh Claude Agent SDK parent and exact report attribution.
tags: [orkworks, claude, review, qualification]
status: draft
workflow_status: accepted-for-qualification
---

# Structured Claude plan review

[#2570](https://github.com/Rambolarsen/orkworks/issues/2570) explores a route
for the selected-session Review surface to show the original findings of one
explicitly approved Claude subagent review. When asked whether to explore a
separate structured SDK submission in writing, the owner replied “keep going.”
This draft treats the reply as approval to explore the design.

The [terminal-route preflight](../plans/2026-12-01-claude-review-trial-preflight.md)
ends at a PTY write acknowledgment with no native prompt identity. The
[SDK transport fixture](https://github.com/Rambolarsen/orkworks/issues/2550#issuecomment-7303466477)
sent a request UUID and exact synthetic text to a scripted peer and preserved
correlation fields the peer supplied. It exercised no native prompt
acceptance, child input, completion or saved read.

## Separate action and ownership

Offer a separately approved structured review of the exact revision shown in
the selected session. The confirmation states that the approved document
snapshot goes to a new Claude review session. Keep the existing send-to-session
action and its direct review behavior. Each action has its own authorization.
A missing or unsuccessful structured run yields an unavailable report.

For this route, the selected OrkWorks session remains the document and display
context. An owned, fresh SDK session is the native parent. It has a distinct
identity from any live coding session and carries no conversation history or
authority from that session. This is a proposed extension to the
[selected-session review contract](../../../specs/session-plan-review.md#proposed-claude-saved-review-attribution).
It preserves the requirement to prove one exact native parent, turn, invocation
and completed output for that request.

The sidecar owns the request independently of the window, current selection
and lifetime of the original coding runtime. The authorized Review surface
can find and cancel the exact request again after navigation. Deletion of
the selected session, loss of the bound worktree or retirement of the
workspace owner revokes an unfinished request. If the SDK must run in an
isolated scratch directory, the sidecar binds that exact owned native
instance and saved-data scope to the independently validated source
worktree. Scratch location and an SDK directory lookup do not establish the
source binding.

## Request and input evidence

1. At explicit approval, the sidecar revalidates the exact workspace,
   worktree, selected document and displayed revision through the existing
   document admission boundary. Capture one bounded UTF-8 Markdown snapshot
   and its digest. Allocate a unique sidecar request ID and a distinct SDK
   user-message UUID for this request. Two approvals of identical bytes still
   get different identities. If the selection or bytes change before
   admission, require a fresh approval. Changes after admission do not
   change the approved snapshot.
2. The sidecar owns one SDK query for that request. The immutable snapshot
   travels as a bounded content block with the review instruction. A future
   qualification must prove the Claude-owned accepted prompt belongs to the
   submitted UUID in the exact owned session. Require unambiguous correlation
   on the relevant native frames and join it to the specific Agent tool call.
   Reject missing, competing or merged prompt identities. Fixture echo and
   SDK submission alone are insufficient. [Claude SDK message types](https://code.claude.com/docs/en/agent-sdk/typescript#sdkusermessage)
3. The native evidence must establish that the specific child received the
   entire approved content block in the input context that produced the
   completed report, including any proven byte-preserving mapping through
   the transport. Use that snapshot as the sole revision under review.
   If another version enters the reviewer context, or the block arrives
   only after the report boundary, the report is unavailable. A parent echo,
   a named path, a model assertion and a digest computed by reopening the
   file leave this unresolved. Qualify with synthetic content that distinguishes Unicode,
   line endings, omissions and edits. Stop before proposing this route for
   real documents if the selected native interface cannot prove child input.

Use one foreground review child for the first candidate. The isolated review
has no workspace editing, shell, network tools, user hooks, plugins, MCP
servers or inherited conversation. Qualify effective settings and permission
enforcement for the installed profile separately. The model transport is a
separate approval in any run plan. The owner must name which exact binary,
SDK, operating system and provider are in scope before a native trial.

## Completion and saved read

Require a successful result for the exact parent Agent tool call and one
unique completed child output for that invocation. If Claude delivers the
report through a handback, bind the handback to the same invocation and
require the parent success. Closing text and a background task notification
alone leave the report unresolved. [Claude SDK Agent tool results](https://code.claude.com/docs/en/agent-sdk/typescript#sdkusermessage)
· [Claude handback and stop](https://code.claude.com/docs/en/hooks#subagentstop-input)

The sidecar serializes cancellation, source revocation and publication for
each exact request. A cancellation accepted before publication fences later
results, aborts the query and requires cleanup of the owned process and
children. Unresolved termination stays unavailable and cannot trigger a retry.
Cancellation after completed publication preserves the historical result.
After owner loss or restart, expose only a proven completed publication.
An unresolved attempt cannot resume or publish on the replacement owner.
Ambiguous delivery and late results cannot trigger another launch. A separate
attempt requires a fresh approval.

Before first publication, end the SDK process and observer. Trusted live
observations may establish the approval, native invocation and actual input
joins. The cold verifier uses that original provenance to resolve the exact
saved output through the authorized read path and verify its identity against
the original completed report. An observer-only transcript or cached excerpt
cannot supply the saved output. An earlier revision stays labeled when
the selected document changes. If the authorized read cannot recover one
original report boundary, show unavailable. Retain only the minimum local
provenance and bounded excerpt after qualifying the saved path. Native saved
data, raw tool payloads and credentials are outside the report record. The
[saved-read fixtures](../../validation/claude-saved-review-evidence.md)
show why a matching SDK directory lookup or child ID is insufficient by
itself. Record shape, native saved-data eligibility and retention need their
own design before implementation.

## Qualification and decision

A bounded native trial would need to prove distinct approvals of the same
bytes, distinct revisions at the same path, complete actual child input,
wrong-worktree and cross-request refusal, unique completion, cancellation
and historical read after exit. The
[evidence producer design](2026-12-01-claude-review-evidence-producers-design.md#qualification-observations)
supplies the other negative cases. Pin the allowed attempt count, duration,
native scratch contents, evidence bounds and cleanup owner in a reviewed
run plan. A scripted peer remains eligible only for transport checks.

Approve the separate action, fresh native parent and snapshot-based evidence
boundary before drafting a route-specific native qualification plan. This
proposal supplies no runtime or provider authorization.

## Scoped owner acceptance — 2026-12-10

In response to the explicit design decision for #2570, the owner said
“i approve” to the separate structured Claude review action, fresh native
review parent, immutable approved plan snapshot and restricted permission
model. The existing send-to-current-session action remains unchanged. This
accepts the above product direction and exact request/input/completion,
cancellation, historical-read and unavailable-result boundaries for further
technical qualification, not a production implementation or activation.

A review requires its own explicit approval; the fresh review session
receives no existing coding-session conversation or authority. No workspace
edits, shell commands, network tools, user hooks, plugins or MCP servers are
permitted in the isolated review. The proposed native proof must still
establish the exact approved snapshot in the actual foreground reviewer input,
unique successful completion, cancellation settlement and the cold saved
read. Failure or ambiguity must remain unavailable.

Reuse the existing [Windows loopback trial proposal](../plans/2026-12-01-claude-structured-review-windows-trial.md)
and [offline provisioning preparation](../plans/2026-12-05-claude-offline-provisioning-controller.md).
The existing synthetic readers and guest prerequisites remain unqualified
for real media or native execution; no additional launch allowance follows
from this acceptance. The next qualification handoff is to resolve the
remaining exact runner, installed-image, source-owned evidence, cleanup and
permission controls, then review a frozen run packet. The owner must separately
approve any provisioning, guest boot, native Claude start or model transport.
Storage/retention and the concrete runtime integration remain separately
reviewed designs. The distinct legacy handoff evidence-producer proposal in
#2550 is not independently approved by this decision.
