---
type: Design Proposal
title: First research report cutoff qualification
description: Accepted timing rules for natural exit, explicit stop and run cancellation during one first research report.
tags: [orkworks, research, orchestration, qualification]
status: draft
workflow_status: first-report-cutoffs-accepted-qualification-pending
---

# First research report cutoff qualification

## Accepted natural exit cutoff

On 2026-12-12 the owner selected the recommended alternative from
[PR #3316](https://github.com/Rambolarsen/orkworks/pull/3316) for the first
child report of one retained-file research task with one local collection.
The [four rules below](#decision-for-one-retained-file-first-report) govern
this case. They supersede the earlier requirement to prove physical liveness
through commit **only for natural exit**. The strict timelines below explain
the original qualification problem.

The ordinary owner orders final authorization (the reservation) against waiter closure for the
same launch generation. A process can exit before the waiter records closure.
The owner accepts that a still-valid capability can be used in this interval,
which has no proven time bound. Delay in the driver receiving the exit event
after closure can never extend authority.

| Order to exercise | Expected evidence |
| --- | --- |
| Request queued → waiter closes → final authorization | Deny before writing, even with the driver paused. A retry after closure fails before receipt lookup. |
| Natural exit → waiter paused → final authorization → waiter closes | Only the exact authorized candidate may settle if all independent checks hold. Record the observation delay separately from the authorization order. |
| Final authorization → natural exit observed → commit | Allow one complete outcome. Suppress stale delivery. A competing first request cannot share the authorization. |
| Final authorization → explicit stop or run cancellation → commit decision | Roll back the entire attempt. The earlier reservation cannot override either veto. |
| Commit decision → explicit stop or run cancellation → durable commit | Stop proceeds immediately. Only the exact candidate may settle. Verify the complete outcome and suppress stale delivery. |
| Durable commit → explicit stop or run cancellation | Preserve the original receipt and outcome. Revoke further submissions and retries before lookup. |
| Resume, replacement or namespace change before durable commit | Deny even after the commit decision. Prove zero report effects. |
| Crash during settlement | Recover the complete original outcome or proven rollback. While uncertain, retain the owner and capacity and fence dependent work. Restart cannot recreate authorization. |

For each order, inspect the report, head, receipt and derived effects together.
Exercise a changed header or newer bridge as a denial even when authorization
won. Ordinary stop and end must proceed while publication is stalled.
These are qualification criteria. Gate 2 remains **Investigate** pending
the original lineage, independent revocation and storage proofs.

## Accepted stop and cancellation cutoff

On 2026-12-12 the owner approved [option 2 in #3344](https://github.com/Rambolarsen/orkworks/issues/3344).
For the same single retained-file task and local collection, this replaces
the earlier requirement that every stop or cancellation before durability
must prevent the first report. It changes neither corrections nor user writes.

The waiter reservation orders one candidate against natural exit. It gives
no permission to ignore Stop. After staging **all** effects in the owning
transaction, revalidate the exact request, effect set, header H, full read set
and independent fences. Before committing, order one irrevocable decision
atomically against both explicit stop of that launch generation and cancellation
of that run and attempt. Two separate snapshots leave a race. Refuse a route
without a common order or with an ambiguous exit cause.

- If either veto wins, abandon the candidate and roll back every staged effect.
  A failed or uncertain rollback requires reconciliation before claiming denial.
- If the decision wins, only that exact transaction may finish. Stop still
  signals immediately. Either veto closes admission, retries and stale delivery
  without waiting for disk. Settlement can take arbitrarily long or fail.
  The decision proves neither durability nor success and cannot be reused.
- Preserve cancellation and any independent lifecycle changes. A late report
  cannot reopen a run, restore authority, launch work or overwrite newer state.
  Resume, replacement, namespace changes, final completion, broken lineage,
  header or bridge drift and all other independent vetoes still apply through
  durable commit. If any cannot be enforced, refuse the route.

Exercise each ordering in the table separately for explicit stop and run
cancellation. Stall storage before and after the decision, including after the
commit hook returns but before disk commit for a SQLite route. Verify ordinary input,
stop and end continue. Crash on both sides of durability and reopen through
the owning recovery path. Inspect the entire effect set listed in step 3
below. A missing response proves neither rollback nor commit.

At [7370220b](https://github.com/Rambolarsen/orkworks/tree/7370220bf5cdfb47a6c18ee60d469748cc0d129b),
the [waiter](https://github.com/Rambolarsen/orkworks/blob/7370220bf5cdfb47a6c18ee60d469748cc0d129b/crates/orkworksd/src/runtime/session_runtime/waiter.rs)
only reserves a candidate in memory. The [production opener](https://github.com/Rambolarsen/orkworks/blob/7370220bf5cdfb47a6c18ee60d469748cc0d129b/crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs)
refuses the unqualified profile. The test journal cannot supply a complete
report transaction. This decision does not qualify a storage route.

## Original qualification scope

This proposal addresses [the remaining first-report qualification decision](../../validation/first-report-producer-contract.md#first-report-readiness-on-current-main)
for [#1689](https://github.com/Rambolarsen/orkworks/issues/1689) and
[#1089 Gate 2](https://github.com/Rambolarsen/orkworks/issues/1089). Its positive
case is the accepted single retained-file research task and one local report
collection. Gate 2 stays Investigate. The evidence requirements here precede
selection of a native route, a runnable qualification plan, and runtime approval.

## Authority and ordinary-session evidence

The sidecar owns the report admission and publication decision. The ordinary
session application and its qualified store own the original child preparation,
actual runtime outcomes and current producer revision. A future qualification
must observe both owners for the same child, assignment and attempt. Session
status, a PTY handle, a report bearer, or a caller-supplied session ID alone
cannot supply the ordinary owner's evidence.

| Evidence | Required join |
| --- | --- |
| Original preparation | Resolve the reserved ordinary `orkworksHierarchyPreparation` member and its complete `ordinary_child_lineage` projection. Match the original child session and creation identity, full frozen assignment identity, attachment ID, research-assignment-source digest and preparation commit. At that commit require the original research authorization, source, attachment and both lineage representations from the same complete `research-source-attach` outcome. |
| Current child runtime | Resolve the runtime and producer revision from the actual ordinary owner for that same child and attachment. Require the same workspace, run, approval and attempt, and the exact active child sidecar/launch generation bound to the volatile report capability. Verify the eligible run state and current workspace/epoch, namespace, lease and health for the child's own authority. |
| First report | Join the authenticated stream to the exact captured current runtime, live task CAS, empty head and proven absence of accepted stream history and receipt. Preserve the earlier frozen assignment version. Use version 1 and a null expected head. Resolve collection, expectation, consumer and resource origins from their own records. |

The original and current joins follow the
[accepted preparation ownership](2026-11-13-research-preparation-authorization-design.md#scoped-owner-acceptance--2026-11-15)
and [research prefix](2026-11-12-research-input-control-prefix-design.md#scoped-owner-acceptance-and-first-prefix-component-packet).
The [child report submission rules](2026-10-04-orchestrator-preparation-design.md#authenticated-report-submission)
put current authority and rate checks before receipt lookup. Exact authorized
retry can return only its original receipt, before live CAS, without another
publication. Revoked authority denies before lookup.

## Publication order to qualify

Apply the [waiter cutoff](#accepted-natural-exit-cutoff) and the later
[transaction decision](#accepted-stop-and-cancellation-cutoff) to step 2
and the evidence table. All independent fences remain strict through commit.

1. Capture the hierarchy owner’s current header H and the internally resolved
   read set, including typed authority, the ordinary owner’s exact
   runtime/revision, original preparation proof, absent keys, and consumer and
   resource membership. Derive the complete first-report effect union from
   the captured facts.
2. Revalidate H and that complete set at the owning publication boundary.
   Order the reservation against waiter closure and the staged transaction
   against stop and cancellation as specified above. An unresolved ordinary
   or native disposition supplies no live authority. Prove the order at the
   owning source even when notifications are delayed. An earlier admission
   or a last unprotected check cannot establish that order.
3. If revalidation wins and the commit is proven, join the predecessor H and
   successor C to the same first acceptance. Verify the report object, head,
   original receipt, selection, expectation/collection and input/run changes,
   and all prescribed summary, resource, index and proof effects at C. Read
   the ordinary preparation and current-runtime facts at their own proven
   origins. The report adds no ordinary bridge revision, task outcome, slot
   release or launch grant.

The [complete outcome rule](2026-11-23-research-command-proof-design.md#capture-derive-and-revalidate-one-complete-outcome)
and the [first-report effect union](2026-11-12-research-membership-publication-design.md#first-report-read-set-and-original-to-final-effects)
supply these boundaries. A trace must identify which owner supplied each fact,
the exact H and C for the accepted report, and the observed ordering. This
evidence proposal leaves storage and transport mechanisms to their own
qualification. Ordinary input, stop and end stay independent of hierarchy
SQL, fsync, discovery and recovery.

## Required observations and outcomes

| Case | What the proposed evidence must show |
| --- | --- |
| Acceptance while authority is live, then child ends | One complete durable H-to-C outcome from the exact current runtime. End revokes that generation for later submissions and retries. Historical acceptance remains available under existing authorized read rules. |
| Waiter closes before authorization or authority is already revoked | Deny the captured request. Verify zero report effects independently of lifecycle changes. |
| Exit or revocation races publication | Apply the two accepted cutoffs above. Require owner evidence for both orders and all remaining strict fences. Interleaved logs and UI notifications cannot prove the order. |
| Child resumes after capture | The captured old-generation attempt has no report effects. A subsequent old-generation request denies before lookup. A separately authorized current request resolves and revalidates its own facts, including the original attachment and unchanged preparation lineage. |
| Current capability with a mismatched attachment or original source | Deny the cross-assignment attempt with no report effects. Missing or unresolvable owner evidence is unavailable. |
| Authority remains current but a source, H or read-set member drifts | Deny the captured attempt with no report effects. Preserve the independent change that caused the drift. |
| Two different requests contend for the same empty head | With both captures observing absence at the same H, prove exactly one first acceptance. Establish the losing request's conflict and absence of a receipt or derived effects. An indeterminate winner or durability result remains unavailable. |
| Response is lost after durable commit | An otherwise currently authorized exact retry counts toward the normal request-rate budget and returns the original receipt before live CAS. It leaves the publication evidence, durable resource charges and version counts unchanged. |
| Crash or I/O failure around the durable boundary | Proven rollback has no attempted publication effects. Proven commit retains the complete original C. Unknown disposition remains unavailable/reconciling with the existing owner, proof and capacity retained, until the owning recovery path resolves it. |

Record acceptance only with an owner-proven complete durable outcome. A
read-only exact retry must identify that original outcome. Record denial
when the owning reads prove the attempted report has no effects, even if a
separate lifecycle change committed. Incomplete proof, indeterminate owner
ordering, or unresolved commit disposition is unavailable. Retain the original
owner and conservative capacity when disposition remains unresolved.

Record the evidence using exact versioned source references, non-secret
generation associations, proof origins and verdicts. A trace must establish
absence or completeness using the owning read and proof paths. A test-side
snapshot, emitted event, request token or HTTP response cannot prove it alone.
Keep bearer values, prompt and transcript bodies, and unrelated session data
out of the record.

## Owner decision

The original evidence request and its disposition are recorded below.
A route-specific qualification plan must name an exact
supported child route, the ordinary and hierarchy evidence owners, the race and
recovery controls, and the finite execution and retention budget. The
[physical profile boundary](2026-11-24-research-physical-profile-design.md#scoped-owner-acceptance--2026-11-24)
continues to track its independent authority, custody, storage activation and
native bridge gates.

## Qualification route preflight

Source inspected at `d28eee10127adab17fdadcfaf7278392c147c419`. A runnable
qualification plan needs three observations from the same attempt.

| Required observation | Source evidence and remaining prerequisite |
| --- | --- |
| Report authority and cutoff | A scoped text search in `crates/orkworksd/src` and `apps/desktop/electron` found no match for `submitResearchReport`, `ResearchReportCapability` or the proposed research reports route. Identify the supported child route and the owners of its lifecycle and revocation observations. |
| Original ordinary child lineage | The same directories have no matches for `orkworksHierarchyPreparation` or `ordinary_child_lineage`. The [ordinary storage contract](https://github.com/Rambolarsen/orkworks/blob/d28eee10127adab17fdadcfaf7278392c147c419/specs/session-storage.md) records pending implementation and rollout. The [planned ordinary bridge](2026-11-12-research-input-control-prefix-design.md#inspected-owners-and-proposed-responsibilities) needs evidence of preparation and current runtime from their ordinary source owner. |
| One durable hierarchy publication | The [production storage opener](https://github.com/Rambolarsen/orkworks/blob/d28eee10127adab17fdadcfaf7278392c147c419/crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs#L12-L15) returns `unqualified profile` before inspecting the path. Identify a qualified owning publication boundary that can supply H, C and recovery evidence. |

A source match alone would still need verification of ownership and ordering.
Gate 2 remains Investigate. Once a specific route can name both evidence owners
and its publication boundary, the next written plan can pin the execution
budget, race controls and retained evidence. The owner decision was pending at
this baseline.

## Scoped approval and qualification plan

When asked to approve the written evidence requirements from
[#2481](https://github.com/Rambolarsen/orkworks/pull/2481), the owner answered
“keep going.” That response was interpreted as approval to draft the plan for
one retained-file research task and one local report collection. Execution,
retention and activation require their own approved scope.

**Disposition: Investigate.** On `843415ce573bf344182489e00bdf24ec67b850ab`,
the production opener still refuses the unqualified profile before path I/O.
The source preflight identifies no route joining all three observations. An
executable plan needs the following decisions and evidence in order.

1. **Identify the route and owners.** Pin the revision, platform, child launch
   route and report entry point. Identify the ordinary owner's authoritative
   original preparation and current runtime reads and the hierarchy owner's
   publication and recovery reads. Verify that each source is available for
   the same child, assignment and attempt. Stop with the missing owner or
   qualified dependency if any source is absent.
2. **Specify how to observe ordering.** Name the owner-controlled points for
   capture, waiter closure, reservation, stop, cancellation, resume,
   revalidation, the commit decision, publication
   and recovery. Map the required observations above to those points, covering
   both orderings near the durable boundary, delayed notification, generation
   changes, conflicts, retry and unknown disposition. Verify the observation
   points preserve ordinary input, stop and end independence. If ordering
   cannot be proven through the outcome, the attempt is unavailable.
3. **Bound the run and retained evidence.** State the maximum attempts and
   elapsed time, approved fault controls, isolated roots, stop conditions,
   retention duration and cleanup owner. Tie each case to its expected owner
   verdict and proof of a complete original H-to-C outcome or absence of
   attempted report effects. Preserve only the redacted versioned references,
   origins and verdicts specified above. An unresolved outcome retains its
   original owner and conservative capacity until owning recovery resolves it.
   Review that route-specific plan before any run.

The qualification passes when the owning evidence ties original ordinary
lineage and live authority to the same complete durable first acceptance and
accounts for each required denial, retry and recovery case. For the future run,
coordination risk is high because two independent owners must prove ordering.
Blast radius, state changes and reversibility depend on the isolated route and
recovery controls, which remain unknown. Confidence in an executable plan
remains low until the owner-provided observation points are verified.

## Child exit during first publication

At [889c062d](https://github.com/Rambolarsen/orkworks/commit/889c062dd4fa3db7e61ece7c33b997582ee37406),
the [ordinary waiter](https://github.com/Rambolarsen/orkworks/blob/889c062dd4fa3db7e61ece7c33b997582ee37406/crates/orkworksd/src/runtime/session_runtime.rs#L3613-L3622)
waits for the child in a blocking task and sends its result through a channel.
The [driver](https://github.com/Rambolarsen/orkworks/blob/889c062dd4fa3db7e61ece7c33b997582ee37406/crates/orkworksd/src/runtime/session_runtime.rs#L3961-L3966)
closes an [evaluation guard](https://github.com/Rambolarsen/orkworks/blob/889c062dd4fa3db7e61ece7c33b997582ee37406/crates/orkworksd/src/runtime/session_runtime.rs#L3042-L3044)
when it receives the result. That guard governs a different operation.
A report publisher relying on channel delivery could see the same sequence
of events in all three cases below.

| Actual order | Required result under the strict rule above |
| --- | --- |
| Child exits → final check → durable write → driver receives exit | The report must be absent. Channel delay hid an earlier exit. |
| Final check → child exits → durable write → driver receives exit | The report must be absent. Even an accurate check at that instant left a gap. |
| Final check → durable write → child exits → driver receives exit | The complete report may stand if all other proofs pass. |

These are counterexamples for a prospective publisher. The first two orders
would violate the strict rule if the write committed. Returning an error
afterward cannot undo a receipt, selected input or downstream invalidation.
Moving closure to the waiter shortens the delay while leaving the second
race possible. Holding the ordinary session lock across the write would
delay stop and still leave the OS free to end the child. The
[ordinary lifecycle independence requirement](2026-11-12-research-input-control-prefix-design.md#inspected-owners-and-proposed-responsibilities)
rules out waiting for hierarchy storage on that path.

### Decision for one retained-file first report

**Earlier strict option.** Require proof of actual child liveness through
durable publication. With only the observed channel, refuse before writing.
Revisit this route if an owner can demonstrate ordering for all three cases
without delaying ordinary stop or end.

**Accepted natural-exit rule.** Let the ordinary owner order
one final authorization against its first observed exit for that exact launch
generation. This changes the guarantee in both of the first two rows. A child
may have exited before authorization if the waiter has yet to record it.
Scheduling delay has no proven time bound. A holder of the still-valid
capability could submit during that interval. The proposal limits what can
finish, without assuming a short interval.

1. After authentication, rate checks, receipt lookup and preparation of the
   complete candidate, revalidate the original lineage, live generation,
   stream, empty history, task version, header H and full read set. Bind the
   exact normalized first request and its derived effects to that generation.
   Queueing or receiving the request confers no right to finish.
2. Order final authorization and closure in one short in-memory operation
   per generation. The waiter records closure immediately on observing exit,
   before sending the channel result. A missing waiter, wait error or
   unverifiable generation fences admission. Closure first denies publication.
   Authorization first permits only that single in-flight candidate to settle.
   Release the synchronization primitive before storage I/O. Ordinary stop,
   input and end proceed independently.
3. Apply the [later commit decision](#accepted-stop-and-cancellation-cutoff)
   only to explicit stop and run cancellation. Preserve all other strict
   fences through durability. Refuse any route unable to prove these orders.
4. Close further submissions and retries on observed exit. Suppress stale
   response delivery. A proven commit keeps the entire original outcome and
   receipt. A proven rollback leaves no report effects. Unknown disposition
   retains the original owner and capacity for recovery. Process restart
   discards volatile authorization and cannot replay the write. A still-live
   exact retry follows the existing rate and receipt rules.

For review, require separate traces for exit before and after authorization,
a paused waiter versus a paused channel receiver, a competing first request,
stop and cancellation during storage I/O, and crash on each side of commit. A delayed
receiver alone must never extend authority after waiter closure. Check the
owner's persisted effects even when the caller received no response.

The [preparation contract](2026-10-04-orchestrator-preparation-design.md#authenticated-report-submission)
and [command contract](2026-11-23-research-command-proof-design.md#capture-derive-and-revalidate-one-complete-outcome)
apply this decision at final authorization and settlement respectively.
