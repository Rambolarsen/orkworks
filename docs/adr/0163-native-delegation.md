---
type: Architecture Decision
title: Choose how to delegate research before plan approval
description: Compare native subagents with ordinary sessions and define when a plan may select each route.
tags: [orkworks, taskmaster, orchestration]
status: stable
workflow_status: accepted
---

# Choose how to delegate research before plan approval

- Status: accepted for offline selection only
- Decider: repository owner
- Date: 2026-12-28
- Tracking: [#610](https://github.com/Rambolarsen/orkworks/issues/610)

## Context

[ADR 0077](0077-taskmaster-orchestrated-child-sessions.md) gives each
assignment an ordinary session. A harness can already delegate a review
within a live parent. Asking it to do so gives Taskmaster no proof of which
child ran or what it read. The [plan review prompt](../../specs/session-plan-review.md)
even permits the parent to answer directly.

A Codex 0.180.0 diagnostic captured matching pre- and post-tool events for
an agent listing. That establishes visibility of one tool invocation.
It says nothing about whether a spawn can be denied. The
[Codex reporter](../../crates/orkworksd/scripts/report-harness-event.sh)
captures tool metadata locally. [Claude job observations](0157-claude-job-comparison.md)
also have no authority to settle an assignment.

## Decision

Keep ordinary sessions for independent work. Allow a planner to propose
one native subagent for a single read-only research assignment within
the same harness when the [selection rules](../../specs/taskmaster.md#research-execution-strategy)
hold. The harness runs the child and returns its report. Taskmaster owns
approval, capacity, validation and settlement. The existing
[ordinary-child qualification](0162-one-file-research-qualification.md)
continues unchanged. No harness is qualified by this decision.

A native child belongs to the parent under [ADR 0068](0068-codex-subagents-share-owning-session-identity.md).
Keep a separate assignment reference within that parent. Never mint an
ordinary session ID or use a child thread to resume the parent. A user
who needs to resume a child independently must choose an ordinary session.

## Consequences

Native research could avoid a second terminal and separate session startup.
It depends on the parent's lifetime and on evidence specific to the harness
build and configuration. A partial observation cannot release capacity or
authorize another attempt. A lost parent can require manual reconciliation.
Existing plans, grants, stored sessions and attention rules keep their meaning.

## Implementation plan

1. Test a private decision function in Taskmaster with supplied evidence.
   Check each missing capability, both routes, and the difference between
   selecting a plan and rechecking an approved one. Keep launch code out.
2. Before enabling any adapter, separately qualify one pinned build in a
   disposable environment. Verify exact tool names, explicit denial, missing
   hooks, timeout, duplicate and nested requests, and an idle child receiving
   a new task. Each unauthorized case must start zero new work. Stop on any
   unobserved outcome. Retain only categorical evidence.
3. Require a separately reviewed plan format and runtime change before
   activation. Test a fresh fixture result against its assignment, then replay
   a stale result, interrupt the child and disconnect the parent. Only the
   fresh verified result may advance a dependency. Keep the adapter disabled
   until these checks pass and the owner authorizes activation.
