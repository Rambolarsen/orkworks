---
type: Implementation Plan
title: Migrate live attention one harness at a time
description: Qualify native session signals and verify a deterministic fallback before replacing Peon attention.
tags: [orkworks, sessions, harnesses]
status: stable
workflow_status: approved
---

# Migrate live attention one harness at a time

A quiet Claude build stays Working. A finished turn returns to Idle on
confirmed readiness even if Peon reports Working later. Both results must
be identical with Peon enabled, disabled, delayed or unavailable.

Scope is [#3749](https://github.com/Rambolarsen/orkworks/issues/3749),
[the approved contract](../../../specs/orkworks-mvp.md#harness-driven-session-attention)
and [ADR 0153](../../adr/0153-harness-attention.md). This plan changes no
runtime behavior. Track implementation separately for each qualified capability.

## 1. Establish Claude Code evidence

Check the installed integration against the
[harness evidence register](../../agents/harness-integration-contracts.md).
Record the version and launch mode, whether the SDK can observe the live
terminal without control, which events carry identity and what is lost on
reconnect. Prefer existing qualified hooks when attachment is unavailable.
Use disposable synthetic sessions with permitted capabilities only. Store
sanitized fixtures with expected transitions, never real conversation text.

Cover fresh and resumed sessions, blocked Stop, permission and question
resolution, interrupt, overlapping jobs, shell versus subagent completion,
parent resumption and a normal fast answer during startup grace
([#884](https://github.com/Rambolarsen/orkworks/issues/884)). If a signal
cannot distinguish those cases, leave that capability unqualified.

## 2. Compare transitions without changing state

In the sidecar, feed the existing runtime generation and verified inputs from
`runtime/observed_status.rs`, `runtime/prompt_authority.rs` and
`runtime/claude_background.rs` into a pure transition function. Run it
beside current handling in the test harness first. Compare expected traces
against both projections. No second publisher, new event log or telemetry.

Replay duplicates, reordered callbacks, split terminal sequences, fake
footer text, disconnects, simultaneous prompts, stale timeouts and runtime
replacement. Assert that protected waits survive, final jobs do not end
a resumed turn, stale events do nothing and absent evidence stays unknown.
Require identical results across chunk boundaries. Investigate every
unexpected divergence before enabling publication.

## 3. Switch all consumers together for qualified Claude launches

Select one policy per runtime at launch. Route attention updates through
`session_application.rs`. In `runtime/peon_runtime.rs`, metadata merges,
final scans and capacity handling, isolate descriptive fields from all
state writes and scheduling decisions. Verify late responses cannot change
the prompt tuple, provenance, activity age or terminal outcome. Keep existing
history readable and skip activation on incompatible clients or storage.
Resolve any new wire representation through the protocol approval process
before introducing it.

Test live and persisted projections together with desktop sorting, counts,
notifications, manual overrides, dismissal, Taskmaster and retention.
A missing value currently becomes Idle in `apps/desktop/src/sessionSort.ts`.
The eligibility helper in `runtime/retention.rs` excludes Working without
requiring positive Idle. Require explicit ready evidence at warning and
close time, cancel pending warnings on uncertainty and prove no automatic
action follows a fabricated terminal signal. Run focused Rust and desktop
tests, then `bash scripts/verify-repo.sh` with both dependency sets installed.

## 4. Expand or roll back

Enable only after the fixture matrix, installed-session evidence, source
priority amendments and consumer checks pass. On a false clear, stale
resurrection or inconsistent projection, disable the affected launch policy
for new runs. Preserve current ownership until normal runtime replacement.
Reconcile from fresh evidence on restart without rewriting history or
reviving old Peon alerts. Repeat the same qualification for each harness,
starting with the existing OpenCode plugin. Remove legacy attention writes
only after every supported path has a tested replacement or explicit Unknown.

## Review

**Owner approved the design and plan on 2026-12-20.** The identified gap was the implicit Idle
conversion in sorting and the active retention path. Step 3 covers both.
Dependencies 4 (versioned external event producers), blast radius 5 (shared
attention and automatic cleanup), state changes 2 (runtime-local evidence
with existing history), reversibility 3 (launch selection and coordinated
consumer rollback), uncertainty 5 (live SDK attachment unproven). Total
19/25. The first implementation deliverable is evidence, with no production
subscription or authority change until the relevant capability qualifies.
