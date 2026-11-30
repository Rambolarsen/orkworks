---
type: Design
title: Current summary consistency and Activity history preservation
description: Proposes a compatible summary migration that preserves existing Activity history and recommendation links.
tags: [orkworks, sessions, metadata, activity]
status: stable
---

# Current summary consistency and Activity history preservation

Accepted by the owner on 2026-11-30 after [PR #2373](https://github.com/Rambolarsen/orkworks/pull/2373).
[ADR 0126](../../adr/0126-preserve-activity-history.md) records the accepted
compatibility slice. The source audit and delivery plan below retain their
original baseline. Runtime implementation remains tracked in #313.

[Issue #313](https://github.com/Rambolarsen/orkworks/issues/313) tracks
current-summary consistency and retirement of history storage where the
same information is already available elsewhere. In this proposal a user
can resume or inspect an older session and see its existing Activity
entries, in the same order and with the same recommendation links. A
current summary remains useful for handoff only when its own provenance
is complete.

## What the current source establishes

At `0fc1d8c0`, the [MVP current-summary contract](../../../specs/orkworks-mvp.md#current-summary-snapshot)
describes a future state without a checkpoint writer or route.
[ADR 0042](../../adr/0042-workflow-observations-replace-summary-checkpoints.md)
records the compatibility bridge pending #313. Source still appends
checkpoints and serves them to Activity. The desktop fix in
[#2362](https://github.com/Rambolarsen/orkworks/issues/2362) owns how the
renderer reacts to a failed refresh.

- **Current summary.** Session metadata already stores the text and three
  provenance fields. The [explicit agent patch](https://github.com/Rambolarsen/orkworks/blob/0fc1d8c0916dc0dc6960fadfe96ccc151d2a348b/crates/orkworksd/src/metadata/agent_patch.rs#L447-L464)
  writes or clears the tuple. The independent
  [Peon merge](https://github.com/Rambolarsen/orkworks/blob/0fc1d8c0916dc0dc6960fadfe96ccc151d2a348b/crates/orkworksd/src/metadata/internal_mutations.rs#L389-L398)
  preserves active agent and user summary ownership. The
  [attention merge](https://github.com/Rambolarsen/orkworks/blob/0fc1d8c0916dc0dc6960fadfe96ccc151d2a348b/crates/orkworksd/src/metadata.rs#L2232-L2281)
  can also write the tuple and owns the narrow OpenCode prompt recovery.
- **Input and reset gap.** The normal delivered-terminal path calls
  [input-topic bookkeeping](https://github.com/Rambolarsen/orkworks/blob/0fc1d8c0916dc0dc6960fadfe96ccc151d2a348b/crates/orkworksd/src/session_application.rs#L2296-L2329)
  or the [label reset](https://github.com/Rambolarsen/orkworks/blob/0fc1d8c0916dc0dc6960fadfe96ccc151d2a348b/crates/orkworksd/src/session_application.rs#L2736-L2794).
  The former records last input and may seed the label, and the latter
  updates topic state. Both keep the prior current-summary tuple on this
  path, despite the MVP's requirement to clear it for accepted
  descriptive input and label resets. The existing individual summary
  and label tests do not establish this combined behavior.
- **Activity history.** The
  [read projection](https://github.com/Rambolarsen/orkworks/blob/0fc1d8c0916dc0dc6960fadfe96ccc151d2a348b/crates/orkworksd/src/session_application.rs#L2601-L2632)
  selects rows with text and source from the existing session's NDJSON
  events. It preserves append order and returns timestamp, nullable
  confidence, source, text and optional recommendation ID. Taskmaster
  completion writes a [distinct event](https://github.com/Rambolarsen/orkworks/blob/0fc1d8c0916dc0dc6960fadfe96ccc151d2a348b/crates/orkworksd/src/session_application.rs#L1655-L1676)
  with a note and recommendation ID. Earlier observations and that link
  cannot be reconstructed from the latest summary or workflow evidence.
- **Commit boundaries.** The attention writer appends a qualifying
  checkpoint before replacing the staged session record. Peon writes
  metadata first and then attempts the checkpoint, logging a history
  append failure. Recommendation completion has its own append and
  rollback path. These are distinct operations. The existing store does
  not provide a single atomic transaction across the session record and
  event file.

## Proposed migration

**Make the existing four fields one logical snapshot.** Keep the flat
persisted JSON and IPC fields. Use one sidecar-owned operation for
authorized replace, clear or preserve, inside the caller's existing
metadata transaction. Replace or clear all four fields together and
mirror the committed tuple to the current generation. Keep admission,
source precedence and stale-write fences with the existing owner of each
signal. A newer attention update cannot supply summary provenance by
implication. A write that loses admission cannot clear or replace the
current summary.

Treat the durable record as one of these states on read:

| Stored fields | Display | Handoff evidence |
| --- | --- | --- |
| Nonblank text, source `agent` or `peon`, finite confidence in 0–1, and a valid RFC 3339 observation timestamp | Show the text | Eligible for an authorized handoff consumer |
| Nonblank text with missing or invalid provenance, including historical source aliases | Show the text as legacy context | Exclude |
| Missing or blank text | No current summary | Exclude |

Legacy reads make no writes and never borrow a timestamp, confidence or
source from another field. A valid later write replaces the whole tuple.
Preserve the current `codex_hook` summary source alias for compatibility,
including for new authenticated Codex attention messages. It remains
displayable and ineligible as evidence in this slice. Reclassifying it as
`agent` can change Peon replacement eligibility and needs a subsequent
decision. Ordinary attention messages and Peon writes retain their
existing admission and precedence rules. For attention messages keep the
existing sidecar receipt timestamp as the summary timestamp. A validated
native timestamp still governs existing stale-report checks. Substituting
it as the summary timestamp would change the OpenCode prompt-clear
comparison and is outside this slice.

Clear after the existing accepted, non-sensitive descriptive input
classification, independently of whether the input seeded a title. An
accepted declared label reset clears the summary even when the user-owned
title stays intact. Keep the permission-confirmation, failed or partial
delivery and non-descriptive input behavior. Use the existing accepted
input and generation fences, rather than the label epoch, for the summary
write. The clear must apply within the in-scope input commit, reject an
old generation or workspace, and preserve any summary that won a newer
commit. A Peon scan captured before the accepted input must likewise
fail summary admission after the clear. Respect existing validated native
event ordering when available. Unversioned legacy writers retain their
existing limits and supply no stronger causal guarantee. Exercise both
race orders through the production entry points before enabling the
clear. Keep the narrow OpenCode prompt clear and preserve the last
coherent summary when a session ends.

This slice defines the eligibility projection and tests its contract.
Current-source inspection did not identify an enabled Taskmaster handoff
that consumes the four-field session summary. Adding a consumer or
granting handoff authority is outside the proposal.

**Retain Activity in the existing event file.** The compatibility
migration keeps the current reader, route and writers. Every existing
renderable row remains readable in append order, including identical
timestamps, nullable confidence, unrecognized historical source strings
and an optional recommendation ID. Keep recommendation IDs as stored, even if the target was deleted.
The note remains readable and existing navigation handles unavailable targets. Skip
malformed or ineligible rows as the current reader does. An orphan log
stays hidden. A current-summary update or clear cannot erase history.

No rewrite, backfill, marker, parallel history store or one-time
conversion is needed. The existing session deletion and retention
owners continue to govern the event file. A restart can continue using
the same data, and reverting the application requires no reversal or
repair. Retention or forget during a read follows the existing workspace
and session ownership rules. The accepted [SQLite storage contract](../../../specs/session-storage.md)
keeps event history external. This proposal neither activates that
store nor changes its cutover plan.

**Retire only proven duplicate producers or storage in a later slice.**
The history projection can contain a recommendation completion and
multiple meaningful progress checkpoints over the lifetime of a session.
The current summary and workflow observations cannot replace it. Keep
existing production until a specific candidate has a reader/writer
inventory, byte and visible-row parity across restart, and a checked
rollback. If retirement would reduce future Activity rows, obtain a
separate decision that describes the user-visible loss or its replacement.
Keep Taskmaster completion event retry and history failure behavior
covered. A typed summary helper alone is not evidence of a safe
two-file transaction or a reason to remove the checkpoint cache.

## Bounded delivery plan

1. Agree on retaining Activity and its current producers during the
   compatibility slice. Record the decision in a new ADR that supersedes
   only the conflicting history clauses of ADR 0042. Reconcile the MVP,
   domain entities and runtime/API descriptions with what the approved
   design preserves. Keep #313 open for any later justified retirement.
2. Consolidate the summary tuple in the Rust metadata owner, with tests
   that cover generation replacement, stale updates, live/durable
   agreement, legacy and invalid provenance, null clear, and independent
   attention writes. Exercise accepted and rejected actual input and
   label-reset paths. Expose an internal eligibility projection. Verify that it excludes legacy
   and unknown provenance and accepts complete ended-session snapshots. No
   new Taskmaster consumer or public schema change is needed.
3. Exercise the existing history endpoint and desktop fixture on a
   mixed legacy log through restart. Include historical source values,
   same-time rows, a Taskmaster completion with a recommendation ID,
   malformed or incomplete rows, and an orphan log. Verify existing
   append failure and retry behavior, session deletion and permission
   boundaries. Confirm full repository checks and current-diff review.
   Subsequent retirement requires its own evidence and approval.

Design disposition is **Accepted** for the compatibility slice. Dependencies
are moderate (3) because metadata, application and compatibility reads
must agree. Blast radius is moderate (3) because current summaries span
live and historical sessions. State changes are low (1) with the same
file format and no migration writes. Reversibility is low risk (1)
because existing records remain readable after an application revert.
Uncertainty is moderate (3) because several input/reset producers and
eligibility classification still need contract tests. Total 11/25. The acceptance records product policy. Runtime and data delivery remain separate.
