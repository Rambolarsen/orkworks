---
type: Design Proposal
title: Claude review evidence producer qualification
description: Proposed source and qualification checks for linking one approved plan revision to one completed Claude review.
tags: [orkworks, claude, review, qualification]
status: draft
workflow_status: proposed-for-scoped-owner-review
---

# Claude review evidence producer qualification

[#2550](https://github.com/Rambolarsen/orkworks/issues/2550) follows the
[Claude attribution requirements](../../../specs/session-plan-review.md#proposed-claude-saved-review-attribution)
and the [Windows saved-read evidence](../../validation/claude-saved-review-evidence.md).
When asked to approve the evidence requirements for further design, the owner
replied “keep going.” This proposal interprets that reply as approval to draft
the qualification design. The first candidate is one explicit delegated
review of a small synthetic Markdown document in one selected Git worktree,
using the existing live handoff. Preserve the ordinary handoff and direct review.

## Evidence owners

| Join | Evidence needed | Current boundary |
| --- | --- | --- |
| Approval to acknowledged delivery | The sidecar binds a unique request to selected workspace, worktree, OrkWorks session, live native parent and digest of the approved document. Each approval has its own identity, including repeated approval of the same bytes. | The branch-document path checks the current content at admission and sends a path. The legacy route checks readability and sends a path. Their audit events acknowledge delivery without a revision-bound native identity. [Branch document source](https://github.com/Rambolarsen/orkworks/blob/2b20adc9/crates/orkworksd/src/branch_documents_application.rs#L409-L498) · [Legacy source](https://github.com/Rambolarsen/orkworks/blob/2b20adc9/crates/orkworksd/src/session_application.rs#L4670-L4773) |
| Delivery to native turn and invocation | The native owner proves which prompt consumed that handoff and which exact Agent tool call it made. Correlation must distinguish a typed or queued identical prompt from the approved handoff. Verify workspace and worktree independently of the SDK directory filter and native working-directory string. | The documented hooks expose prompt and tool identities on relevant events. They supply candidate observation points. The OrkWorks hook definitions cover lifecycle, attention and Write/Edit plan paths. The first unsupported native join is proving that the acknowledged handoff produced the observed native prompt. [Claude common hook fields](https://code.claude.com/docs/en/hooks#common-input-fields) · [OrkWorks hook source](https://github.com/Rambolarsen/orkworks/blob/2b20adc9/crates/orkworksd/src/harness/integrations/claude.rs#L50-L111) |
| Invocation to actual reviewer input | The native owner proves the full approved document entered the selected child invocation. Any normalization between disk bytes and observed input needs a verified mapping that distinguishes the candidate revisions. | Reading the file again beside a hook proves the local file at that instant. Observing a path, a partial read, a parent read without transfer evidence, or a model assertion leaves the child input unresolved. |
| Invocation to saved completion | The native owner proves successful final delivery of the same invocation and exports one child identity and one bounded original report span. The saved-read verifier uses that provenance after exit and distinguishes it from later output. | Agent completion and subagent stop are candidates for different facts. A stop can precede further work, and the closing message can differ from an explicit handback. The SDK can project a newer tool ID over earlier rows. Join through exact invocation identities and the delivered result. [Claude completion hooks](https://code.claude.com/docs/en/hooks#posttooluse) · [Claude subagent stop](https://code.claude.com/docs/en/hooks#subagentstop) |

## Candidate and stop conditions

First qualify source capture on the current path handoff, using a bounded
observer for the exact synthetic request and selected native session. The
trial first needs an owner-observed request and digest at approval and an
acknowledgment tied to that same request. The current audit cannot supply them.
If that prerequisite is absent, stop before native correlation. Otherwise
verify the request-to-native-prompt join before interpreting downstream events.
Use a hook field only when the qualification proves its origin and identity
in the selected runtime. The ordinary session reporter credential authenticates
a session-level capability. It does not independently attest native process
origin. Do not join by comparing prompt strings, timing or transcript order.

If the native owner cannot establish the handoff or actual child input on this
route, record that join as unavailable. A transport that supplies an explicit
request identity and delivers an approved snapshot directly to the reviewer is
a separate design option for owner review. A snapshot digest by itself still
does not establish receipt. If live completion resolves but saved reads lose
the original boundary, pin the missing original evidence before proposing any
local record or retention policy. Shut down the live observer before the
historical read. Use the authorized saved-read path with the exact verified
native session and child IDs. The verifier may receive only original
owner-proven provenance that the proposed design can explain and preserve.
If the saved path succeeds only with trial-only observations or an already
copied excerpt, record live candidate evidence and leave historical
qualification unavailable.

A future run plan must pin the exact Claude binary and SDK, operating system,
worktree and native authority controls. It must state event and payload bounds,
maximum trials and duration, and cleanup ownership. Keep only bounded local
digests, provenance and the supported report excerpt. Raw prompts, transcripts,
credentials and tool payloads stay outside the retained evidence. Return
unavailable on missing, contradictory or untrusted proof.

## Qualification observations

- Prove complete handoff-to-report chains for two approved revisions at the
  same path and for two separately approved reviews of identical bytes. Swap
  their results and replay an identical typed or queued prompt. Only the
  original approvals resolve.
- Edit the file after approval. Compare verified delivery of the original
  bytes with input that contains the new bytes, partial bytes or an unresolved
  parent-to-child transfer. Only verified original input qualifies.
- Exercise a linked-worktree session with matching plan path and content, an
  unrelated Agent call, missing or late events, and two children that claim
  the same parent. The independently bound worktree must reject the matching
  linked-worktree decoy. Other missing ownership or ambiguity yields unavailable.
- Compare success, failed parent result, interruption, stop followed by more
  work, and report handback followed by closing text. Publish the bounded
  delivered report for the successful invocation alone.
- After parent exit and after a separately arranged child resume, require
  identical original report provenance for a historical read. Missing or
  collapsed original boundaries yield unavailable.

## Owner decision

Approve this qualification design before selecting an observer or writing a
runnable trial plan. Runtime evidence, installed hook changes, snapshot or
prompt changes, durable record shapes and activation each remain pending.
