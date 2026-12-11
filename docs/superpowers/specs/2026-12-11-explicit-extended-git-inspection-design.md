---
type: Design
title: Explicit extended Uncommitted inspection
description: Proposed opt-in longer read-only capture and cooperative cancellation, retaining the ordinary five-second capture and object validation.
tags: [orkworks, git, windows, capture, qualification, product-design]
status: draft
workflow_status: accepted
---

# Explicit extended Uncommitted inspection

Proposal for [#2989](https://github.com/Rambolarsen/orkworks/issues/2989).
This is a product-contract review, not an accepted specification or
implementation. The owner approved Phase A test-only feasibility and native qualification
on 2026-12-11. After the native evidence and editing/worker-cost decision, the owner
approved Phase B on 2026-12-11. The authoritative specification and ADR
now record that additive scope; implementation is approved, activation
separately gated.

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

**Phase A — owner-approved test-only feasibility**

Introduce the minimal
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

## Phase A native feasibility evidence (2026-12-11)

The **direct-capture qualification gate passed**; at the time of the
measurements, owner acceptance of the editing interference and worker
occupancy, Phase B implementation, and later activation were pending. These are test-only results, not a
claim that an authenticated job or the desktop action is implemented.

Windows 10.0.26300.0, Rust 1.100.0, Git 2.56.1.windows.2, source based on
`9d94ba0545dcb374593dfc3c260c9a72a420feb4`.
The same final source was compiled in native debug and optimized release.
The ignored manual test
`git_changes::tests::windows_explicit_extended_native_qualification`
was run sequentially for each `ORKWORKS_EXTENDED_QUALIFY_CASE` value
`size,layout,state,round` in both profiles; no competing build was run.
Round 0 and 2 are dirty, round 1 is clean. Each case creates three
independent disposable fixture clones of verified index size and storage
layout: an ordinary pair, an extended pair, and a separate ordinary-stop
then fresh extended sequence on the same fixture. Independent pair order
alternates by round. Existing attribute/ignore rules and nested generated
text files are exercised; dirty fixtures have staged plus unstaged changes,
another modified file and an untracked file. No user repository is written
or repacked. First-touch is not independently verified cold; no cache eviction,
antivirus changes or controlled host-load assumptions were made.
The preliminary runs used an earlier harness and are not counted here.

Times below are seconds from the test admission through return and scratch
cleanup, rounded to two decimal places. C = complete with verified expected
result, P = explicitly partial, U = unavailable. OF/OS are independent
ordinary first/subsequent captures, EF/ES independent extended
first/subsequent captures, and SO/SE the separate same-subject ordinary
stop and fresh extended capture. These are observations, not a latency
guarantee.

| Profile | Files | Layout | State | Round | OF | OS | EF | ES | SO | SE |
| --- | ---: | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| debug | 2995 | loose | dirty | 0 | 5.21 U | 5.05 U | 22.38 C | 1.75 C | 5.10 P | 13.76 C |
| debug | 2995 | loose | clean | 1 | 5.32 P | 5.07 U | 29.22 C | 2.05 C | 5.26 U | 20.88 C |
| debug | 2995 | loose | dirty | 2 | 5.15 U | 5.05 U | 18.09 C | 1.50 C | 5.06 P | 10.45 C |
| debug | 2995 | packed | dirty | 0 | 5.07 U | 4.95 C | 14.13 C | 1.28 C | 5.07 U | 4.65 C |
| debug | 2995 | packed | clean | 1 | 5.09 P | 5.05 U | 8.58 C | 1.17 C | 5.01 P | 4.28 C |
| debug | 2995 | packed | dirty | 2 | 5.06 U | 2.63 C | 9.59 C | 1.04 C | 5.06 U | 2.26 C |
| debug | 4403 | loose | dirty | 0 | 5.25 P | 5.07 U | 40.59 C | 2.47 C | 5.12 P | 23.94 C |
| debug | 4403 | loose | clean | 1 | 5.36 U | 5.02 P | 41.56 C | 3.49 C | 5.02 P | 29.28 C |
| debug | 4403 | loose | dirty | 2 | 5.41 U | 5.08 U | 47.05 C | 3.31 C | 5.14 P | 16.78 C |
| debug | 4403 | packed | dirty | 0 | 5.08 P | 5.06 U | 18.99 C | 1.89 C | 5.08 U | 9.77 C |
| debug | 4403 | packed | clean | 1 | 5.06 P | 5.06 U | 17.46 C | 2.18 C | 5.08 P | 12.89 C |
| debug | 4403 | packed | dirty | 2 | 5.07 U | 5.05 U | 14.59 C | 1.60 C | 5.07 U | 8.43 C |
| release | 2995 | loose | dirty | 0 | 5.18 U | 5.07 U | 28.08 C | 1.55 C | 5.07 P | 15.42 C |
| release | 2995 | loose | clean | 1 | 5.07 P | 5.04 U | 20.59 C | 1.52 C | 5.17 U | 14.95 C |
| release | 2995 | loose | dirty | 2 | 5.15 P | 5.04 P | 19.66 C | 1.48 C | 5.05 P | 9.96 C |
| release | 2995 | packed | dirty | 0 | 5.06 U | 4.41 C | 10.33 C | 0.95 C | 5.07 U | 4.21 C |
| release | 2995 | packed | clean | 1 | 5.06 U | 5.03 P | 8.32 C | 1.06 C | 5.05 U | 4.56 C |
| release | 2995 | packed | dirty | 2 | 5.05 U | 1.60 C | 8.57 C | 0.87 C | 5.05 U | 2.14 C |
| release | 4403 | loose | dirty | 0 | 5.23 P | 5.05 U | 35.80 C | 2.36 C | 5.16 U | 35.86 C |
| release | 4403 | loose | clean | 1 | 5.02 P | 5.01 P | 32.18 C | 2.37 C | 5.32 P | 36.70 C |
| release | 4403 | loose | dirty | 2 | 5.05 P | 5.04 U | 25.72 C | 1.87 C | 5.12 P | 20.42 C |
| release | 4403 | packed | dirty | 0 | 5.07 U | 5.05 U | 24.30 C | 1.80 C | 5.08 P | 9.22 C |
| release | 4403 | packed | clean | 1 | 5.06 U | 5.04 U | 13.72 C | 1.65 C | 5.07 U | 14.83 C |
| release | 4403 | packed | dirty | 2 | 5.05 U | 5.03 P | 14.57 C | 1.38 C | 5.15 P | 7.19 C |

- All 24 cases exited successfully: 144 actual capture observations,
  72 extended complete (48 dirty with the expected three files, 24 clean
  with zero). Complete captures match exact expected paths, statuses,
  addition/deletion totals, known patch lines, and normalized full patch
  parity within the case. No extended time stop, cancellation or partial
  result. All 144 captures verified private scratch absent on return.
- All 48 required ordinary first/sequence captures reproduced a typed
  time stop from the actual source budget reason, not inferred from
  elapsed time or notice text (23 partial, 25 unavailable). The ordinary
  subsequent passes yielded 4 complete known results, 5 partial and 15
  unavailable; 20 of those had a typed time stop.
- Independent extended first-touch ranged 8.324–47.051 s, subsequent
  0.869–3.487 s. Same-subject fresh captures after an ordinary stop
  ranged 2.140–36.697 s, not a substitute for the independent first-touch
  series. All met the fixed 60-second test-admission budget through cleanup.
- Measured simultaneous ancestor-directory custody (from all pins acquired
  to their release boundary) was 8.271–46.616 s on independent extended
  first-touch, 0.819–3.323 s on subsequent passes and 2.077–36.621 s in
  the sequence. This is a lower bound, not a measurement of each handle's
  complete lifetime. A deterministic cancellation test also observed
  a nested directory rename fail while its native visit held custody;
  the directory and file could be renamed after return. Extended use
  can therefore interfere with editing operations for tens of seconds
  and occupy the proposed sole worker for the capture interval, potentially
  longer during an uninterruptible native operation. No hard interruption
  or harmless-editing promise is implied.
- Focused `git_changes` tests in both profiles: 30 passed, 0 failed,
  one manual qualification test ignored per profile. The deterministic
  tests check the unchanged five-second path at an aged admission, one
  60-second clock that cannot be reset by local stopwatches, rejection
  before scanning when expired, continued candidate and oversized-input
  limits, typed time versus non-time outcome, cooperative cancellation
  during an actual native visit, scratch removal and subsequent normal
  capture recovery. The initial aged-admission test failed before the
  test-only seam was added, then passed.
- The test-only budget/control is not reachable in a non-test build.
  The production budget, authority, comparison and input/object limits
  have not been changed. The observed native capture clock excludes
  the not-yet-implemented authenticated job admission, subject resolver,
  operation publication, observation lease and desktop transport.
  These must still be qualified under Phase B, including end-to-end
  elapsed time and lifecycle races.

The owner subsequently accepted the measured pinned-directory interference
and sole-worker occupancy for the explicit operation and approved Phase B.
The exact tested Phase A head is `0d4b688365703a22e3e3492ceaac727d0b1dd9df`.
Passing this test-only timing gate does not establish end-to-end
qualification or authorize shipping.

## Phase B native desktop/sidecar qualification (2026-12-11)

Exact measured candidate: `8c58c558fb998a5905b96afcb4413b98d8e588be`
([draft PR #3243](https://github.com/Rambolarsen/orkworks/pull/3243)).
The production capability gate remains false; this evidence is for the
separate activation decision, not a shipping or merge authorization.

The ignored Windows `windows_explicit_extended_desktop_qualification`
fixture creates a new disposable repository and verified independent clone
for each case using the Phase A generator. The test-only router authorizes
the synthetic registered subject with a fresh token. An actual Electron
shell runs the existing renderer and production main transport through
test-only, sender-bound IPC; the token is not exposed to the renderer.
Ordinary age is zero (no synthetic elapsed time). The UI explicitly
selects the offered action after a genuine typed ordinary time stop,
observes its operation, and reads each published snapshot/file patch.
Node v22.24.0 and Electron 45.5 were scoped to the worktree.

Ordinary wall time is measured by the Electron main transport, including
request/response overhead; extended admission is the owner-reported
monotonic interval from admission through worker cleanup and publication,
not the polling delay or the renderer wall time. Custody is the measured
simultaneous root-ancestor hold interval (a lower bound on individual
handle lifetimes) during extended traversal. P = partial, U = unavailable;
all extended results below are complete. Times are in seconds.

| Profile | Files | Layout | State | Round | Ordinary | Extended admission | Root custody |
| --- | ---: | --- | --- | ---: | ---: | ---: | ---: |
| debug | 2995 | loose | dirty | 0 | 5.235 U | 15.004 | 14.935 |
| debug | 2995 | loose | clean | 1 | 5.032 P | 13.272 | 13.214 |
| debug | 2995 | loose | dirty | 2 | 5.046 P | 12.971 | 12.907 |
| debug | 2995 | packed | dirty | 0 | 5.083 U | 4.917 | 4.848 |
| debug | 2995 | packed | clean | 1 | 5.044 P | 3.934 | 3.884 |
| debug | 2995 | packed | dirty | 2 | 5.065 U | 4.719 | 4.655 |
| debug | 4403 | loose | dirty | 0 | 5.030 P | 23.843 | 23.768 |
| debug | 4403 | loose | clean | 1 | 5.224 U | 20.992 | 20.929 |
| debug | 4403 | loose | dirty | 2 | 5.044 P | 20.557 | 20.484 |
| debug | 4403 | packed | dirty | 0 | 5.083 U | 8.762 | 8.691 |
| debug | 4403 | packed | clean | 1 | 5.070 U | 8.986 | 8.925 |
| debug | 4403 | packed | dirty | 2 | 5.079 U | 9.351 | 9.284 |
| release | 2995 | loose | dirty | 0 | 5.127 P | 12.319 | 12.263 |
| release | 2995 | loose | clean | 1 | 5.156 P | 11.428 | 11.383 |
| release | 2995 | loose | dirty | 2 | 5.152 U | 12.215 | 12.161 |
| release | 2995 | packed | dirty | 0 | 5.062 U | 3.713 | 3.660 |
| release | 2995 | packed | clean | 1 | 5.057 U | 4.079 | 4.042 |
| release | 2995 | packed | dirty | 2 | 5.064 U | 4.408 | 4.353 |
| release | 4403 | loose | dirty | 0 | 5.192 P | 20.231 | 20.132 |
| release | 4403 | loose | clean | 1 | 5.206 U | 19.539 | 19.491 |
| release | 4403 | loose | dirty | 2 | 5.228 U | 20.199 | 20.041 |
| release | 4403 | packed | dirty | 0 | 5.045 P | 8.631 | 8.568 |
| release | 4403 | packed | clean | 1 | 5.061 U | 9.284 | 9.240 |
| release | 4403 | packed | dirty | 2 | 5.063 P | 9.340 | 9.287 |

- **24/24** expected cases passed the Rust and real Electron shell fixture
  (both profiles, both sizes, both layouts, three independent rounds).
  All 24 ordinary captures reproduced a real typed time stop: 10 partial,
  14 unavailable; none were presented as clean. All 24 longer operations
  completed within the fixed 60-second admission budget: 16 dirty fixtures
  matched three exact files/statuses and total +3/-3, with per-file line
  counts, known patch lines and the published opaque snapshot/file IDs
  verified on the renderer path; eight clean fixtures matched zero files.
- Ordinary transport wall time: 5.030-5.235 s. Extended admission through
  publication: 3.713-23.843 s (maximum debug, 4,403 loose, dirty round 0).
  Extended root custody: 3.660-23.768 s lower bound; ordinary root custody
  4.705-5.003 s. Actual native root rename failed during the held traversal
  and succeeded after return in all 24 cases; raw HEAD and index bytes were
  unchanged. All 48 ordinary/extended scratches verified absent on return.
  Extended diagnostics recorded no time, partial or failure stop.
- These are same-subject sequences after the ordinary capture; neither
  first-touch nor independently cold. Phase A's separate independent
  series remains the conservative evidence of possible longer occupancy.
  No cache eviction, antivirus changes, hard interruption guarantee or
  guarantee of harmless editing. No user repository was mutated.
- Native route regressions exercise cancellation during real held native
  work, shared slot busy until cleanup, independent 10-second lease
  supervision without status traffic, one-use receipt, stale exact-ref
  and foreign-session rejection, old ordinary shape and non-time limits.
  The real shell regression uses a synthetic bridge to exercise older
  backend absence, ordinary partial/unavailable eligibility, exact
  generation/scope, cancelling, late start disposal, source-only
  invalidation requiring Refresh, and terminal attachment/reading behavior.
  Both TypeScript boundaries, 25 focused desktop tests and three real
  shell regression scenarios passed; focused Rust debug/release suites
  each 50 passed, two manual qualifications ignored. Non-test cargo
  check, formatting and diff checks passed.
- Independent fixture review and independent log audit confirmed all 24
  case identities, outcomes, timing ranges, 48 cleanup checks, 24
  editing-interference checks and known clean/dirty results; no material
  discrepancy. This exercised actual authenticated routing, native
  Windows capture/cleanup, Electron transport and renderer, not a packaged
  installer, production main/preload registration, or a physical coding
  terminal. Shell terminal continuity uses the synthetic session/socket
  fixture. Raw HEAD/index equality is a narrower read-only observation
  than an exhaustive repository mutation audit.

Earlier test-driver setup failures were resolved before any qualifying
capture (missing test import, incorrect synthetic launch CWD); they are
not counted as matrix results. No cap was increased.

### Broader candidate verification

The candidate passed the pinned native Windows prerequisites, Rust build,
Rust formatting and Ollama route-policy dependency check. The complete
`scripts/verify-repo.sh` run was not green: its Rust binary suite stopped
at 3,280 passed, five failed, 65 ignored. The five failures occur in the
unchanged Codex-native protocol fixtures at connection/shape validation
and reproduced in a serial focused run (five passed, five failed);
no baseline rebuild was performed. The seven remaining Rust integration
targets were run separately: two applicable tests passed, two manual
tests remained ignored and four targets had no Windows tests.

The unaffected later verifier steps were attempted separately. OpenCode
reporter: 57 passed, two failed (the existing launch-selected and legacy
capture context recipient assertions reproduced on Windows and WSL).
Electron native ABI repair: one passed; desktop production build passed.
The full native Windows desktop test run reported 2,074 passed, 19 failed,
10 skipped (2,103 tests); the three Changes/round-trip scenarios passed
in that run as well. Failures covered other surfaces (Actions hover,
navigation identity, file custody/cache, packaged-path resolution,
APM install/inventory and Peon debug metadata); the Actions hover failure
also reproduced alone. These are not claimed to be a full green
repository or established baseline failures. No unrelated subsystem was
modified to bypass them.

This completes the native qualification evidence for the dormant
candidate. The separate owner activation decision, applicable current
diff review, required CI and merge gates remain outstanding.

## Reconciled Phase B native matrix

Current-main reconciliation against
`7f37122553423742b9c975ab4c5642bf2f87abc8` produced the exact measured
dormant code head `389ea51b3ed00d6e5e913b66d6ecdf309a82dcc3`.
The previous qualification tag retains 8c58c558; the additional local
reconciled qualification tag retains 389ea51b. Independent merge reviews
confirmed that main's test-only managed-worktree home isolation and runtime
test deadlines preserve the task's production source/custody fences; both
the upstream and extended shell scenarios and documentation index entries
were retained.

The complete native matrix was repeated at the reconciled head, using the
same disposable fixture, explicit UI action, actual Electron transport and
authenticated router, and the same definitions of ordinary transport wall
time, extended admission through publication and simultaneous root custody.
Times are seconds; P = partial, U = unavailable, all longer results complete.

| Profile | Files | Layout | State | Round | Ordinary | Extended admission | Root custody |
| --- | ---: | --- | --- | ---: | ---: | ---: | ---: |
| debug | 2995 | loose | dirty | 0 | 5.263 U | 33.887 | 33.763 |
| debug | 2995 | loose | clean | 1 | 5.294 P | 31.809 | 31.699 |
| debug | 2995 | loose | dirty | 2 | 5.130 P | 18.046 | 17.966 |
| debug | 2995 | packed | dirty | 0 | 5.109 U | 23.223 | 22.990 |
| debug | 2995 | packed | clean | 1 | 5.212 U | 11.824 | 11.736 |
| debug | 2995 | packed | dirty | 2 | 5.090 P | 7.913 | 7.818 |
| debug | 4403 | loose | dirty | 0 | 5.277 P | 40.007 | 39.907 |
| debug | 4403 | loose | clean | 1 | 5.323 U | 28.691 | 28.606 |
| debug | 4403 | loose | dirty | 2 | 5.094 P | 33.011 | 32.890 |
| debug | 4403 | packed | dirty | 0 | 5.128 U | 29.249 | 29.040 |
| debug | 4403 | packed | clean | 1 | 5.107 U | 18.638 | 18.563 |
| debug | 4403 | packed | dirty | 2 | 5.106 U | 15.134 | 15.034 |
| release | 2995 | loose | dirty | 0 | 5.229 P | 15.188 | 15.123 |
| release | 2995 | loose | clean | 1 | 5.201 P | 16.633 | 16.578 |
| release | 2995 | loose | dirty | 2 | 5.158 P | 12.207 | 12.150 |
| release | 2995 | packed | dirty | 0 | 5.040 P | 4.593 | 4.541 |
| release | 2995 | packed | clean | 1 | 5.048 P | 4.602 | 4.555 |
| release | 2995 | packed | dirty | 2 | 5.066 P | 5.647 | 5.580 |
| release | 4403 | loose | dirty | 0 | 5.234 U | 25.303 | 25.100 |
| release | 4403 | loose | clean | 1 | 5.195 P | 20.399 | 20.350 |
| release | 4403 | loose | dirty | 2 | 5.188 P | 24.599 | 24.500 |
| release | 4403 | packed | dirty | 0 | 5.076 U | 18.894 | 18.823 |
| release | 4403 | packed | clean | 1 | 5.036 P | 10.140 | 10.095 |
| release | 4403 | packed | dirty | 2 | 5.122 P | 9.552 | 9.413 |

- **24/24** reconciled native cases passed. 24 genuine ordinary typed time
  stops (15 partial, nine unavailable); 24 complete longer operations
  (16 expected dirty three-file +3/-3 and eight clean zero-file captures).
  All 48 scratches verified absent, all 24 real root rename attempts
  rejected while held and succeeded after release, raw HEAD/index unchanged.
- Ordinary transport wall 5.036-5.323 s; extended owner admission through
  publication 4.593-40.007 s. Fully-held root custody lower bound
  4.541-39.907 s extended, 4.534-5.009 s ordinary. The longest extended
  operation was debug, 4,403 loose, dirty round zero, within sixty seconds.
  No partial/failure/time stop in an extended result. The second matrix
  was slower than the first, but independent disposable fixtures and
  uncontrolled environmental/cache variation prevent a causal comparison.
  Phase A independent first-touch evidence still applies. No cap increase.
- Independent log audit independently confirmed all case identities,
  counts, timing ranges, cleanup/rename evidence and known results.
  The same test-only bridge, warmed same-subject sequence and synthetic
  terminal limitations apply; no packaged activation is claimed.
- Focused merged Rust checks: 50 git_changes (two ignored), 29 managed
  worktree, 2 session location, 14 actions, 13 metadata, 27 retention,
  55 branch documents (one ignored) and 13 probes passed (203 total).
  Release Changes suite 50 passed/two ignored; cargo fmt/check, 25 desktop
  unit checks, both type boundaries, six actual shell scenarios (including
  upstream session-group and terminal lifecycle) and docs build passed.
  The Windows full verifier again stopped at the same five unchanged
  Codex-native protocol fixture failures, with 3,283 passes and 67 ignored;
  no full green result. The canonical architecture guide now reflects the
  stable owner and dormant routes; README's overall claims remain accurate.

Main advanced again after this exact run. Its newer overlapping Rust
changes are test-only fixture isolation; renderer changes concern short
window chrome and session-navigation scheduling. Subsequent targeted
requalification must distinguish its own head and results from the two
full matrices. Neither measured code head was activated or merged.
