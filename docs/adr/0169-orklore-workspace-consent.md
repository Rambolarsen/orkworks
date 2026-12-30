---
type: Architecture Decision
title: Remember OrkLore consent per workspace across ordinary restarts
description: Proposed conditions for resuming one local study without reviving a withdrawn choice or hiding missing observations.
tags: [orkworks, orklore, privacy, recovery]
status: draft
---

# Remember OrkLore consent per workspace across ordinary restarts

- Status: proposal superseded by [ADR 0170](0170-orklore-local-preference.md)
- Deciders: repository owner and privacy reviewer, decision pending
- Date: 2026-12-30
- Tracking: [#4260](https://github.com/Rambolarsen/orkworks/issues/4260)

## Context

A participant who approved a study in one workspace should not have to
approve it again after closing OrkWorks or installing a routine update.
Restoring yesterday's backup must not undo today's withdrawal. Even with
current permission, a missed task can invalidate a before-and-after study.

[ADR 0167](0167-orklore-local-authority.md) and the
[producer contract](../../specs/orklore-producer.md#durable-consent-and-recovery)
remain in force. They end the comparison on authority restart and require
fresh enrollment. This proposal would change only the qualified clean
restart case and its notice and retention rules. It authorizes no code,
participant enrollment, collection or transfer. No platform qualifies today.

## Decision

### Ask once for the named workspace and study

Use the [workspace invitation](../../specs/orklore-research.md#what-the-participant-chooses).
Show the exact checkout and scope before confirmation. Keep the default off
and offer **No thanks** with equal prominence. Dismissal and refusal suppress
repeat invitations. A participant can initiate a review later in Settings.
Opening another workspace never copies a choice.

Keep three decisions separate.

| Question | Evidence required |
| --- | --- |
| What did the participant agree to? | A local decision for this account, installation, same verified workspace, exact repository and checkout, one study and its reviewed scope. |
| May this process observe now? | Exclusive ownership, proof the decision is current, valid eligibility, unexpired scope and a new in-memory permission issued by the sidecar. |
| Is the comparison still valid? | Independently reconciled producer records, unchanged verification profile, complete coverage and the original deadlines. |

Here, a workspace means the same eligible checkout throughout its lifetime.
The first target remains the single personal checkout in the
[local pilot](../../specs/orklore-producer.md#pilot-decision). A path, display
name or remote URL cannot establish identity. A verified rename may retain the
binding. A replacement at the same path, clone, fork, other worktree, account
or installation starts off. Uncertain identity or eligibility blocks use.
Never import preferences from the demo, provider grants or session storage.

Bind the affirmative action and time to the exact notice, declaration,
purpose, study version, fields, recipients, retention, approved workflow,
harness, model, runner, suite, original dates and a unique generation.
Use a reviewed scope revision independent of app version. Preserve the
notice actually shown. Only explicitly reviewed nonmaterial changes may
retain the revision. Unknown changes block use. Material changes end the
affected scope before any further processing. Require new agreement in
Settings. A local-only choice can never authorize a hosted report.

### Recover only from a verified handoff

Keep one study writer per OS account. All windows use that authority.
Closing a window or reconnecting to the same live authority just refreshes
the view. The renderer cannot authorize work. All access paths, including
older builds and maintenance tools, must respect the same gate. Keep
ordinary sessions and verification independent and available.

Use a private study store outside settings, repositories, ordinary session
storage and app backups. A second file in the same backup cannot detect
rollback. Require a separate, locally held freshness record outside every
supported restore set. It must resist copying, rollback and replacement
and support atomic, durable conditional updates by the exclusive owner.
Borrow the recovery pattern from [ADR 0145](0145-session-erasure-custody.md)
without sharing records, keys or identifiers with session erasure.

Use one ordered checkpoint per installation profile. Only the authority
consumes it, once for all clients. The first pilot admits one checkout.
If more are approved later, keep a separate generation per checkout and
serialize changes against the whole profile. A stop for A must preserve B's
decision. Revalidate each independently. An uncertain profile blocks both.

Bind each transition
to the account, installation, format, exact predecessor, fresh successor
and authenticated summary of all current study decisions, exclusions,
generations, outstanding cleanup and observation boundaries. Bind the
exact comparison snapshot too, so an older set of counts cannot pass with
a current decision. Keep workspace names, paths and task content out of
the independent record. A missing record cannot initialize an existing
profile. A verified new installation starts empty.

| Transition | Required behavior |
| --- | --- |
| Confirm | Under exclusive ownership, recheck the single-use review and current binding. Follow ADR 0167 publication ordering. Mark the independent record in use before permitting any observation. |
| Close cleanly | Close admission, disconnect observation, settle accepted work, fence late callbacks and reconcile the producer totals. Require no open interval, pending stop or unresolved write. Save the exact final snapshot and publish a single-use ready checkpoint last. Relinquish ownership without further use. |
| Start | Start closed. Establish sole ownership and check current independent state before touching the snapshot. Check only bounded metadata and opaque snapshot integrity before consumption. Do not parse observations. Atomically consume the ready checkpoint into an in-use state before releasing any data or permission. A second claimant cannot consume it. |
| Validate | Recheck trusted time, expiry, binding, scope, exclusion, eligibility, verification profile and coverage before use. Only then issue fresh process-local permission for the existing generation. Never persist a reusable permission. |
| Crash or ambiguous result | An in-use, missing, mismatched or incomplete checkpoint cannot reopen a study. Block access, reconcile outstanding denials and cleanup, and discard invalid comparisons. Never reconstruct permission from a previous snapshot. |

Require the runner and controller to attest that no outstanding reservation,
child or callback can produce another eligible event. An empty queue is
insufficient. If a late event contradicts that proof, invalidate the pair
before use. A failed drain must never delay ordinary checks.

For each transition reserve the exact successor independently, durably
replace the bounded local state, finalize the matching successor and verify
it by fresh readback. A reservation blocks the predecessor. Lost replies,
lost ownership or unavailable storage block use. Reconcile the exact
transition or recover to disabled. Never retry by publishing a new positive
decision. A restored process image must not reuse an in-memory permission.
Until these properties can be enforced for a platform, keep recovery off.

### Withdrawal takes priority

**Settings → Privacy** must offer stop for this workspace and stop all
without requiring a working observer. Accept stop even from a stale view.
Block the affected generations immediately, including queued work and open
previews. Serialize stop, enrollment, handoff and consumption under the
same owner. Recheck before admitting a fact, committing counts or releasing
a preview. A pending stop prevents a clean handoff. After publication,
stop and startup must compete for the same predecessor through the
independent record. If stop wins, consumption fails. If startup wins,
apply any racing stop to the successor before releasing permission or data.
Use the same serialization point for stop registration and release. Never
rely on a separate read followed by an unconditional write.
Global stop fences every workspace, including ones absent from the window.

Durably record denial before claiming success. If any write fails, keep
observation blocked, show **Stop not confirmed** and offer retry. An
unreachable client cannot claim that a stop reached the owner. Require a
qualified way to fence use across instances even after lost contact. If a
stop can be lost while an old permission remains usable, reject that
configuration. Never let a second writer take over to bypass this check.

Show **Stopped · deletion pending** until the authority verifies removal
of observations, previews, temporary copies and active decision evidence.
Retain only minimum denial and cleanup state until verified. Advance the
independent checkpoint to the new empty or reduced state before clearing
recovery markers. Retire old generations permanently. An empty state cannot
accept an old backup. Preserve only the separate do-not-prompt preference
after cleanup. Resetting that preference never grants access.

### Keep the original study limits

Resume only if independent producer evidence proves that no eligible
admission or result went unaccounted for during shutdown, downtime or
startup. Silence in the local database proves nothing. Never backfill from
session history. A gap ends the comparison. No automatic new baseline,
extended deadline or replacement study is allowed.

Apply the [storage limits](../../specs/orklore-producer.md#local-storage-limits)
before access, including after sleep or clock changes. The sole proposed
retention exception is keeping the decision and binding through a verified
clean restart of the same unexpired comparison. Keep the day-35 adoption
deadline, day-70 collection limit and 24-hour preview ending by day 71.
Delete the decision with the comparison on stop, invalidation or expiry.
A new study requires a new choice. Do not prompt automatically on failure.

## Consequences

An ordinary restart can be quiet. A crash may still cost the comparison.
Explain both before enrollment. In Settings show the reason for a pause,
whether cleanup is outstanding and what the participant can do next.
A failed check must never silently turn into renewed consent.

This design rejects a permanent settings switch because it can be restored
alongside an old profile. It also avoids a remote consent lookup that
would introduce an account or a disclosure outside the local pilot.
The cost is a strict platform requirement with no approved implementation.
The [current proposal](0170-orklore-local-preference.md) drops this
recovery mechanism and keeps live study restart disabled.
