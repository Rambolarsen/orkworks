---
type: Architecture Decision
title: Derive session attention from harness events
description: Prefer events from the running harness and use deterministic terminal recognition to fill coverage gaps.
tags: [orkworks, sessions, harnesses, peon]
status: stable
---

# Derive session attention from harness events

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-20

## Context

[Issue #3749](https://github.com/Rambolarsen/orkworks/issues/3749) follows
two opposite errors. A Claude Code build wait looked idle. After a separate
turn ended, a late Working inference outranked the process timer. Shortening
that timer risks interrupting long builds. Increasing it prolongs stale
activity. The harness knows more about a turn than a terminal summary does.

## Decision

For the [target contract](../../specs/orkworks-mvp.md#harness-driven-session-attention),
give the Rust sidecar one transition function per live runtime. Adapters
normalize observations. They never independently write attention. Reuse
the existing application boundary for serialized publication to live and
persisted state, including provenance and the entire prompt tuple.

### Select evidence per capability

Prefer a qualified same-session SDK subscription or plugin when it gives
correlated lifecycle events. Use supported hooks or native status frames
where they provide the established signal. Existing exclusive authority
takes precedence over adding another transport. Qualify the exact version, launch
mode, identity, ordering, disconnect and resume behavior in the
[harness register](../agents/harness-integration-contracts.md). A verified
native turn stream can cover activity while a separate hook covers prompts.
Keep each harness's existing trust and activation rules. A second transport
for the same event must not apply it twice.

An SDK must observe the exact running instance without starting another
turn, resuming a conversation, changing terminal ownership, broadening
permissions or exporting content. History reads cannot establish live
activity. Reject controller-only integrations for this path. No new SDK
dependency, transcript reader, credential access, network listener or
session-control capability is authorized here.

For uncovered facts, match only tested harness UI structures in bounded
current terminal output. Handle split frames, redraws and cancellation.
Exclude echoed commands, conversational guesses, generic spinners, replay
and unsupported layouts. Terminal evidence is unauthenticated and grants
no permission to act. Losing a stream requires explicit disconnection or
revocation evidence. Reconcile a current snapshot before resuming authority.
Silence cannot demote a protected source.

### Apply one transition

1. Check runtime generation, bound native identity, capability and turn
   boundary. Deduplicate by provider event or request identity where
   available. Reject stale, out-of-order and uncorrelatable clears. Never
   invent a turn identifier for an ambiguous event.
2. Process exit ends the runtime. Otherwise preserve user overrides and
   explicit agent ownership under existing rules. Keep validated unresolved
   requests until a matching resolution, eligible committed answer or
   authorized reset. One reply cannot clear another request.
3. Track foreground activity and outstanding delegated jobs independently.
   Prefer stable job IDs. Treat a terminal count as a snapshot, never an
   increment. Do not add a count to native jobs or decrement it on replay.
   A ready parent with two jobs stays Working after one finishes. Recheck
   readiness when the last finishes because the parent may resume.
4. Without a protected state, apply qualified prompt, failure, blocked,
   capacity and work evidence under the existing display precedence.
   Require positive readiness for Idle. Expired fallback evidence yields
   Unknown unless stronger evidence remains. Recheck timers at commit.
   Keep Unknown out of idle counts, automated close and archive decisions.
5. On reset, restart or runtime replacement, invalidate old observations,
   outstanding timers and in-flight callbacks. Rebuild from current evidence.
   Preserve historical outcomes. Never reuse a persisted Working guess.

### Integration boundaries

- **Claude Code first.** Test same-session SDK access before choosing a
  transport. The [Claude SDK fixture](../validation/claude-saved-review-evidence.md)
  exercised saved history only. It found partial children and ambiguous IDs
  after resume. Require a live event or current snapshot bound to the parent.
  Preserve notification authority and existing pre-activation
  restrictions. A Stop hook can be blocked. A subagent stop says nothing
  about parent readiness. Prove shell and subagent lifetimes separately.
  Use the existing background footer only as bounded supporting evidence.
- **OpenCode.** Reuse the installed V2 plugin's execution and request IDs.
  A model step ending does not complete a turn.
- **Codex and Antigravity.** Preserve [Codex terminal status](0093-codex-terminal-program-status.md)
  and the version and launch gates in the register. This decision does
  not activate dormant controllers or change native clear authority.
- **Copilot and other harnesses.** Keep [#3165](https://github.com/Rambolarsen/orkworks/issues/3165)
  separate. Require evidence of main-turn readiness. A task completion
  notification cannot substitute for it.

## Consequences

Attention remains available when Peon is disabled or slow. Unsupported
versions can show Unknown more often. The desktop must stop treating absent
attention as Idle for migrated runs. Protect active retention explicitly.
Peon alert dismissal remains available for eligible legacy alerts under
[ADR 0152](0152-dismiss-peon-alert.md). Migration must never convert a
dismissal into a persistent override.

Existing decisions remain in force until each migration. Before activation, record
the exact amendments or supersessions for each affected producer and consumer.
Use the [rollout plan](../superpowers/plans/2026-12-20-harness-attention.md)
to compare behavior and recover per harness.
