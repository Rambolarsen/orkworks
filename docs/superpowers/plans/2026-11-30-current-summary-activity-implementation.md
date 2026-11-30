---
type: Implementation Plan
title: Consolidate current session summaries while preserving Activity
description: Scoped delivery and verification plan for the four-field session summary and the existing Activity history contract.
tags: [orkworks, sessions, metadata, activity, implementation]
status: draft
workflow_status: proposed
---

# Consolidate current session summaries while preserving Activity

Track delivery in [#313](https://github.com/Rambolarsen/orkworks/issues/313).
The accepted [compatibility design](../specs/2026-11-30-current-summary-and-activity-history-design.md),
[ADR 0126](../../adr/0126-preserve-activity-history.md), and
[MVP contract](../../../specs/orkworks-mvp.md#current-summary-snapshot)
define the outcome. The product decision is accepted. This plan is proposed
for scoped owner review before runtime changes.

Pass when the sidecar publishes the summary text and its three provenance
fields as one logical snapshot, an accepted new instruction clears the prior
snapshot without erasing its Activity entries, and a legacy session can still
show the same Activity rows after restart and application rollback.

## Boundaries

- Keep flat session JSON and IPC fields. The existing format 1 metadata store,
  session write lane, and live session projection own this slice. SQLite
  cutover remains governed by the [session storage contract](../../../specs/session-storage.md).
- Keep the current event log, `GET /sessions/:id/summary-log`, and all existing
  checkpoint and recommendation completion producers. Keep the existing
  independent metadata and event append failure boundaries.
- Use the eligibility projection internally as a read contract. No Taskmaster
  handoff consumer, data rewrite, retention change, or producer retirement is
  part of this plan. Preserve the last coherent snapshot when a session ends.

## Delivery

### 1. Own replacement, clear, and eligibility in metadata

- [ ] Consolidate the summary field changes in `crates/orkworksd/src/metadata.rs`
  and its `metadata/agent_patch.rs` and `metadata/internal_mutations.rs`
  producer paths. Preserve each producer’s existing admission and precedence
  before applying its replace, clear, or preserve decision. Reuse the existing
  `metadata/session_transactions.rs` write lane. Publish the durable result
  before mirroring the four fields together to the owning live generation.
- [ ] Keep the authenticated `codex_hook` alias and receipt timestamp, the
  distinct native reporting order checks, and the narrow OpenCode prompt
  clear. Exercise an explicit agent null, Peon precedence against an active
  agent or user-owned summary, ordinary attention without a message, and a
  descriptive replacement that the OpenCode recovery must preserve.
- [ ] Add an internal read projection for absent, display-only, and eligible
  snapshots. Use the accepted [eligibility table](../specs/2026-11-30-current-summary-and-activity-history-design.md#proposed-migration)
  as the oracle, including blank text, aliases, missing or invalid provenance,
  both confidence limits, and a complete ended-session tuple. Check that
  legacy reads leave file bytes unchanged. A failed or stale write must
  leave the durable and live summary at the last accepted value.

### 2. Qualify the input and Peon ordering before enabling the clear

- [ ] Trace the owned PTY acknowledgement in
  `runtime/terminal_runtime.rs::submit_input_with_admission` through
  `with_current_runtime_input`, `record_terminal_input_impl`, and the topic
  and reset transactions in `session_application.rs`. Reuse the existing
  classifier, sensitivity boundary, and runtime identity. The mutation
  must be independent of whether a label changes, including the
  `LabelSource::User` early return in `reset_session_topic`.
- [ ] Establish a testable baseline for the exact summary the accepted input
  can retire. At `98afdee6`, `WriteScope` has attention and work counters,
  but no summary counter. The record revision advances for unrelated writes.
  A label epoch, last-read tuple comparison alone, or whole-record revision
  alone cannot establish the required ordering. Prove a summary-write
  position that covers all in-scope producers under the existing writer lane
  before enabling the clear. Stop for a scoped decision if this needs a new
  storage field, lock order, or producer authority.
- [ ] Carry the existing Peon output capture identity from
  `runtime/peon_runtime.rs` to the `persist_peon_observation` application
  boundary and recheck it where summary persistence is admitted. The current
  earlier capture check and `AttemptContextView::is_current_with_session`
  are separate. The latter checks attempt and runtime ownership, without
  comparing the input/output boundary. Keep other Peon effects and legacy
  writer limits within their existing contracts. Follow the existing
  workspace then sessions synchronization and keep waits outside state locks.
- [ ] Drive the real owned input path with an acknowledgement and a bounded
  barrier, and Peon through the production persistence boundary. Pin the
  following outcomes before enabling either mutation.

| Fixture order | Expected result |
| --- | --- |
| Older summary, then accepted descriptive input | The four fields clear on disk and in the live handle, even if title seeding is skipped. |
| Input in flight, then a newer summary commits before bookkeeping | The newer summary survives. Repeat with equal text and observable fields to catch a value-only guard. |
| Unrelated metadata write between input preparation and clear | The earlier summary still clears. The unrelated field remains intact. |
| Peon capture before input, blocked before persistence until after the clear | The pre-input result cannot repopulate the summary. A newly captured eligible result can publish. |
| Accepted declared reset with a user-owned title | The four summary fields clear and the title remains unchanged. |
| Failed or partial PTY delivery, sensitive input, permission confirmation, hotkey, or workspace/runtime replacement | No summary clear or publication into a replacement generation. |

Persisted-record failures leave the live mirror unchanged. A confirmed PTY
delivery remains confirmed if bookkeeping fails, so a caller cannot resend
the input merely because clearing the summary failed.

### 3. Prove existing Activity compatibility

- [ ] Extend the `runtime/terminal_http.rs` summary-log route fixture and
  `session_application.rs` query tests. Load a mixed event file into a fresh
  workspace instance before and after the summary clear. Compare public rows
  in append order, with same-time rows, a historical source alias, null
  confidence, a recommendation ID even when its target is gone, malformed
  or incomplete entries, and an orphan log. Confirm byte-for-byte preservation
  across reads and a later current-summary mutation.
- [ ] Use the existing Activity scenario in
  `apps/desktop/tests/applicationShell.test.mjs` to check visible order and
  the stored recommendation link behavior. Keep refresh failure and stale
  selection coverage from [#2362](https://github.com/Rambolarsen/orkworks/issues/2362).
  Reuse the sidecar completion append failure and retry fixtures in
  `session_application.rs`. Verify the existing deletion and retention paths
  govern history and that a retired runtime cannot republish deleted state.

## Verification and review

Run the affected metadata, terminal input, Peon persistence, Activity route,
and recommendation completion tests after each relevant unit. Run the
existing Electron Activity fixture for the same public rows. Run
`bash scripts/verify-repo.sh`, relevant CI, and the repository code review
gate before runtime merge. Update source behavior claims only after those
checks. The compatibility slice does not close #313’s later retirement work.

| Dimension | Rating | Evidence |
| --- | --- | --- |
| Dependencies | 3 | The metadata writer, runtime input owner, Peon application, and existing Activity reader must agree. No independent deployment is required. |
| Blast radius | 3 | Summary reads span active and ended sessions. Writes remain inside the current sidecar owners and existing authority. |
| State changes | 1 | The plan keeps the stored fields and event format. There is no conversion or backfill. |
| Reversibility | 1 | The application can revert with the same persisted format and Activity bytes. A summary cleared by a valid runtime action is an ordinary committed result. |
| Uncertainty | 4 | The existing input and Peon fences are identified. A summary-specific ordering proof through acknowledgement and persistence is still missing. |

**Disposition: Ready for owner review.** Scope, compatibility, recovery, and
every accepted behavior have a delivery check. **Investigate** the Step 2
ordering before activating runtime clears. Reuse this review unless the
authority, format, or acceptance boundaries change. This document supplies
neither runtime approval nor evidence that the new behavior has shipped.
