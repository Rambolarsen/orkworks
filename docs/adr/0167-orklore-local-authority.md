---
type: Architecture Decision
title: Keep OrkLore study permission separate from verification
description: Propose one local consent authority, fresh enrollment after restart and independent proof of test outcomes.
tags: [orkworks, orklore, privacy]
status: draft
---

# Keep OrkLore study permission separate from verification

- Status: proposed
- Deciders: Repository owner, pending review
- Date: 2026-12-28

## Context

A participant wants to see whether scoped repository instructions help a
coding agent pass a fixed suite on its first submission. They must be able
to decline or withdraw without losing ordinary verification. The
[offline exercise](https://github.com/Rambolarsen/orkworks/pull/4132)
shows how to count invented attempts and recover after a process exit.
It trusts fixed Python code and serializes clients in one process. Those
assumptions fail for independent app instances and arbitrary repository code.

This proposal for [#4133](https://github.com/Rambolarsen/orkworks/issues/4133)
covers only the [local producer](https://github.com/Rambolarsen/orkworks/blob/f697d44aaf464a3172d0d005bb6075a14d2df8bb/specs/orklore-producer.md).
Merging this record leaves implementation, enrollment and transfer disabled.

## Decision

### One authority owns the local choice

Designate one sidecar per local OS account as the sole study writer. Require
exclusive ownership of a private study directory for its lifetime. Other
instances must reach that same authority over an authenticated local channel.
No fallback writer may take over an active comparison. If an instance cannot
reliably stop the observer, that configuration is ineligible. Keep normal
sessions and checks independent of this channel.

Use the private file, lock and durable replacement patterns in
`crates/orkworksd/src/privacy_authority/storage.rs`. Keep study files out of
provider settings, ordinary session history, backups managed by the app and
the selected checkout. Use bounded, versioned records for the decision and
publication marker. Keep observations in a separate, disposable directory per
generation. Reject links, wrong ownership, unexpected formats and oversized
records before use. Never migrate an existing permission into study consent.

Electron main presents the local notice and exact selection for review.
On explicit confirmation, the authority consumes a single-use review tied
to the current revision, purpose, notice, study profile, personal declaration
and revalidated checkout. Write a pending marker, the decision and a
completion marker in order, making each durable before the next. All three
writes refer to the same fresh generation. Issue permission in memory only
after the decision and final marker agree and no stop intervened.

### Withdrawal wins over stale work

Serialize publication and use under the same authority. On stop, block the
generation in memory before disk access, disconnect observation and drop
queued facts. Recheck the generation when accepting a fact and immediately
before committing a result or returning a preview. Invalidate open views.
Finish the participant's ordinary checks independently.

| Interruption | Required recovery |
| --- | --- |
| Stop during publication or a blocked denial write | Prevent publication and use. Report unconfirmed withdrawal and allow retry. |
| Denial committed, cleanup interrupted | Keep denial effective. Show pending deletion until the authority verifies removal of observations, previews and temporary copies. |
| Authority restarts, even with a complete record or restored backup | Start closed. Discard the comparison before another enrollment. Require a new review and confirmation. |
| Missing, conflicting or unreadable state | Permit recovery and denial only. Never reconstruct a grant from study data. |

A decision and marker restored together cannot prove freshness. End the
pair on every authority restart until an independent freshness mechanism
and uninterrupted coverage are separately approved. A fresh confirmation
always starts a new baseline. Keep owner-authenticated inspection, export
and deletion of remaining decision evidence independent of enrollment.
Block activation until retention of that evidence has an approved limit.

### Only the independent runner can attest to checks

The participant initiates verification in an independently installed runner.
Its trusted controller owns the fixed test manifest, acceptance order and
check reservations. Bind a fresh local connection to the verified controller,
checkout, task, generation and reviewed runner profile. Accept only bounded,
versioned evidence events. Keep code, paths, output and commands out of
study records. An exit code, matching executable path or printed pass alone
cannot establish a result.

For the first qualification, use a disposable virtual machine per candidate
on each target platform. Pin the guest image, interpreter and dependencies.
Keep the controller and acceptance journal on the host. Disable guest
networking and host directory sharing. Pass only bounded test inputs and
responses over a dedicated channel. The controller evaluates each response
against its own expectations. The guest receives an immutable snapshot
and separate scratch space, with no access to
the study store, study channel, credentials or test definitions. The
controller must independently verify the declared assertions ran. A suite
that imports the candidate into the trusted controller is ineligible.
Preserve acceptance before snapshot creation. A failed snapshot stays
unknown after a retry. Missing acceptance evidence invalidates the pair.

## Consequences

A sidecar restart can cost weeks of comparison data. Explain this before
enrollment. The alternative of silently resuming from a restored grant
could override withdrawal. The local pilot stays unavailable on any platform
where peer identity, candidate isolation or reliable withdrawal remains
unproved. No runner qualifies through this decision.

### Implementation sequence after approval

Before starting either prototype, obtain approval of the scope, separate
local notice and retention limits. Accept the architecture decision and
record the storage and recovery design, implementation plan, exact runner
build and platform trust model. Name the VM backend, peer identity checks
and isolation controls for each target. Those selections remain open.

1. Exercise a consent-only sidecar prototype in disposable profiles on macOS
   and Windows. Use two independent clients, terminate the writer between
   durable writes, restore a prior copy and deny filesystem writes. Require
   zero stale commits, no automatic restart and verifiable cleanup before
   fresh enrollment.
2. In parallel, qualify one fixed runner with invented repositories. Test
   peer substitution, inherited handles, altered manifests, forged results,
   empty suites and hidden retries. Require no disclosure or credited pass
   in those cases. Prove ordinary checks finish through withdrawal.
3. Only after both pass, exercise the joined workflow on synthetic tasks.
   Reconcile starts and outcomes at each freeze, delete task details at
   each boundary and verify offline expiry, independent rights access and
   deletion. Apply every producer qualification case on each target build.
4. Before any participant use, complete the processing register, recipient
   and risk review, deletion drills and build-specific evidence required by
   the producer specification. Local participation can never authorize sharing.
