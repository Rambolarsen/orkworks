---
type: Implementation Plan
title: Verify a one-file preparation commit offline
description: Check the original manifest and ordinary lineage against independent expectations without opening a store or granting a launch.
tags: [orkworks, taskmaster, research, storage, recovery]
status: stable
workflow_status: approved
---

# Verify a one-file preparation commit offline

After a lost reply, a valid-looking manifest with an omitted charge must
never produce a prepared result. For [#610](https://github.com/Rambolarsen/orkworks/issues/610),
check the [original commit proof](../specs/2027-01-02-one-file-storage-design.md#compute-and-check-the-proof)
against separately supplied expectations and the existing read-only
decision. An accepted lookup identifies C even after a later D. It never
changes the trial.

The owner approved [ADR 0176](../../adr/0176-one-file-storage.md),
the [design](../specs/2027-01-02-one-file-storage-design.md) and this
private Rust step on 2027-01-02 under
[#4410](https://github.com/Rambolarsen/orkworks/issues/4410).
Keep the production opener disabled. No database, DDL, registration,
migration, storage owner, native process, fixture workspace, API, UI,
credential or live trial.

## 1. Check the exact attachment manifest

- [x] Add a private `proof` module below
  [challenge/preparation.rs](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/preparation.rs)
  with tests under `preparation/proof/`. Use the existing
  [canonical wire checks](../../../crates/orkworksd/src/taskmaster/root_bootstrap/wire.rs)
  and [child identity validator](../../../crates/orkworksd/src/taskmaster/child_sources/wire.rs).
  Keep the format 7 reader unchanged.
- [x] Take the independently expected workspace, storage epoch, H,
  frozen P, creation string, attachment ID, assignment source digest and
  complete set of typed table keys with before and after projections.
  Supply the observed raw manifest, CommitRef, ordinary lineage and
  original hierarchy wrappers separately. No expected value comes from
  parsing the observed manifest.
  Reject duplicate keys, empty sets, unsupported tables, invalid counters,
  noncanonical encodings, unknown fields and out-of-budget inputs before
  comparing. Use checked byte and row counts, including nested keys.
- [x] Recompute the version 8 row commitments, ordered changes and command
  digest. Check the closed command, null claim, exact H, successor and C.
  Require one inserted `ordinary_child_lineage` and one inserted
  `one_file_preparation_authorizations` at the same full P. Check the
  lineage member, original creation and exact excluded commit link. Bind
  every excluded link, including the initialized summary checkpoint, to
  C. Compare original wrappers to the supplied projections after removing
  only the specified outer links. A prior origin inside a projected body
  stays committed.

Use the design's [closed table and operation list](../specs/2027-01-02-one-file-storage-design.md#what-c-covers).
Require the fixed inserts and replacements and the five zero balances.
Check the supplied counter deltas and summary branch, including the
never-initialized marker. Deny any deletion or changed plan here.

The independent owner supplies the complete approved effect recipe,
validated profile admission and original row projections. This step checks
the supplied set for exact equality. It cannot determine whether a source
codec, balance calculation, catalog scan or historical read is complete.
Do not add a caller-selected command, exclusion list or completeness flag.
Keep version 8 checks out of the existing reader.

## 2. Require the proof on read-only resolution

- [x] In `preparation.rs`, route the private `Expected::resolve` committed
  branch through the proof check. Keep the worker's publication path
  separate. Bind the raw 32 digest bytes of H and C to the existing header
  identities and compare the exact sequence numbers. Take the full wire
  identities and their matching opaque references from the independent
  expectation. Never truncate, parse the display form of an opaque ID or
  treat a digest as a substitute for P.
- [x] Preserve every [current lookup check](../specs/2027-01-02-one-file-preparation-design.md#recovery-after-interruption).
  Require the original proof and the owner observation at the same
  authorized current view. A mismatch returns unavailable. A proven
  rollback requires the full old view and no committed proof. Unknown
  disposition or missing evidence stays unavailable. Keep the trial,
  handoff, grants, controls and later state inaccessible to the verifier.

The owner still supplies authenticated scope, identity joins, original
outcome, complete direct membership and uninterrupted custody. Matching
bytes cannot establish any of those facts. Do not model restart continuity
by comparing two files or accepting a caller's Boolean.

## 3. Verify with independent inputs

- [x] Start with a failing case where the owner references match but a
  recomputed manifest omits a charged row. Include a positive fixed
  known answer for the row and change domains calculated independently
  of the Rust encoder. Use synthetic non-secret bytes only.
- [x] Given an otherwise valid original C, change one before value, key,
  digest, typed identity, frozen version, source, creation, permit origin
  or outer link. Rehash the altered side. Each lookup must refuse.
  Cover extra, missing, duplicate and reordered changes, mixed version 7
  inputs, overflow, exact limits and one byte or row over the limit.
- [x] Check C at C and after D, later ordinary-only changes, stale current
  membership, missing owner evidence, conflicting rollback and commit,
  repeated lookup and loss of the original reply. Only an intact proof
  with the original owner evidence returns C. No lookup enables startup.

Run the focused tests first. Require each filter to select tests and
pass, followed by the full repository check.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- taskmaster::orchestration::challenge::preparation::proof::
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- taskmaster::orchestration::
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- session_application::research_bridge::
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- taskmaster::hierarchy_storage::connection::research::
bash scripts/verify-repo.sh
```

## Plan review

Keep one deliverable. A standalone digest helper could pass while the
lookup still accepts unchecked commitments. The rehashed omission case
must exercise the read-only decision. The retained bridge and format 7
checks guard the existing path. No source or initializer codec is required
to compare supplied projections.

| Risk for this offline step | Evidence |
| --- | --- |
| Dependencies 3/5 | Existing byte validators, private decision and independent owner inputs |
| Blast radius 1/5 | Private lookup with no production caller |
| State changes 1/5 | Bounded read-only comparison in memory |
| Reversibility 1/5 | Revert code and tests without changing stored bytes |
| Uncertainty 3/5 | Fixed answers and disagreement tests can check byte handling only |

Total 9/25 for the offline step. **Approved for offline checks.** A fresh
builder review found no blocking questions. The table inventory and
summary checkpoint exclusion were checked against the existing preparation
and summary rules.

**Investigate before physical work.**
Restart continuity, physical rollback, schema parity, authority and the
[common platform](../specs/2027-01-02-one-file-storage-design.md#evidence-before-activation)
remain unqualified. Require separate designs and evidence for them before
opening storage or attempting live orchestration.

## Private implementation

On 2027-01-02 the [read-only lookup](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/preparation.rs)
began requiring the [original proof](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/preparation/proof.rs)
for a committed result. The separate worker still requires current publication
and a single-use handoff. The proof cannot create one.

The lookup previously accepted matching references without a manifest.
Removing one source charge and recalculating the commit and outer links
also reproduced the incorrect prepared result. Both now return unavailable.
The tests compare the lineage and a 21-change commit with fixed digests
computed separately in Python. They cover ordinary-only advances and
both summary branches. Recalculating both copies of the summary with
a different child or assessment also fails, even at identical byte counts.

The tests also reproduced an incomplete check of the initial summary.
Even with matching row and checkpoint, a finding, a satisfied outcome
or a substituted criteria digest could pass after recalculating all
charges and links. The lookup now reconstructs the full material from
separately supplied criteria and rubric. It reuses the existing initial
summary calculation without changing format 7 behavior. Both inputs
count toward the joint byte limit.

On macOS, 163 orchestration tests including 17
proof cases, 57 retained bridge tests and 499 format 7 research tests passed.

The verifier checks projected byte charges and the original changes.
It relies on the owner for validated source bodies, prior membership,
authority, current balances and paired continuity. The synthetic inputs
cannot establish durability or qualify a restart.

## Restart and platform checks on 2027-01-02

The private lookup previously accepted a different ordinary database UUID
when the generation and creation time matched. It now requires the exact
three ordinary fields and compares the canonical UUID to the owner's
original capture. The [recovery tests](../../../crates/orkworksd/src/taskmaster/orchestration/challenge/tests/preparation.rs)
recalculate the commit after changing the authorization. They also cover a
missing UUID, uppercase spelling and an extra field.

The restore test models a deletion by advancing the ordinary generation
while keeping the original lineage. It then advances the hierarchy head.
Restoring either side or both returns unavailable when the owner's current
view disagrees. Losing the owner outcome on restart also returns unavailable,
even if all supplied records agree. The test supplies those views in memory.
It does not detect a restore independently or exercise a disk crash.

On macOS the orchestration filter above passed 165 tests. The reader rejects
Windows, the target of the [paired storage proposal](../../adr/0112-pair-native-enforcement.md).
The three [production admission tests](../../../crates/orkworksd/src/taskmaster/hierarchy_storage/admission_tests.rs)
passed on the same host. Repeat them with the following command.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- taskmaster::hierarchy_storage::admission_tests::
```

The opener refused fresh, partial, empty and unknown stores without creating
directories or changing existing files. No target qualifies for a live trial.
