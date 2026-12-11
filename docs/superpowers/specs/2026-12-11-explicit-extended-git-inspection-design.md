---
type: Design
title: Explicit extended Uncommitted inspection
description: Proposed opt-in longer read-only capture and cooperative cancellation, retaining the ordinary five-second capture and object validation.
tags: [orkworks, git, windows, capture, qualification, product-design]
status: draft
workflow_status: proposed
---

# Explicit extended Uncommitted inspection

Proposal for [#2989](https://github.com/Rambolarsen/orkworks/issues/2989).
This is a product-contract review, not an accepted specification or
implementation. The owner must approve the concrete scope before even
test-only capture changes. Production protocol and activation remain
separate gates.

## Why this decision is needed

The current [selected-session Git Changes specification](../../../specs/session-git-changes.md)
uses a five-second cooperative capture budget and explicitly permits
partial/unknown results. It provides no promise that a cold ordinary
worktree will be fully inspected inside that budget.

The earlier global timeout candidate
([#3008](https://github.com/Rambolarsen/orkworks/pull/3008)) failed native
qualification, and the open-batching experiment
([#3182](https://github.com/Rambolarsen/orkworks/pull/3182)) did not
produce complete representative captures. The merged
[stage profile](../../validation/windows-git-capture-stage-profile.md)
and [dual-I/O disposition](2026-12-10-windows-dual-io-capture-design-disposition.md)
show why: native worktree opens and loose Git object-header lookups
dominate first-touch time. A 4,403-file serial isolated loose-object
loop took about 42.1 seconds; eight independent fixture contexts still
took about 6.66 seconds, before actual capture work. The measurements
are directional and are not a prediction of a longer actual capture.

## Proposed product choice

**Keep ordinary inspection at five seconds, and offer an explicit
longer inspection only after a normal Uncommitted capture is stopped
by its time budget.** The initial Windows qualification uses one
fixed 60-second cooperative budget for that separately requested
inspection, including the existing capture work. It does not replace
the default budget or guarantee completion. The owner is being asked
to accept this bounded longer operation, not to accept 60 seconds as
a universally qualified timeout.

| Direction | Decision and trade-off |
| --- | --- |
| Keep the current contract without another action | Valid fallback; no change, but first-touch inspection can remain incomplete. |
| Increase every capture timeout | No-go; previous native evidence, responsiveness and shared-worker costs argue against it. |
| Stitch results across independently resumed five-second slices | Do not pursue now. Maintaining the meaning of a capture, directory custody, coherent subject/baseline, intermediate budgets, cancellation and freshness across gaps requires substantially more state and new evidence. |
| Explicit longer fresh capture | Recommended for qualification. One user action, one interval, one admitted worker, existing comparison and all non-time limits. Cancellation and invalidation are required before activation. |

Do not reduce old-object validation, use timestamp-only equality,
repack or write to a user's repository, launch Git commands, add a
persistent cache, or revive the rejected batching experiments. A
different equality contract would require a separate product and
security decision. The longer action is an observation, not a new
path, mutation, approval, or control capability.

## User-visible behavior

- Ordinary open, comparison change and Refresh run the same five-second
  capture. Branch changes, single-commit inspection, ref listing and
  branch-document discovery are unaffected.
- Only an eligible, fresh, typed time-budget stop for the current
  **Uncommitted** subject offers **Inspect longer (60-second budget)**. A partial result
  still says incomplete and totals unknown as appropriate; an unavailable
  result is not clean. Do not infer the reason by parsing error copy.
  An unrelated candidate/input/render/unsupported limit does not offer
  the action solely because the result was partial. If exact subject
  and baseline identity could not be established before the time stop,
  offer ordinary Refresh only. Other limits can
  still stop an explicitly longer capture.
- The initial capability is eligible on qualified Windows source builds
  only. Honor a sidecar-advertised availability indicator; absence of
  the additive capability or unsupported backend hides the action,
  rather than guessing compatibility or OS from a renderer string.
- On click, start a **new** capture of the exact current subject, not a
  continuation or union with the prior partial. Disclose the potential
  longer occupancy of the inspection slot and that directory custody
  can delay ordinary rename operations. Keep the selected terminal
  running and preserve reading position under the existing rules.
- Display elapsed time and an explicit **Cancel inspection** action.
  Do not invent a percentage or a completion promise. While cancellation
  is requested but a native call has not returned, show **Cancelling;
  waiting for current inspection work to stop**. Another capture may
  report busy until actual cleanup. No automatic retry, background
  warming, periodic capture or extension of the deadline.
- A complete or partial result describes its actual capture interval,
  not an instantaneous or necessarily current worktree. Show start
  and finish times for the longer capture. Replace the earlier display
  only with a new result for the same exact active subject/generation.
  Failure/cancellation may retain an existing same-subject result with
  an explicit older-capture label; source invalidation clears it.
  A time-limited output remains partial/unknown, never zero-change
  success merely because no file was reached.

## Retrieval and lifecycle contract

This proposed addition is to the existing authenticated Changes-specific
Electron-main and sidecar interface, not a generalized job system.
Normal capture and opaque snapshot/file requests keep their current
contract. Extend only where required for a typed time stop, capability,
and the explicit longer operation.

Use a narrow additive operation protocol:

| Operation | Proposed route and result |
| --- | --- |
| Start | Authenticated POST to /sessions/:id/git-changes/extended; consumes a valid opaque timeout-eligibility receipt on admission, admits one Uncommitted capture and returns 202 with a server-generated opaque operation ID. No duration, root, baseline, commit, arbitrary path or object-ID parameters. |
| Observe | Authenticated GET to /sessions/:id/git-changes/extended/:operationId; returns bounded operation status and elapsed time, and on successful terminal capture the ordinary captured list from its published snapshot. No new source-content scan is initiated by observing. |
| Cancel | Authenticated DELETE of that same operation; requests cooperative stop, idempotently for the matching operation, returning its actual cancellation/completion state. This deletes no repository or snapshot data. |

The explicit action is presented only for an eligible normal time stop.
On that stop, the sidecar issues one bounded, random eligibility
receipt for the validated subject and current authority identity, even
if no partial snapshot is available. Keep at most one such receipt per
sidecar, expired within five minutes, replaced by the next admitted
ordinary capture and cleared on known subject/workspace invalidation.
The start request carries only this opaque receipt in addition to the
session route. Validate the receipt, expiry and current in-memory
workspace/session/binding witness at reservation; the admitted worker
verifies the native root and branch/HEAD identity before content reads.
Consume the receipt atomically with slot reservation. Busy does not
consume it. An admitted start consumes it even
if cancellation or failure follows; require a fresh eligible ordinary
time stop to try again. This enforces the product prerequisite, not
proof of a physical user gesture or additional filesystem authority.

The desktop credential remains in
Electron main and existing ready-backend/workspace generation fences
apply. Operation IDs are scoped to that authenticated desktop,
workspace generation, exact registered session and resolved current
subject. They convey no independent filesystem authority. Validate
kind, opaque IDs and subject on both sides. The sidecar resolves the
registered effective root using the existing authoritative resolver
before any source retrieval, never from a caller path. An unknown,
expired or foreign operation does not expose another operation or
snapshot; it yields an explicit stale/unavailable result.

Start reserves the same single process-wide capture slot used by normal
capture, or returns the existing retryable busy response. No queue.
Under the same owner fence, reserve the slot, consume the receipt,
record the monotonic start and register the starting operation before
dispatch. This reservation uses bounded in-memory identity checks only;
do not run a separate native preflight outside the permit or clock.
The 202 response identifies that reserved operation, not a successful
native validation or completed scan. The receipt binds workspace
generation, registered session incarnation, effective worktree
authority/binding, canonical root and source, and exact symbolic
branch/ref identity (or detached/unborn state) and HEAD identity.
Do not use a display label or a matching OID alone as branch identity.
The admitted blocking worker resolves and verifies the current native
scope and exact receipt identity once before source-content retrieval.
If the scope has changed or the admission clock is exhausted, stop
without retrieving content or retargeting. The worker retains its
exact bound subject through finalization. Revalidate subject and generation
before exposing results;
status observation may perform the necessary existing subject identity
checks but must not repeat comparison or content capture.

Take the one monotonic start/deadline at successful admission, before
blocking-worker dispatch. It includes dispatch delay, subject resolution,
setup, worktree traversal, content streaming, tree/old object comparison,
output, final identity validation and publication disposition. The
extended budget is 60 seconds total, not per stage, directory or retry. Check for stop at existing cooperative boundaries and before
admitting further work or publishing. Calls already blocked in native
I/O are not forcibly terminated. Keep the worker permit until all work
and scratch/handle cleanup has actually completed. Do not report
complete if the time/cancel/source-invalidated stop wins before
publication. A time stop permits only bounded finalization of already
captured material with the necessary final identity checks, not more
source-content traversal. Publish an explicitly partial result when
that is available and valid, or unavailable otherwise. Cancel/source
invalidation wins before publication without any new snapshot. Native
calls and cleanup can finish after the nominal budget; this is not a
hard wall-clock preemption promise. Distinguish the nominal deadline,
terminal result availability and actual worker/permit release; terminal
job status becomes available after required native/scratch cleanup.

The process-wide slot and cancellation lifecycle cannot be reset with a
workspace cache. At the inspected baseline, GitContextCache::clear
replaces changes_busy as well as the snapshot store. For the longer
mode, preserve the single process-wide admission invariant across that
invalidation: workspace replacement cancels the old job and invalidates
its snapshots, but cannot make the occupied slot available to a new
capture before old-worker cleanup. The normal capture path must share
the same stable admission. A source or selection change cannot retarget
an admitted operation. Revalidate canonical root/source, exact branch
and HEAD identity at finalization, including same-OID branch switches.
Fence known workspace/session/effective-binding invalidation (including
A→B→A) by owner generation/identity rather than path equality alone.
Do not invalidate on unrelated attention metadata or ordinary worktree
edits; those edits retain the documented best-effort interval semantics,
not an atomic snapshot or guarantee of detecting an externally changed
and restored ref between validations. Final identity validation must
not reuse the current separate store-Arc/subject check as a publication
transaction: perform blocking identity checks outside state locks, then
commit after checking the exact operation, owner generation/binding
witness and cancellation under a shared publication/invalidation
fence. Define and test compatible lock ordering before implementation;
never hold that fence across native I/O.

The panel observes the matching operation about once per second, with
one status request in flight at a time, only while its generation
remains active. Use a ten-second monotonic observation lease after
admission or last valid observation to bound
abandoned jobs, including a start response lost before the panel knows
its ID. Renew atomically only after validating the matching current
authenticated active operation and its still-unexpired lease; a slow
or repeated request cannot revive an expired, cancelled or terminal
job. Lease expiry requests cooperative cancellation; independently
check the absolute deadline. Polling never extends that deadline. On leaving Changes,
comparison/session/workspace switch, transport invalidation or backend
replacement, stop observation, request cancellation if the ID is known,
and fence late responses. Workspace/source invalidation also requests
stop from the owner-side lifecycle; lease expiry is the recovery path
when the client is lost. Do not claim instant cancellation or release
admission on client disconnect alone.

Only one active operation globally and at most one bounded terminal
operation record are retained in memory. A terminal record contains
status, its binding and an optional snapshot ID, not a duplicate patch
store; it expires within the existing five-minute snapshot lifetime or
on replacement/invalidation. An evicted or invalid snapshot requires
Refresh. At publication, fence cancellation and generation/subject
invalidation against the matching operation; cancellation that wins
before publication must not insert a snapshot. Cancellation after a
valid publication reports the actual terminal outcome, not a
retroactive cancellation. All normal patch reads retain their existing
subject/snapshot/file revalidation. The existing two-snapshot and
8 MiB retained text limits still apply. The existing normal-capture
Taskmaster trigger is unchanged; the new extended operation, including
start, observation, terminal publication, cancellation and failure,
does not trigger additional background analysis or other automatic work.

## Non-time limits and authority

The only proposed product budget difference is the explicit longer
Uncommitted operation's cooperative duration. Keep the existing
read-only/no-follow pinned-directory and leaf authority, Git-library
object validation, external-filter exclusion, no external commands,
registered-session resolution, and root/ref checks. Continue using the
serial comparison; no extra repository contexts or concurrent reads
from the rejected experiments. Preserve 10,000 visited candidates,
500 displayed files, 1 MiB per text input, 256 KiB per patch, 4 MiB
aggregate text, line and streaming limits, bounded controls, scratch
ownership and truthful notices. No new durable schema or navigation
preference. Loading, cancellation, busy, partial, unavailable and
genuinely complete empty results remain distinct.

## Qualification plan and approval boundaries

**Phase A — test-only feasibility, requested decision now**

After owner approval of this concrete proposal, introduce the minimal
test-only serial budget/control seam in the actual capture path.
Keep the existing normal path available and unchanged by default.
No new route, renderer action, shipping mode, specification amendment
or default duration change in this phase.

1. Add deterministic tests first for unchanged ordinary budget and
   typed time versus non-time stop, a single monotonic extended clock,
   cancellation and incomplete output without a false-clean outcome,
   and cleanup when cancellation occurs during admitted work. Use
   disposable fixtures and the real capture entry, with a test-owned
   admission timestamp; the process-wide job/transport lifecycle
   remains Phase B. A failed build or
   test is not timing evidence.
2. In native Windows debug and release, compare paired independent
   first-touch and subsequent passes of verified loose and packed
   disposable worktrees of approximately 2,995 and 4,403 tracked files
   (representative nesting, mixed text sizes, attributes/ignore rules,
   known clean and staged/unstaged/new results). Use the existing
   five-second path and explicit test-only 60-second path. Record
   full actual capture elapsed time, stop classification, normalized
   expected file statuses, totals and patches when complete, and
   cleanup. First-touch is not independently verified cold; no cache
   eviction or antivirus changes. Reproduce ordinary time exhaustion
   where possible. Start with one pair for each size/layout/profile;
   if any longer candidate fails the known-result or 60-second
   completion gate, stop and record no-go rather than raise the cap.
   If all pass, repeat to at least three independent pairs per case,
   alternating fixture order and recording profile/layout. Also
   qualify the actual product sequence on a separate fixture:
   ordinary typed time stop, then longer fresh inspection of that
   same validated subject, recording elapsed and exact known results.
   Do not equate that partially warmed sequence with independent
   first-touch measurements. Require that sequence to complete
   correctly within its longer budget in the representative cases.
   Verify ordinary resource exhaustion still yields explicit partial
   or unknown results and normal capture parity. Record editing
   interference and duration of pinned custody on disposable fixtures.
3. Deliver native results, independent code review and an owner
   decision. Native evidence for successful complete results within
   60 seconds (full elapsed through cleanup) in both profiles and
   both representative sizes/layouts,
   plus explicit acceptance of the editing and worker-occupancy cost,
   is required before proceeding. If baseline failure cannot be
   reproduced, evidence is inconclusive, not qualification.

**Phase B — separately approved implementation and activation**

Only after Phase A qualifies and the owner approves the subsequent
implementation boundary, update the authoritative session Git Changes
specification and record the replacement/additive protocol ADR before
dependent code. Retain the accepted read-only boundary; change only
the explicit duration/action and lifecycle clauses. Implement the
minimal scoped operation owner and stable admission, including
deterministic tests for cancellation/completion races, lost-start
response, late/repeated cancel/poll, lease expiry, stale scope,
workspace A→B→A generation, same-OID branch switch before start and
during capture, receipt expiry/replacement/consumption and busy race,
one slot across cache invalidation,
no result after cancellation winning, and bounded terminal/snapshot
retention. Prove normal capture, branch/commit and branch-document
behavior unchanged.

Then implement the narrow authenticated transport and renderer action.
Verify invalid/cross-subject IDs and stale backend-generation handling,
old-backend compatibility, exact action eligibility, normal and busy
states, manual cancellation and failure display, navigation/focus,
terminal continuity, and disposal on workspace/selection change.
Qualify the actual desktop/sidecar flow on Windows with the same
native timing/authority and editing-interference checks. Run scoped
Rust/desktop tests and repository verifier, applicable review and CI
gates; a separate explicit owner activation decision is required.
No activation follows from this proposal or test-only measurements.

If the owner does not accept the explicit longer operation, retain the
current truthful partial/unknown contract and leave #2989 open.
