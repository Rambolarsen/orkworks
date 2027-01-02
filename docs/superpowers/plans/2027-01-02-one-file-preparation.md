---
type: Implementation Plan
title: Check the original one-file preparation before spawn
description: Require matching ordinary and assignment evidence in the private Rust trial and test recovery without replaying a launch.
tags: [orkworks, taskmaster, research, recovery]
status: draft
workflow_status: proposed
---

# Check the original one-file preparation before spawn

A lost save reply must never cause a second start. Under
[#610](https://github.com/Rambolarsen/orkworks/issues/610), make the
[private trial](../../../crates/orkworksd/src/taskmaster/orchestration/challenge.rs)
reject a bare `Step::Prepare`. Require the [original paired evidence](../specs/2027-01-02-one-file-preparation-design.md#what-the-storage-owner-must-prove)
before advancing from allocated to prepared. A recovery query can explain
the original disposition but cannot advance the trial.

**Proposed scope.** After owner approval of [ADR 0174](../../adr/0174-one-file-preparation.md),
the linked design and this plan, track this implementation separately under
#610. Use supplied observations in private Rust. Keep the production
opener closed. No database, schema, live approval, API, native process,
credential, UI, fault-injection run or production wiring belongs in this step.

## 1. Resolve supplied evidence for one attempt

- [ ] Add `preparation.rs` under
  `crates/orkworksd/src/taskmaster/orchestration/challenge/` and register it
  privately in `challenge.rs`. Start with tests in
  `challenge/tests/preparation.rs` registered from `challenge/tests.rs`.
  Reuse `Binding`, `Review`, `Attempt`, `Assignment` and the existing scope.
  Keep only bounded, typed references to independently validated evidence.
  Accept no arbitrary JSON, answer, file path or caller-supplied success flag.
- [ ] Separate the original expectation from observations of the two owners.
  Match the one-file profile, original approval and parent, file revision and
  digest, startup binding, reservation, frozen version, original allocation,
  creation identity and attachment. Compare the expected epochs, predecessor,
  checked successor, generation change, permit and complete effect references
  with the independently supplied ordinary lineage and hierarchy proof.
  Check original membership separately from current state. No lookup by
  matching contents and no fallback to a retained-file proof.
- [ ] Return a read-only disposition of prepared at the original commit,
  proven rollback, or unavailable. Require owner evidence of rollback and
  the complete old pair. A missing, partial, conflicting or ambiguous
  observation gives unavailable. Accept later state only with verified
  continuity back to the original. No disposition contains a launch grant,
  read handle, startup token or mutable trial.

The model consumes evidence of complete effects. It cannot establish physical
coverage, authenticate a producer or prove durability. Tests must supply
independent values for each side and the expectation. Copying the same
unverified digest into all three would test nothing.

## 2. Require fresh admission in the trial

- [ ] In `challenge.rs`, give `Trial` one private preparation entry that
  consumes a single-use handoff from the original in-flight attempt.
  Bind it to this trial and the exact publication. A historical disposition
  or copied proof cannot construct it. Check the current binding and grant,
  the allocated state and the exact proven commit before installing the
  staged change. Use the existing version and event logic once.
  Reject direct preparation through `Trial::apply`. Preserve the separate
  retained path in `ordinary.rs` and the existing spawn, running and read gates.
- [ ] Exercise both orders of permit and revocation. A revoked grant never
  advances the trial, even with a committed save. Fence a lost reply,
  interruption or uncertainty against another preparation or start in that
  trial. Keep the slot occupied. A later read-only resolution must not clear
  this fence. Preserve Stop, cancellation and ordinary management.
- [ ] Route the [fixture's launch helper](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/tests.rs)
  through the checked path. Keep negative calls direct. Retain both orders
  of report and readiness, stale-report rejection, the original parent's
  answer, finish and observed exit in the [workflow test](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/tests/workflow.rs).

## Acceptance

```gherkin
Scenario: Only a fresh proven preparation can advance the original trial
  Given a current approved attempt with one allocated worktree
  When the original caller receives matching evidence from both owners
  Then preparation advances once and the occupied count stays one
  And a bare prepare, duplicate delivery or foreign attempt cannot advance it
  And a read still fails before the matching running observation

Scenario: A reply is lost after the joint save
  Given the original preparation committed at C and a later change committed at D
  When a fresh authorized reader resolves the original attempt twice
  Then both reads identify C and leave D, the charges and the event cursor unchanged
  And neither read can start a child or reopen the challenge

Scenario: Closure wins after permission to save
  Given a worker has consumed the exact permit
  When cancellation closes the grant before the worker confirms the save
  Then a proven save remains visible as history
  And the trial cannot spawn, disclose the answer or free the slot
```

Also test revoke-first, durable drift after permit, rollback with a spent
permit, one-sided restore, wrong profile, a second parent generation, a
replaced directory, changed file description, mismatched original creation,
missing or duplicate proof, broken continuity and checked counter overflow.
Check that refusal alone advances no version, cursor, charge or slot count.
Assert any required fence, spent permit or loss of authority separately.
Include denial before reservation with zero occupied slots and zero starts.

## Verification and review

First show the existing bare preparation advances the fixture and that
the new denial assertion fails. Run each regression suite separately so
one working filter cannot hide another that selects no tests. Check the
named cases and a nonzero count for each command before running the
repository verifier.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- taskmaster::orchestration::challenge::tests::preparation
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- taskmaster::orchestration::
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- session_application::research_bridge::
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- taskmaster::hierarchy_storage::connection::research::
bash scripts/verify-repo.sh
```

**Ready for owner review of the offline step.** The current fixture passes
a supplied assignment straight to preparation. The retained verifier
accepts a different plan kind, and the startup receiver exists only in
tests. Keep the disjoint checks. The key failure to catch is a genuine
historical commit reused as fresh permission.

| Risk for this step | Evidence |
| --- | --- |
| Dependencies 3/5 | Existing trial, run reducer and supplied owner observations |
| Blast radius 1/5 | Private one-file path without a runtime caller |
| State changes 2/5 | One in-memory transition and a fence on the original attempt |
| Reversibility 1/5 | Revert the private change without migrating or repairing records |
| Uncertainty 3/5 | Tests can check decisions under supplied observations only |

Total 10/25 for this step. **Investigate before live use.** A production
rollback has no verified route yet. Require independent review of the
[remaining gates](../specs/2027-01-02-one-file-preparation-design.md#compatibility-and-open-gates)
and a separate executable plan for the actual owners. No test outcome
changes those gates.
