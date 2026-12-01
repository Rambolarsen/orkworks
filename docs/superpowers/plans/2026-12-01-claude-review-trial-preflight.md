---
type: Qualification Plan
title: Claude review trial preflight
description: Source-only preflight and entry checks for qualifying one delegated Claude review through the existing live handoff.
tags: [orkworks, claude, review, qualification]
status: draft
workflow_status: investigate
---

# Claude review trial preflight

[#2550](https://github.com/Rambolarsen/orkworks/issues/2550) tracks a receipt
that could prove which approved plan revision produced a selected Claude
child report. When asked to approve the
[qualification design](../specs/2026-12-01-claude-review-evidence-producers-design.md)
as the basis for a bounded plan, the owner replied “keep going.” This plan
interprets that reply as approval to draft the plan.

**Disposition — Investigate.** The source preflight identifies a stop before
live execution. The existing terminal route has no qualified producer that
binds a specific acknowledged approval to a Claude prompt.

## Source preflight

Inspected OrkWorks at `16802a6b4949173ce640fabe70815e873aef520a`.
The branch-document handoff revalidates the selected content and sends a
path. After acknowledgment it records a generic delivery event. The
legacy path also sends a path and records a delivery event.
Neither event carries the approved digest, unique request identity or native
prompt identity. [Branch-document handoff](https://github.com/Rambolarsen/orkworks/blob/16802a6b/crates/orkworksd/src/branch_documents_application.rs#L409-L498) · [Legacy handoff](https://github.com/Rambolarsen/orkworks/blob/16802a6b/crates/orkworksd/src/session_application.rs#L4670-L4773)

The runtime command carries text and an acknowledgment channel with
`Result<(), ()>`. The PTY writer supplies the result of the write operation.
On success the result confirms delivery to the PTY boundary. Claude's prompt
and tool identities come from its own interfaces and do not flow back through
that acknowledgment. Two approved requests and one manually submitted prompt
can therefore have identical content with no shared owner-proven identity.
[Runtime enqueue and acknowledgment](https://github.com/Rambolarsen/orkworks/blob/16802a6b/crates/orkworksd/src/runtime/terminal_runtime.rs#L844-L909) · [PTY writer](https://github.com/Rambolarsen/orkworks/blob/16802a6b/crates/orkworksd/src/runtime/session_runtime.rs#L477-L595) · [Claude hook fields](https://code.claude.com/docs/en/hooks#common-input-fields)

The [saved-read evidence](../../validation/claude-saved-review-evidence.md)
also shows directory-key collisions and linked-worktree search. A matching
native ID returned by the SDK needs independent worktree proof.
The [structured SDK experiment](https://github.com/Rambolarsen/orkworks/issues/2550#issuecomment-7303466477)
qualified serialization and preservation of fixture-supplied IDs over an
in-memory peer. It submits through a separate route and supplies no proof
for the live terminal acknowledgment or the child’s actual input.

## Trial entry and bounded evidence

- Identify a trusted producer that can join the sidecar-owned approval,
  exact digest and writer acknowledgment to one Claude-owned prompt and
  Agent invocation without relying on strings, timing or transcript order.
  Verify that control observations for ordinary typed or queued prompts do
  not acquire the same identity. Stop at the first unsupported join.
- Once a candidate exists, pin one Windows x64 profile, exact Claude binary
  and SDK versions, and an owned scratch workspace with one selected worktree
  and one linked-worktree decoy. Use only synthetic Markdown. Record the
  number of cases, elapsed-time cap, observer limits, retention, and cleanup
  owner in the route-specific run request before execution.
- Require the design’s positive and negative checks for actual child input,
  interruption, duplicate or unrelated children and historical reads
  after observer teardown. A complete receipt must tie all three stages to
  the same approval. End the trial with unavailable on missing evidence.
  Keep only local provenance, digests, verdicts and any proven bounded excerpt.

The current execution budget is zero native attempts and zero model calls.
The preflight adds no producer, hook, prompt change, fallback, or storage.
A structured submission would change the user-facing delivery route and
requires its own scoped design decision. It is a candidate for that decision
if the owner chooses to advance beyond the existing terminal route.

## Review disposition

Dependencies **5** because separate OrkWorks and Claude owners must supply a
trusted identity at the handoff. The written assessment is isolated, with no
state changes and local reversibility. For a future live trial, blast radius,
state changes and reversibility remain **unknown** until the observer and
cleanup route are concrete. Uncertainty **5** because the indispensable native
join has no qualified producer. The live-trial score is incomplete.
