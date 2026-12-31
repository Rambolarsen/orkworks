---
type: Architecture Decision
title: Check Claude foreground readiness after completion
description: Combine a bounded asynchronous inventory sample with authenticated Claude job and prompt evidence.
tags: [orkworks, sessions, claude]
status: stable
---

# Check Claude foreground readiness after completion

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-28
- Supersedes [ADR 0157](0157-claude-job-comparison.md)

## Context

In an isolated macOS Claude Code 2.1.352 test, the parent ran Stop hooks
while a child was still working. Three active observations preceded two
inactive observations. The native session later showed idle while Peon
still reported working. These flags cannot distinguish a resumed parent
from one ready for input. The [inventory timings](../validation/claude-interactive-inventory.md)
also rule out waiting inside the hook.

## Decision

Retain ADR 0157's authenticated transport, data minimization and reset
rules. After accepting Stop or SubagentStop on Apple silicon, schedule a
bounded read outside the request. Reuse the verified sandboxed inventory
image and exact interactive PID and native UUID match. Drop superseded
observations and check the child, generation, binding, input, output and
attention ownership across the read. Keep the clear deadline and identity decisions independent. Preserve one
listing at a time. A concurrent clear can lose diagnostic evidence while
the listing slot is busy. It cannot wait for a four-second read.

An unresolved prompt takes priority. Busy foreground or outstanding jobs
mean Working. Only a fresh idle sample after an empty parent Stop with no
remaining work can suggest Idle. Missing evidence yields Unknown absent
stronger evidence. A sample cannot dismiss a request or authorize cleanup.

## Consequences

Follow [the approved rollout](../superpowers/plans/2026-12-20-harness-attention.md)
for [#4058](https://github.com/Rambolarsen/orkworks/issues/4058). Compare
categorical results first. Verify blocked stops, interrupts, resumed turns,
overlap and lost or reordered events before publishing. Switch qualified
launches and all consumers together under [ADR 0153](0153-harness-attention.md).
Peon then supplies descriptions only. Until qualification, keep current
attention ownership. Removing the observer requires no data migration.

## Amendment 2026-12-30 — match Claude prompts

Two empty Stop reports from different prompts can otherwise be identical.
For #4058 the owner approved adding an optional launch-scoped digest of
Claude's [prompt ID](https://code.claude.com/docs/en/hooks#common-input-fields)
to the existing authenticated submission and job routes. Keep the raw ID
in the reporter. Treat the digest as linkable within the launch. It supplies
no authentication, execution order or authority over attention.

Require a matching prompt for positive Idle evidence. Normally a submission
needs exactly one fresh committed input. Claude can also submit automatically
after delegated work. Allow a single fresh digest at unchanged input after
the [observed sequence](../validation/claude-interactive-inventory.md#automatic-submission-after-delegated-work).
Arrival order cannot prove causality. Keep prior child membership and busy
tasks across submissions. Require independent foreground evidence as before.
Discard prompt evidence on tracker reset and withhold Idle when the bounded
history fills. Older integrations still supply work evidence. Rollback
requires no migration. A legitimate finish can remain Unknown after a
permission answer or a same-prompt conflict.

Implement both reporters and the receipt-time comparison together. Verify
mixed versions, stale callbacks, SQLite admission, reset and child overlap.
Keep publication disabled pending installed-version evidence.

## Amendment 2026-12-31 — opt-in development attention

The owner approved a development trial of ADR 0153 on Apple silicon.
The [launch contract](../agents/harness-integration-contracts.md#try-native-claude-attention-in-development)
supersedes comparison-only handling for these runtimes. Packaged builds
and unqualified launches keep the existing policy. Decide once at startup.
Do not infer loss of authority from silence.

1. Verify the installed bundle and direct Claude process, then prepare the
   signed inventory image. Preserve the normal hook path if any gate fails.
2. Publish through SessionApplication with the JSON transaction or SQLite
   writer. Recheck runtime, prompt, job and attention ownership before a
   deferred decision. Keep approval requests on the notification path.
3. Keep Peon descriptive and remove timeout promotion. Surface explicit
   `unknown` in the existing attention field. Never infer readiness from
   missing evidence. Keep trial runtimes out of automatic active archival.

Verify both stores, consumer handling, fresh and resumed delegated work,
stale reads and protected prompts. A delivery gap or reordered unseen prompt
can still produce the wrong answer. Keep the experiment off by default.
Unset the flag and restart the development app for rollback. Preserve history
and re-evaluate the policy for new runtimes. This approval does not qualify
signed releases or enable any new session control.
