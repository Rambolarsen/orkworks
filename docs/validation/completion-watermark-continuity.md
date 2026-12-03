---
type: Validation Evidence
title: Completion follow-up watermark continuity
description: Source and synthetic ordering controls for the proposed recommendation follow-up window; current continuity remains unqualified.
tags: [taskmaster, recommendations, observations, qualification]
status: stable
---

# Completion follow-up watermark continuity

[#2763](https://github.com/Rambolarsen/orkworks/issues/2763) tracks outcome
feedback without inferring effectiveness. The owner approved qualification of the
[post-commit watermark and bounded window pilot](https://github.com/Rambolarsen/orkworks/issues/2763#issuecomment-7391883494)
on December 3, 2026. The existing
[recorded-completion evidence presentation](../../specs/taskmaster.md) remains
independent. The new pilot is **not activated**: continuity qualification found a
missing invariant. This report is not a runtime contract approval or a live
workspace failure diagnosis.

## Pinned source and boundaries

Base `46ad027228d70cc15bec5b902f029a39fc9a9855`; macOS arm64 local synthetic
Rust unit controls. No user workspace, live observation, provider, or session
metadata was accessed or modified.

| Source owner | Evidence and limit |
| --- | --- |
| [`complete_recommendation_with_packet`](https://github.com/Rambolarsen/orkworks/blob/46ad027228d70cc15bec5b902f029a39fc9a9855/crates/orkworksd/src/session_application.rs#L1620) | Existing workspace guard, accepted transition, checked packet/target binding, completion event append and rollback; existing retries return without another event. No observation-order fence or durable completion watermark. |
| [`WorkflowObservationStore::open` / `record_locked`](https://github.com/Rambolarsen/orkworks/blob/46ad027228d70cc15bec5b902f029a39fc9a9855/crates/orkworksd/src/workflow_observations.rs) | Each independent open builds a separate cache and reads the retained/counter sequence. A clone shares the inner cache; the counter is written before the observation append. Any counter read error falls back to the maximum retained accepted-observation or tombstone sequence; a readable but malformed counter degrades, and gaps are possible. |
| [`operation::Owner`](https://github.com/Rambolarsen/orkworks/blob/46ad027228d70cc15bec5b902f029a39fc9a9855/crates/orkworksd/src/workflow_observations/operation.rs) | Root-keyed registry shares a weak owner across independent opens. Legacy admission counts operations; it does not serialize independent caches as one counter. SQL admission is exclusive against active legacy operations. |
| [`CapturedWriter`](https://github.com/Rambolarsen/orkworks/blob/46ad027228d70cc15bec5b902f029a39fc9a9855/crates/orkworksd/src/workflow_observations/captured.rs) and [ending evidence composition](https://github.com/Rambolarsen/orkworks/blob/46ad027228d70cc15bec5b902f029a39fc9a9855/crates/orkworksd/src/session_application/sql_writes/lifecycle/history/evidence.rs) | Captured writer shares its original cache, validates claim and revocation, and performs blocking record effects outside application guards. Existing lifecycle/currentness checks surround the write; they do not alone establish every cross-open/counter ordering interleaving. |
| [`SqlObservationWorkspace::open`](https://github.com/Rambolarsen/orkworks/blob/46ad027228d70cc15bec5b902f029a39fc9a9855/crates/orkworksd/src/session_application/sql_writes/observation_opening.rs) | Existing source-only checked opening binds original root/lease/SQL epoch, admits read of a coherent bounded snapshot, and settles the SQL owner. Its existing test switches shared admission to SQL and revokes independent legacy reads/writes without granting producer writes, deletion or AppState adoption. This operation is not an ordinary renderer read; do not activate it merely to measure feedback. |

The session-storage spec retains the existing authorities for recommendations
and observations. SQL transactions do not by themselves make external-file
effects atomic. The owner-lifetime pilot cannot assume a durable counter epoch
or use the legacy cache as a substitute for the SQL-origin snapshot.

## Temporary independent-open witness

A temporary Rust unit witness was inserted into the existing `captured.rs`
`tests` module, with its `candidate()` helper (synthetic Peon obstacle report).
Its binary diff SHA-256 was
`aa853c31839dd40b7ea818a1bd16a255e97c37be1c56cf4e6947e30e7dee7709`.
The witness used a new `tempfile::tempdir`, two independent file-store opens
before either write, distinct synthetic session IDs, and a clone of the first
store. The relevant test body was:

```rust
let root = tempfile::tempdir().unwrap();
let first = WorkflowObservationStore::open(root.path().into()).unwrap();
let second = WorkflowObservationStore::open(root.path().into()).unwrap();
assert!(Arc::ptr_eq(&first.owner, &second.owner));
assert_ne!(first.instance_id(), second.instance_id());
let writer = first.capture_writer("synthetic-a".into(), "creation".into());
let first_row = accepted(writer.record_batch(&FileClaim::new(), 1,
    vec![(0, candidate())]).unwrap().remove(0).1.unwrap());
let watermark = first.inner.lock().unwrap().last_issued_sequence;
let second_row = accepted(second.record_observation("synthetic-b",
    ObservationOrigin::Peon, "independent", candidate()).unwrap());
let clone = first.clone();
let third_row = accepted(clone.record_observation("synthetic-a",
    ObservationOrigin::Peon, "same-cache", candidate()).unwrap());
```

`accepted` destructured `RecordOutcome::Accepted(row)`. The witness asserted
`first_row.sequence == watermark`, equal sequence with distinct observation IDs
for the independent write, and a strictly larger sequence for the same-cache
control. Its exact command (from the owned checkout):

```sh
rtk proxy cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd workflow_observations::captured::tests::completion_watermark_independent_open_witness \
  -- --exact --nocapture
```

Observed exit 0, one test passed, zero failed:

```text
qualification: shared owner, independent caches; first=1 watermark=1 independent=1 same-cache-later=2
```

This deliberately constructs two independent opens at the low-level store API;
it is not a reproduction through ordinary workspace adoption or a claim that a
live product session can duplicate a sequence. It demonstrates that the shared
owner identity by itself is insufficient for the new watermark contract.
The temporary test edit was restored before the documentation change; no test
now codifies duplicate sequence issuance as desired behavior.

## Existing controls

The same test binary also ran each unchanged test individually with the exact
name substituted for `FILTER` in this command:

```sh
rtk proxy cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd "$FILTER" -- --exact
```

Every invocation passed one test, zero failures.

- `workflow_observations::captured::tests::shared_owner_preserves_sequence_duplicate_conflict_and_reopen`
  — clones and captured writes share sequence ordering; duplicate identity and
  conflict handling survive normal reopen after dropping the original owners.
- `workflow_observations::tests::sequence_numbers_skip_over_a_deliberate_counter_gap`
  — reserved counter gap need not represent an accepted observation.
- `workflow_observations::tests::malformed_counter_file_degrades_store_and_rejects_writes`
  — malformed counter fails closed for writes.
- `session_application::sql_writes::observation_opening::tests::checked_workspace_open_revokes_independent_legacy_instances_and_never_adopts_state`
  — checked SQL opening rejects legacy reads/writes and does not adopt live
  workspace state. It is not proof of an independently reusable follow-up read.

This is focused qualification evidence, not a full repository test run or
physical Windows qualification.

## Decision and remaining gate

Keep follow-up unavailable and do not add a completion receipt, count/window
projection, background scan, API, retention or inference. The approved
256-issued-slot / 128-memory-receipt pilot remains conditional on an observation
continuity proof. Neither an exact timestamp, the maximum retained sequence,
root key, process-local store-instance ID alone, nor the existing checked SQL
opening establishes that proof. Missing/failed append slots cannot establish
zero matching reports, and even a fully retained accepted-report window would
not establish absence of underlying friction.

Next bounded prerequisite is a reviewed sequence-domain continuity design and
synthetic application-level interleaving qualification:

- Establish one authoritative counter/accepted-record snapshot per qualified
  physical owner lifetime, including independent opens, captured-writer
  admission and close/replacement. Prove old writers cannot publish a stale
  sequence after a new authority has been admitted; preserve current runtime,
  lease, deletion and SQL-origin fences. Do not assume the low-level witness
  is reachable through the product.
- Select an ordering operation after first successful authorized completion and
  its metadata event; demonstrate no new blocking under app/terminal guards,
  rollback ambiguity or retry mutation. No watermark on failed/unknown capture.
- Prove coherent bounded counter and report snapshot with source eligibility,
  physical identity and retention/deletion currentness. An unavailable owner
  profile stays unavailable. Do not open or activate SQL ownership for a
  feedback read or weaken existing read budgets.
- Only then review the memory receipt and renderer projection implementation
  against the approved positive/partial/incomplete/unknown rules. A durable
  cross-restart epoch needs a separate compatibility and recovery contract.

No production behavior, authority, schema, or spec semantics changed in this
qualification packet. Keep #2763 open.
