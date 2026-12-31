---
type: Implementation Plan
title: Commit and recover one research report
description: Delivery steps and evidence needed to publish a retained-file report and recover it after a lost reply.
tags: [orkworks, taskmaster, research, storage]
status: draft
---

# Commit and recover one research report

After a child loses its reply, a parent must see either the complete proven
report or an unavailable result while the writer resolves uncertainty.
Proven rollback leaves the prior state intact. Success means two reopens
verify the original acceptance after a later change without duplicating
charges, reverting current state or restoring child authority.

This plan applies the [approved design](../specs/2026-12-30-first-report-transaction-design.md)
to one retained-file task and one local collection under
[#610](https://github.com/Rambolarsen/orkworks/issues/610). Keep the
[Taskmaster milestone](../../../specs/taskmaster.md#first-milestone--one-codex-research-round-trip)
and its separate trial gates. No new API, store format, migration, native
launch, fault run or production activation is authorized here.

## 1. Verify the original report outcome offline

At [715c48b9](https://github.com/Rambolarsen/orkworks/tree/715c48b9ad0c76c7cd742690c1bb3522450870d6)
the sidecar's `taskmaster/hierarchy_storage/connection/research/proof.rs`
checks preparation effects. Its successful return cannot establish report
acceptance. Paths below are relative to `crates/orkworksd/src/`.

- [x] In `taskmaster/hierarchy_storage/connection/research/`, map each
  [required effect](../specs/2026-12-30-first-report-transaction-design.md#what-commits-together)
  to its source codec, membership evidence, original proof and independent
  expected value. Start with the [publication contract](../../validation/first-report-producer-contract.md#complete-publication-responsibilities)
  and [physical catalog](../specs/2026-11-24-research-physical-profile-design.md).
  Identify missing bindings by name. Stop at any missing owner or codec.
  A test fixture cannot supply missing authority.
  The [evidence inventory](../../validation/first-report-outcome-inventory.md)
  stopped here at `c109d90f`.
- [x] Check the original descriptor, head and receipt bytes with the
  [private codec](../../validation/first-report-outcome-inventory.md#offline-first-report-codec).
- [x] Check [registry commitments and report charges](../../validation/first-report-outcome-inventory.md#registry-commitments-and-report-charges)
  against supplied balances and the original publication manifest.
- [x] Recount the original report balances from supplied workspace rows
  and an independent owner index at H, including other runs.
- [x] Verify [control charges at publication](../../validation/first-report-outcome-inventory.md#control-charges-at-publication)
  alongside the original registry, selection and report balances.
- [x] Check [local collection membership](../../validation/first-report-outcome-inventory.md#local-collection-membership)
  against the original reservation and supplied expectation indexes.
- [x] Check [retained input consumers](../../validation/first-report-outcome-inventory.md#retained-input-consumers)
  through later parent reassessments of the same scope and selection.
- [x] Verify [direct proofs for local changes](../../validation/first-report-outcome-inventory.md#direct-proofs-for-local-changes)
  and retained input and runtime insertions against supplied commit links.
- [x] Check [original proposals and retirements](../../validation/first-report-outcome-inventory.md#original-proposals-and-retirements)
  against the supplied assessments, preparation inventory and reservation.
- [x] Check [retained report evidence](../../validation/first-report-producer-contract.md#retained-report-evidence)
  against the exact original reports and both dependency lookups at H.
- [x] Check [retained evaluation citations](../../validation/first-report-producer-contract.md#retained-evaluation-citations)
  against supplied evidence sources in both directions, including older revisions.
- [ ] Establish physical coverage and original dispositions, then check
  other owner families, shared custody and dependent runs. The remaining
  effect codecs and publication proofs still require independent sources.
- [ ] With all bindings, add private `report_outcome.rs` and adjacent tests.
  Compare the effect set derived from the original request and captured
  reads at H with the supplied proof and retained origins at C. Require
  exact key membership and before/after commitments. Keep header and proof
  controls outside their own manifest. Return verified evidence or
  unavailable. Only the storage owner can establish rollback.
- [ ] Start with failing cases for one missing, extra or repeated change,
  a substituted preparation origin, wrong epoch and incorrect charge.
  Given valid C and a later header D, verify C twice without selecting C
  as current. Use independent expected values so the producer cannot
  validate its own mistake. Keep the production opener refusing before I/O.

## 2. Establish a route before connecting the writer

- [ ] Trace `taskmaster/orchestration.rs` from `apply_report` through
  `session_application/research_bridge/start.rs` and
  `runtime/session_runtime/waiter.rs`. For the same attempt, name the
  original preparation, current runtime, cancellation handle, lease and
  hierarchy writer that can supply the evidence in step 1. Distinguish
  logical ownership from the connection rules in [ADR 0090](../../adr/0090-workspace-hierarchy-sqlite-transactions.md)
  and the scoped [ADR 0106](../../adr/0106-joint-child-preparation.md)
  exception. The latter alone cannot qualify this profile.
- [ ] For each independent veto, document what prevents drift between the
  last check and durability, including after the commit hook returns.
  Cover resume, replacement, final completion, namespace, lease, lineage,
  ordinary revision and header changes. Reject sampling alone, holding
  input or lifecycle locks over I/O, and any route that delays Stop.
  Record any new architectural decision and obtain approval before use.
- [ ] Apply the [qualification prerequisites](../specs/2026-11-30-first-research-report-cutoff-design.md#scoped-approval-and-qualification-plan).
  Require a reviewed route, bounded evidence and explicit trial authority
  before exercising faults. Keep steps 3 and 4 blocked until the route
  and applicable implementation gates are resolved.

## 3. Publish through the owning transaction

- [ ] Replace the model's in-memory installation as the publication point
  on the qualified path. Check the original waiter, authority and rate
  before receipt lookup. Test that a foreign handle never reaches lookup,
  a duplicate counts against rate, changed bytes conflict, and a live
  exact retry returns the original 200 response before current version checks.
- [ ] For a new request, reserve the exact candidate against observed exit.
  Stage the complete step 1 outcome in one hierarchy transaction. Revalidate
  H, reads and fences, then order the decision jointly against Stop and
  cancellation. Test both orders for each veto using the
  [cutoff cases](../specs/2026-11-30-first-research-report-cutoff-design.md#accepted-stop-and-cancellation-cutoff).
  Two competing requests may produce at most one acceptance.
- [ ] Fence reads through settlement. After commit invalidate affected
  snapshots before current reads, preserve later lifecycle changes and
  recheck delivery before sending 201 or 200. Assert no visible candidate
  before commit, no stale reply after closure and no implicit task success,
  slot release or execution grant.

## 4. Resolve interruption through recovery

- [ ] On ambiguous I/O reopen on the same worker. After process loss validate
  the existing store and epoch before reads. Use the step 1 verifier and
  [recovery decisions](../specs/2026-12-30-first-report-transaction-design.md#recovery-after-an-interrupted-reply).
  Test missing and zero-length stores without creating a replacement.
  A commit error alone cannot prove rollback. Preserve the owner and
  capacity on uncertainty. Never resubmit from recovery.
- [ ] Under separately approved controls, interrupt on both sides of
  durability. Verify the complete old state on rollback and every original
  effect on commit. Lose the reply, advance to D and reopen twice. Compare
  receipt bytes, versions, balances, indexes and origins. A missing proof
  must block recovery and replay. A restarted child cannot inherit access.
  Keep power-loss qualification separate from process interruption.

## Checks and review

Run the [baseline suites](../../validation/first-report-producer-contract.md#restart-check-on-2026-12-30)
and the new focused tests from the repository root with
`cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- report_outcome`.
Confirm the new tests
actually run and reject each negative case. Run `bash scripts/verify-repo.sh`
for code changes. The existing journal and synthetic waiter tests establish
component behavior only. Production evidence must come from the same
attempt and both owners under the [storage qualification rules](../../validation/hierarchy-writer-storage-qualification.md).

**Investigate.** Start with the read-only mapping in step 1. The production
`taskmaster/hierarchy_storage/connection.rs` refuses the profile and
`mechanics` compiles only for tests. No verified owner currently spans the
post-hook interval. Keep the production gate closed. If disposition becomes
uncertain, withdraw access and reconcile in place. Reverting code cannot
undo a committed report.

| Delivery risk | Rating and evidence |
| --- | --- |
| Dependencies | 5 — Ordinary and hierarchy owners lack a qualified common route. |
| Blast radius | 5 — An incorrect receipt affects parent decisions and shared accounting. |
| State changes | 3 — One additive acceptance updates existing pointers and balances. |
| Reversibility | Unknown — Recovery of the complete publication remains unverified. |
| Uncertainty | 5 — Existing tests do not prove the ordering through disk commit. |

The assessment is incomplete until recovery is demonstrated.
