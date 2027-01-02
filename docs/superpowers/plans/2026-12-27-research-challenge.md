---
type: Implementation Plan
title: Check one research read in the Rust sidecar
description: Private component for joining the assigned file to one running child and its first report.
tags: [orkworks, taskmaster, research, rust]
status: stable
workflow_status: approved
---

# Check one research read in the Rust sidecar

On 2026-12-27 the owner approved [ADR 0162](../../adr/0162-one-file-research-qualification.md),
its [design](../specs/2026-12-27-research-challenge-design.md) and this
private implementation under [#4038](https://github.com/Rambolarsen/orkworks/issues/4038)
as part of [#610](https://github.com/Rambolarsen/orkworks/issues/610).
Live tools, native trials and ordinary launch remain gated.

## Deliverable

Join real disposable files on macOS and Linux to the
[existing Rust decisions](../../../crates/orkworksd/src/taskmaster/orchestration.rs).
Register private `mod challenge` there. Put the component and tests in
`orchestration/challenge.rs` and `orchestration/challenge/tests.rs` relative
to that file. Reuse [HeldDir](../../../crates/orkworksd/src/held_dir.rs)
and existing SHA-256 support. Keep `ResearchRun` free of file handles.

One non-cloneable `Trial` owns one private `ResearchRun` and its read state.
Never expose mutable access to the run. Use these private calls.

```text
Trial::new(scope: ChallengeScope) -> Result<Self, Refusal>
Trial::apply(&mut self, event: Event<'_>, root: Option<HeldDir>) -> Result<Decision, Refusal>
Trial::read(&mut self, admission: ReadAdmission<'_>) -> Result<[u8; 32], Refusal>
```

`ChallengeScope` supplies the original `Binding` and 33-byte line's digest.
The fixture supplies the reviewed association. A live owner would need to
prove it from the distinct approved plan. `ReadAdmission` supplies the
independently observed binding, original approval ID, child and fresh
borrowed destination directory for one authorized read. Only the host
supplies those facts. The child operation has no arguments.

## Transitions

1. Stage events on a copy of the decision state. Only a valid `Step::Spawn`
   under the exact grant takes the allocated root. Hold the directory and
   `open_file("challenge.txt")` through first publication. Pin the root
   identity and file stamp. Require a single regular 33-byte file. On failure
   discard the staged change. Pinning discloses nothing.
2. Require active research, current approval, exact binding and observed
   `Launch::Running` child including assignment, attachment and generation.
   Match the fresh directory identity to the held one. Open only the fixed
   name relative to the held directory. Compare entry, file and pinned stamp
   before and after reading at most 34 bytes. Check 32 lowercase hex digits,
   LF, EOF and line digest. Return the digits once. Keep their SHA-256 for
   the answer check. No path fallback or change of process directory.
3. Require the same active child and prior read for first `Publish`. Stage
   the existing decision. Compare `Report.value` to the 32 digits' digest.
   The fixture supplies this projection from the validated answer. Repeat
   the directory and file checks against a fresh observation before
   installing the decision. Close the handles. Exact retries use current
   authority and the original receipt without file access.
4. Require a root only for spawn intent and first publication. Preserve
   the existing decisions for other events. End, pause, interrupted launch,
   cancellation, closure or uncertain identity stops disclosure. A failed
   file check closes handles and permanently stops this trial's reads and
   first publication. Preserve run counters, report, occupancy, cancellation
   and ordinary end handling. Never rearm after loss or restart.

## Acceptance and checks

Start with a failing test using two disposable roots and different random
values. Exercise the actual transitions through `Trial`, including readiness,
the same parent's matching result, summary and UI finish. Check both the
[normal trace](../specs/2026-11-12-research-input-control-prefix-design.md#proposed-normal-version-trace-and-local-effect-contract)
and readiness before the report.

- Deny missing approval, wrong grant, proposed or unknown launch, changed
  lease, workspace, source, child, assignment, attachment or generation.
  Check no disclosure and unchanged run state on refusal.
- Substitute the root or file before read and again in separate cases
  before publication. Include equal bytes, missing entries, links,
  nonregular files, invalid length, syntax and digest. Check handle release,
  no automatic retry, unchanged originals and fixed errors without secrets.
  Test unsupported-platform denial independently of the POSIX cases.
- Deny a second read, a report without a read, stale task version, wrong
  answer, conflicting retry and cross-run replay. An exact retry returns
  the same receipt bytes. A report cannot change task version or free a slot.
  Neither readiness nor report alone permits success.

```bash
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd taskmaster::orchestration
node --test docs/validation/research-file.test.mjs docs/validation/research-startup-components.test.mjs
```

Run the [sidecar checks](../../../crates/orkworksd/AGENTS.md) and
`bash scripts/verify-repo.sh --rust --docs`.

## Private implementation

The [reader](../../../crates/orkworksd/src/taskmaster/orchestration/challenge.rs)
stages spawn before opening the file and keeps the original handles through
first publication. The [submission check](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/submission.rs)
now derives the projection in step 3 from the complete
[first request](../../validation/first-report-producer-contract.md#exact-first-report-request-and-acceptance-order).
`Trial::apply` refuses a supplied `Report`. The host supplies the reviewed
label bindings, the reservation source digest, the current child and the
next input revision independently of the request.
The trial checks the source digest before consuming the slot and checks
the reservation identifier again on submission.

`Trial::submit` charges the authenticated child before parsing or lookup.
It checks the question, assignment and generation, verifies the evidence
against the original 33 bytes and compares the established answer to the
32 digits read. A host binding change, failed file check or admitted answer
mismatch retires the handles. Refusals publish no event.

First acceptance replaces the handles with the canonical request (at most
32 KiB) and its [v1 receipt body](../../validation/fixtures/research-file-receipt.json).
The request contains the answer. The child receives only the schema version
and the accepted report ID, version and content digest. The trial rejects
a receipt containing the file's 32 hexadecimal digits, even in a mixed-case
report ID, before publishing anything. The run decision stays internal.

The trial checks the child and request rate again on replay. The request
bytes, fingerprint and input revision must match. The trial then checks
the original task version, report digest and answer digest against those
bytes and rebuilds the expected receipt. A different cached body fails
even when its head matches. An exact retry returns the same body without
reopening the file or advancing any version, including after readiness
changes the current task version. The replay flag stays outside the body.
Neither request nor reply enters snapshots, hints
or diagnostics. A binding change, workspace loss, child end, closure or
dropping the trial releases the pair. This private check sends no HTTP
response and supplies no [durable receipt](../../validation/first-report-outcome-inventory.md).

The [parent read and result](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/collection.rs)
use a separate in-memory record. After publication the original parent
can collect the verified 32 digits with a current snapshot, including
after ordinary child exit. The event alone carries only a reference.
`Trial::apply` refuses a supplied `Coordination`.

`Trial::coordinate` checks parent authority, charges the shared parent
request limit and checks the issuing owner of any read before lookup.
A new [canonical result](../specs/2026-11-15-research-continuation-design.md#parent-coordination-request-and-original-receipt-proposed)
must match the task, reservation source, original child, readiness and
current task version. A completed result also requires the exact 32 digits
as its summary. A blocked or failed result keeps cancellation available.

On acceptance the trial replaces the pending answer with the original
request bytes for exact retries. The summary limit is 2 KiB and the
decoder uses the enclosing row's 16 KiB ceiling. A retry must match the
saved bytes and fingerprint even after task advancement. Parent loss,
workspace loss, a changed host binding, closure or dropping the trial
releases this record. The caller owns any answer it already received.
No durable receipt or native delivery follows from this check.

The [completion check](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/completion.rs)
uses the [accepted offline summary and finish requests](../specs/2026-11-15-research-completion-design.md#scoped-owner-acceptance--2026-11-15).
The trial covers one task without reviews, one report and the first
summary. The host supplies the original parent attachment and input digest.
The [fresh input sequence](../specs/2026-11-12-research-input-control-prefix-design.md#proposed-normal-version-trace-and-local-effect-contract)
uses revision 2 for assessment and 3 for the first report. The trial
retains the report identity, canonical size and digest after child exit.

`Trial::synthesize` checks the original parent and shared request limit
before lookup. The first summary must cite the selected report and match
the run version, completed plan, current input and parent runtime. Its
canonical body fits in 8 KiB. A byte-identical body can recover the
original decision even if the expected run version changes.

`Trial::review_finish` pairs the selected summary with the exact Main
request. `Trial::finish` rechecks Main and the review before admission.
Research-only, no-go and declined-execution choices end run authority.
Only an exact retry with the original review can recover a finish decision
after closure. The trial keeps the summary and finish request in memory
for that lookup. Workspace loss, a changed host binding or dropping the
trial ends lookup. A caller can still hold the review it received.
Neither summary nor finish text enters the event stream or diagnostics.

The [tests](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/tests.rs)
exercise both orders of readiness and publication with different random
values. They replace the directory and file with equal copies at each
checkpoint and check loss, replay and denial. The [request tests](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/tests/submissions.rs),
[collection tests](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/tests/collection.rs)
and [completion tests](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/tests/completion.rs)
check the [JavaScript fixture](../../validation/research-file.test.mjs)
through finish, original-owner reads and independent retry lifetimes.
These tests cannot prove that a real allocator, tool or session supplied
the observations.

The [workflow test](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/tests/workflow.rs)
compares two fresh trials with the [synthetic steps](../../validation/fixtures/research-file-workflow.json)
in the [isolated preview](../../../apps/desktop/AGENTS.md#isolated-workflow-preview).
The second trial refuses the first trial's accepted report even when the
task versions match. In both orders the child holds its slot through
research finish and releases it on observed exit. Only step names, counters,
child phases and state flags appear in the fixture.

## Review and recovery

Dependencies 3/5 for two existing interfaces.
Blast radius 1/5 with no runtime caller. State 2/5 for temporary handles.
Reversibility 1/5 as removing the module needs no migration. Uncertainty
3/5 for filesystem changes between observations. Total 10/25.

A stale directory handle can hide redirection. The independent root check
and relative reopen address that risk at the observation points. Continuous
Git custody, real authorization and atomic revocation remain unproved. No
provider, process, tool registration, Git mutation, storage change, API
or UI. The [live gates](../specs/2026-12-27-research-challenge-design.md#remaining-gates)
stay closed.
