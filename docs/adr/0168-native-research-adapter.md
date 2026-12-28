---
type: Architecture Decision
title: Keep native research execution in the harness
description: Define what a harness must prove before Taskmaster can delegate one read-only assignment.
tags: [orkworks, taskmaster, orchestration]
status: stable
workflow_status: accepted
---

# Keep native research execution in the harness

- Status: accepted for offline qualification only
- Deciders: Repository owner
- Date: 2026-12-28
- Tracking: [#610](https://github.com/Rambolarsen/orkworks/issues/610)

## Context

A user wants the coding tool they already have open to delegate one
read-only research question. The tool already knows how to start a child,
run it and return its answer. Taskmaster needs to know who authorized that
work, whether it started and when the slot is free.

[ADR 0163](0163-native-delegation.md) defines the selection rules.
The [private selector](../agents/architecture.md#proposed-ordinary-child-orchestration)
accepts supplied evidence. No runtime supplies that evidence today.

| Evidence we have | What remains unproved |
| --- | --- |
| [Codex 0.180.0](../validation/native-approval.md) blocked a matching denial. A missing handler and silent success let the request continue. Guardian can accept a session approval. | Every path that starts work checks this assignment before dispatch, even if the hook disappears. |
| The [Claude reporter](../validation/native-controls.md#interrupted-child) produced identical reports from synthetic stops before and after a disposable child exited. | The assigned child has terminated and cannot accept more work. The fixture did not run Claude. |

## Decision

Qualify a separate adapter for each harness that can meet the following
contract. Reuse its supported native execution and lifecycle controls.
Taskmaster retains plan review, reservations and result validation.
The adapter translates between those owners. It owns no queue, retry
policy, terminal, session store or independent child session.

Start with **one assignment, one parent generation and one approved
input**. Keep ordinary sessions for independent work and for every
existing plan. This decision grants no launch authority.

### What each owner must do

| Operation | Taskmaster | Harness through the adapter |
| --- | --- | --- |
| Check eligibility | Verify all [six capabilities](../../specs/taskmaster.md#research-execution-strategy) for the exact build and effective configuration. | Identify the controls that cover every way to start or resume work. Missing evidence makes the adapter ineligible. |
| Start once | Recheck the reviewed binding, reserve capacity and record dispatch intent before any effect. | Admit only the reserved request. Return a reference to the actual child under the parent, or prove that no work began. Treat every other outcome as uncertain. |
| Check progress or cancel | Revoke further work on cancellation. Keep the reservation through uncertainty. | Look up the same assignment even if the start reply was lost. Request cancellation and independently confirm that the exact child has ended. |
| Receive an answer | Validate the first eligible answer against the approved input, current assignment and parent. | Attribute the result directly to the child. Keep result delivery separate from evidence of termination. |

These operations describe responsibilities. They define no endpoint,
wire format or new stored record.

### Where approval must hold

Keep [the existing grant rules](../../specs/taskmaster.md#run-and-plan-authority).
Electron main approves the exact plan revision. The sidecar keeps its
launch grant private. Neither the parent’s planning authority nor a hook
report can approve a call. Durably reserve the task and charge its slot
before handing the request to the harness.

The trusted harness control must cover the step that actually creates
work. A model, shell command or inherited reporter credential must have
no other way to exercise that authority. Bind admission to the workspace
and lease, parent generation, reviewed run and revision, assignment,
input digest, tool build, configuration and qualification evidence.
Keep the decision outside the prompt and outside the child's reach.

At the point of dispatch the control must verify the current grant and
consume the assignment once, including under concurrent calls. A lost
connection or stale decision before admission must prevent work. If a
request may already have crossed that point, reconcile it without sending
it again. Deny nested delegation, retries, messages that supply further
instructions and follow-up turns. Limit the child to the approved input
and resource budget, including any context it would otherwise inherit.
Exclude writes and independent resume. A fork that always copies the
parent’s unrestricted transcript fails this input limit.

Two arrangements could satisfy this requirement. A harness could enforce
a mandatory decision on every invocation, or it could restrict native
delegation to a trusted caller and disable every competing path. An
optional hook alone fails the missing-handler case. Disabling all
delegation fails the approved-start case. If neither arrangement works
with a supported interface, stop work on that adapter.

### Recovery and settlement

- **Before review**, propose an ordinary session when native evidence is
  incomplete. It still needs its own approval. **After review**, a changed
  binding or lost capability stops dispatch and requires fresh review.
- **On parent loss or a workspace or sidecar change**, revoke volatile
  authority and pause the run. Recovery may reconcile prior effects.
  It cannot restore a grant or start a replacement.
- **After uncertain dispatch**, retain capacity across timeout, cancellation,
  parent loss and restart. Reconcile by the original assignment. Release
  only on authoritative proof of no start or confirmed termination of the
  bound child. A missing lookup, idle status, interrupt acknowledgement or
  stop callback cannot release it. Escalate unresolved cases for review.
- **For results**, reject a stale, duplicate, cancelled or misattributed
  answer. A verified report makes the task eligible for the
  [version-bound parent result](0077-taskmaster-orchestrated-child-sessions.md).
  Only that result can advance a dependency. The slot can still be occupied.
  Successful research ends its grant. Execution requires a new approved plan.
  Termination alone never supplies an answer. Keep the child
  under its [owning session](0068-codex-subagents-share-owning-session-identity.md).
  Never use the child reference to resume the parent.
- Retain only categorical qualification results and opaque binding
  references. Omit tool arguments, prompts, outputs and raw native IDs
  from diagnostics. Keep [Claude readiness](0164-claude-foreground-readiness.md)
  independent of authorization and settlement.

## Consequences

**Neither adapter qualifies today.** See the [offline findings](../validation/native-controls.md#adapter-qualification).
Keep the installed integrations
observational for this feature. Building a replacement scheduler or a
private harness fork would defeat the goal of reusing the installed tool.
The [ordinary research trial](0162-one-file-research-qualification.md)
continues independently.

### Qualification order

1. For each pinned build, first locate a supported control before dispatch
   and a way to reconcile an assignment after losing the start reply.
   Record any missing capability and stop there. Additional hook replay
   cannot fill either gap.
2. Only after separate authorization for a disposable harness trial, count
   actual work independently of the control being tested. One approved
   request must start exactly once. Run the [denial cases](../validation/native-approval.md#what-can-enforce-approval-without-a-hook)
   including concurrent duplicates and an idle child receiving instructions.
   Every unauthorized attempt must start zero new work. Stop on an
   unobserved outcome.
3. Interrupt a child that can still answer, drop the parent connection and
   lose the start reply in separate trials. Verify no retry or premature
   slot release. Check the wrong child, a stale answer and a duplicate
   answer. Verify that no report advances a dependency on its own.
   Also verify input isolation, denied writes, resource ceilings and
   child attribution before claiming eligibility.

The owner approved offline design and qualification only. Any production
plan format, storage change, live trial or activation still needs its
applicable review and explicit approval.
