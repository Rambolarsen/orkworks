---
type: Architecture Decision
title: Compare Claude delegated work through authenticated hooks
description: Limit the existing Claude report transport to a structural job comparison without attention authority.
tags: [orkworks, sessions, claude]
status: stable
---

# Compare Claude delegated work through authenticated hooks

- Status: superseded by [ADR 0164](0164-claude-foreground-readiness.md)
- Deciders: Repository owner
- Date: 2026-12-21

## Context

[The offline replay](../validation/claude-interactive-inventory.md#parent-and-delegated-work)
can keep a waiting parent Working. An inventory row alone lacks child
lifetimes. [ADR 0153](0153-harness-attention.md) requires comparison before
activation. A real hook lacks the fixture sequence and readiness guarantees.

## Decision

For [#3856](https://github.com/Rambolarsen/orkworks/issues/3856), use the
existing opt-in macOS Claude integration and authenticated harness-session
route. Reserve source `claude_jobs` exclusively for a `claudeJobs` observation.
Forward only the existing native identity, launch generation and confidence
plus event kind, a digest of a child ID where applicable and a bounded
parent task presence signal. No raw command, prompt, agent type, task name,
transcript or directory crosses the reporter boundary.

Validate the live capability, persisted and live harness, active lifecycle,
generation and already bound identity under the prompt transition fence.
Reject reset reservations. Compare only in memory on the launch authority.
Discard the tracker on reset, revocation and replacement. Log only categorical
comparison results. No new credential, listener, persistence, identity
registration, attention update or cleanup permission follows from this message.

## Consequences

Delivery can be missing, replayed, out of order or blocked. A positive
delegated-work observation can disagree with the displayed status. Absence
cannot prove readiness. Do not sample inventory in the hook or infer Idle.
Older installations keep working until explicit integration setup. Uninstall
removes owned entries. Older Claude receivers reject the new source.

## Implementation and verification

1. Exercise the reporter with disposable payloads and a loopback receiver.
2. Test the authenticated branch, unchanged identity and metadata, invalid
   inputs, overlapping children, reset and lifecycle fences.
3. Check install, reconcile, worktree inheritance and uninstall. Keep
   publication disabled pending qualified live traces and consumer rollout.
