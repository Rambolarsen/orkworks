---
type: Architecture Decision
title: Verify Claude conversation changes after clear
description: Require a matched pair of clear hooks and independent root identity evidence when terminal input cannot establish a Claude reset.
tags: [orkworks, sessions, claude]
status: draft
---

# Verify Claude conversation changes after clear

- Status: proposed
- Deciders: Repository owner (pending)
- Date: 2026-12-20

## Context

In [#3766](https://github.com/Rambolarsen/orkworks/issues/3766), exact resume
launched Claude with the saved ID. Claude later recorded a clear linking
the original conversation to a new one. OrkWorks retained the original ID.
Terminal redraws cannot establish which keys reached Claude or whether the
sidecar received a hook. An autocomplete selection can execute a command
without submitting its full spelling. Guessing from a prefix could authorize
an unrelated conversation.

The [Claude hooks reference](https://code.claude.com/docs/en/hooks#sessionend)
defines a clear reason on exit and a [clear source on entry](https://code.claude.com/docs/en/hooks#sessionstart).
Neither field proves root ownership or ties two deliveries together.
The [inventory comparison](../validation/claude-interactive-inventory.md)
already rejects mismatched IDs. Its process check alone is insufficient.

## Decision

Propose one exception to the exact-input rule in
[ADR 0073](0073-other-harness-prompt-attention-authority.md) for qualified
interactive Claude launches. Keep [ADR 0153](0153-harness-attention.md)
attention activation separate. Require explicit integration reconciliation
to add a synchronous SessionEnd hook scoped to clear. Existing installations
retain their behavior. Require the persisted harness to declare bare /clear.

1. Establish the original binding against a unique interactive inventory
   row and the sidecar-owned root process handle, PID and OS start time.
   Require an exact native ID match. Never adopt a pre-existing mismatch.
2. Accept only a validated SessionEnd(reason=clear) for that bound ID.
   Validate the managed hook, event payload, session capability, launch
   generation and current epoch under the existing transition fence.
   Give an existing typed reservation sole ownership, including on cancel
   or delivery failure. Never retry failed input through this path.
3. Otherwise retire the old ID durably before acknowledging the end.
   Reuse the committed reset transition to advance the epoch once, clear
   the old prompt tuple under existing provenance rules and block old
   reports and exact resume. Preserve manual titles and the launch generation.
   Use a distinct single-use pending state that ordinary registration and
   the typed reset handler cannot consume. Keep it in memory for at most
   ten monotonic seconds. Do not hold the transition lock across a probe.
4. Require a subsequent authenticated SessionStart(source=clear) for a
   different, previously unused ID in that same launch. Reject reversed,
   malformed, conflicting or stale evidence. Verify a fresh unique inventory
   match for the candidate on the same owned root after the start. Recheck
   process lifetime, generation, pending epoch and deadline before publishing
   a persisted binding. Ignore duplicates without extending the window.
   No activity, permission or prompt authority follows from this binding.

## Consequences

A missing end leaves the existing rule in force. After retirement, timeout,
exit, competing reset, revocation, restart or failed verification discards
the pending candidate and leaves exact resume unavailable. Never fall back
to the latest conversation. On persistence failure fence the session and
reuse existing retry handling. Block rollout if crash recovery could expose
a retired ID. Disabling this path drops pending evidence without restoring
retired IDs. No transcript reads, terminal guesses, new listener, automatic
hook installation or retrospective repair are permitted.

## Implementation and verification plan

1. Collect redacted disposable fixtures for typed and completed commands,
   fresh and exact-resumed launches, nested agents and rapid repeated clears.
   Confirm ordering, root continuity, bounded probe availability and timing
   within hook deadlines. If root ownership or durable retirement cannot
   be established, leave this path disabled.
2. Exercise the transition offline with fake time and injected persistence
   failures. Test both typed acknowledgement orders, cancellation, delayed
   old starts, PID reuse, missing rows, duplicate hooks and crash recovery.
   Require one epoch advance and exact resume only with the verified new ID.
3. Qualify opt-in hook install, reconcile, uninstall and rollback on each
   supported build. Bound the read-only probe by time and size, discard raw
   output and verify no credentials or conversation content enter logs.
   Compare without publishing attention before any separate UI rollout.
