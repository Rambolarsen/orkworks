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

## Application-adoption follow-up — 2026-12-03

Pinned base `da3ec133f115f44be7f4485a5c339e0bd5e199e9`. This follow-up
narrows the reachability claim in the independent-open control. It uses only
synthetic test metadata, a temporary fake home and temporary workspace.

### Distinct writer paths and refused mixed fixture

The ordinary JSON application paths
([agent records](https://github.com/Rambolarsen/orkworks/blob/da3ec133f115f44be7f4485a5c339e0bd5e199e9/crates/orkworksd/src/session_application.rs#L2274) and [Peon records](https://github.com/Rambolarsen/orkworks/blob/da3ec133f115f44be7f4485a5c339e0bd5e199e9/crates/orkworksd/src/session_application.rs#L2169),
including the ordinary final scan) select the current workspace observation
store while holding the workspace guard. The independent captured ending
writer belongs to the source-only SQL history composition. The
[ending-persistence selector](https://github.com/Rambolarsen/orkworks/blob/da3ec133f115f44be7f4485a5c339e0bd5e199e9/crates/orkworksd/src/runtime/terminal_runtime/ending_persistence.rs)
explicitly retains JSON for production; the
[final-scan code](https://github.com/Rambolarsen/orkworks/blob/da3ec133f115f44be7f4485a5c339e0bd5e199e9/crates/orkworksd/src/runtime/terminal_runtime/final_scan.rs)
contains the separately gated SQL composition. Therefore the raw independent
open witness is not sufficient evidence of a production legacy writer race.

A temporary variant of the existing SQL ending-evidence fixture first attempted
a real ordinary same-root reopen with a captured writer paused after admission.
The setup performed a real ordinary open and then initialized its private SQL
fixture. The second ordinary open returned
`Internal("failed to open workflow observation store")`; the witness exited
101 before a new owner or a current observation write. Temporary diff SHA-256
`a3198b9edf2b1c6a926629a948900c340ad2e4464b591a914b2f7f61e3d22340`.

The source's [legacy preflight](https://github.com/Rambolarsen/orkworks/blob/da3ec133f115f44be7f4485a5c339e0bd5e199e9/crates/orkworksd/src/workflow_observations/operation/preflight.rs#L106)
explicitly refuses roots containing `format.json` or `session-store`, consistent
with the mixed fixture's initialized private SQL store. The captured output
has only the outer error, not a traced underlying preflight reason. No marker
was removed or ownership guard weakened to force the interleaving. This arm
cannot establish same-root ordinary adoption reachability for a SQL-origin
capture. Its temporary edits were restored before the next witness.

### Real ordinary JSON adoption control

A separate temporary test exercised the actual `SessionApplication::open_workspace`
and `record_agent_workflow_observation` operations using the ordinary JSON
workspace. The existing test helper wrote one synthetic session record. The
fixture took these steps:

1. Open the actual application workspace in the fake home; capture its
   metadata root path and store instance. Record one agent observation via the
   application boundary.
2. Temporarily invoke the existing test-only `after_harness_snapshot` callback
   a second time immediately after `drop(preparing_workspace)` in
   `open_workspace_inner`, before final adoption. The first invocation does
   nothing; the second calls the real application observation writer. This
   placement deliberately exercises an accepted observation after the preflight
   snapshot while the workspace guard is released, without changing the
   production path or adding a raw independent writer.
3. Reopen the same canonical workspace using the real application method and
   record another agent observation through that method after final adoption.
   Assert metadata root path unchanged, instance changed, retained sequence
   list exactly `[1, 2, 3]`, and exact retained IDs in that order.

The temporary binary diff SHA-256 was
`f98409319cee24a68ca672bac98675135a0b0b6d9528e2c076103c44cf2be794`.
The exact command was:

```sh
rtk proxy cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd session_application::tests::completion_watermark_json_adoption_witness \
  -- --exact --nocapture
```

Exit 0, one test passed:

```text
qualification: real JSON same-root reopen; before=1 after-preflight=2 after-adoption=3 retained=[1, 2, 3] new-instance=true
```

The test verifies that final adoption's fresh open includes that accepted
preflight-gap record, and the application's next record advances the sequence.
It is a positive selected interleaving, not proof of every application writer,
physical replacement, counter recovery, or an atomic completion fence. An
old-instance receipt must still become unavailable across the reopen. The
added test-only hook and test were restored; no source/test behavior changed.

### Adjacent controls

The same compiled test binary ran these unchanged exact tests individually;
each passed one test with zero failures:

- `session_application::tests::pty_delivery_same_workspace_reopen_preserves_finalization`
- `runtime::peon_runtime::sql_ending_evidence_tests::evidence_original_owner_replacements_cannot_capture_or_publish`
- `runtime::peon_runtime::sql_ending_evidence_tests::evidence_admitted_old_owner_returns_detached_without_scheduling_replacement`
- `runtime::peon_runtime::sql_ending_evidence_tests::evidence_composition_cannot_adopt_store_replaced_since_original_capture`

The existing detached-capture test admits an old writer, changes runtime
control identity during its held file operation, then lets the operation settle;
it demonstrates detached accepted evidence without scheduling replacement
analysis, not same-root production adoption or sequence reuse. Keep that
behavior distinct from the ordinary JSON application path.

### Qualification disposition

No application-level duplicate sequence was reproduced. Ordinary JSON
same-root reopen in the selected preflight-gap interleaving passed, and the
mixed SQL arm is refused. Restrict any next proposed pilot to a qualified
ordinary JSON owner lifetime; do not expand to source-only SQL or permit an
old-instance receipt to survive reopen. The remaining physical-root/counter
continuity proof, exact first-success completion ordering and coherent bounded
source/access projection are still prerequisites. If a new authority or
storage/lock-order design is needed, obtain scoped review before dependent
implementation. No live feedback state is enabled by this evidence.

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

## Windows-first native file compatibility - 2026-12-04

The owner approved first qualifying a single ordinary JSON owner lifetime on
Windows x64/local NTFS in [#2763](https://github.com/Rambolarsen/orkworks/issues/2763#issuecomment-7404520255).
Source pinned to `bd8044ff46f686787a59c4b33c07035a6a4de507`. No live
workspace, production observation records, or provider access were used.

### Existing native seams

The crate already exposes the image storage native primitives as
`windows_fs`. Taskmaster's
[Windows rollup journal](https://github.com/Rambolarsen/orkworks/blob/bd8044ff46f686787a59c4b33c07035a6a4de507/crates/orkworksd/src/taskmaster/store/rollup_windows.rs)
uses inherited-ACL child opens and handle-relative publication, including
replace-existing mode. The ordinary observation writer still uses its
path-based counter and segment operations; in particular the existing-file
replacement calls the harness atomic replacement primitive (Windows
`ReplaceFileW`). A shared native primitive is not itself a shared ownership,
durability, or access contract.

The earlier Windows baseline at `06e16f70` ran 19 successful image storage
tests (one subprocess helper ignored) and nine workspace runtime tests,
including directory identity and lease exclusivity. Those controls do not
establish ordinary observation publication compatibility.

### Native compatibility witness

Two temporary unit tests in the existing native module used only synthetic
temporary-directory files. They checked ordinary inherited-file creation and
read, append with explicit successful flush, staged counter and segment
replacement, removal, and preservation of original and staged bytes when
replacement was refused. Both passed. A third temporary compatibility check
compared the existing Windows replacement primitive and handle-relative
replacement on synthetic files with a protected owner-only ACL. The existing
primitive preserved the tested ACL; the candidate did not pass the existing
ACL verification. This is a file-publication compatibility failure, not
evidence of a live observation-store incident.

The combined command, after adding the compatibility check, was:

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd \
  windows_fs::observation_file_qualification:: -- --nocapture
```

Observed: 2 passed, 1 failed, 0 ignored, exit 101. The first isolated
two-test run exited 0. Both runs used the same Windows host and temporary
synthetic files. The temporary fixture source SHA-256 was
`08015a45dbdf8f97e9646d4b612b5f9fc715896d755d1a7a7102a7a009de2ee6`;
the source was restored, so the temporary failed test is not retained and
the product build is unchanged. The successful flush and content checks are
not a power-loss/durability guarantee.

### Disposition

Do not replace the ordinary observation writer's existing publication
primitive with the candidate native rename. The current Windows candidate
is not qualified for an observation continuity receipt; preserve existing
storage, ACL, ownership and completion semantics. The next design must
retain the existing replacement guarantees, provide exact physical
ownership and compatible file effects, and pass native qualification before
dependent integration. A separate Unix-first qualification remains an
alternative. Neither introduces permission to activate SQL origins or
changes the approved 128-receipt / 256-issued-slot bounds. No completion
receipt, new projection, or feedback feature has been enabled.

## Windows pinned-namespace compatibility control - 2026-12-04

Following the failed publication-compatibility arm, the next Windows control
retains the actual existing observation-store file operations. At
`c0d768ca3dee8f68e4962a4c6e5b20e33a87b146`, the Windows x64 test
`workflow_observations::tests::windows_pinned_namespace_preserves_legacy_observation_file_effects`
acquires a real lease in a synthetic temporary metadata root, opens the
ordinary store, and holds the existing lease-bound metadata-root pins and
native observation-directory anchor throughout the fixture.

Direct and captured writers accepted sequence slots 1-4. A trim retained
the exact first and latest observation identities (1 and 4), deletion
removed the segment without changing the issued counter, and the next
accepted report advanced both the durable and in-memory counter to 5.
This ran the legacy counter replacement, segment append/rewrite, and
deletion paths unchanged. The test passed on the Windows host (one passed,
zero failed); it is retained as a compatibility control, not a new
production ownership grant.

The control supports preserving the existing publication primitive rather
than substituting the incompatible candidate. It does **not** establish
lifetime qualification: directory pins were held by the test, not the
application; independently opened caches can still coexist; physical
identity, compatible leaf operations and invalidation at all mutation,
adoption and read boundaries remain unqualified. A receipt or feedback
projection must remain unavailable until the owner-lifetime architecture
is reviewed and its interleaving and privacy/coverage tests pass.

## Approved restricted architecture and macOS baseline — 2026-12-04

The project owner approved the
[restricted Linux/macOS ordinary JSON continuity proposal](https://github.com/Rambolarsen/orkworks/issues/2763#issuecomment-7403663668).
The architecture is now recorded in [ADR 0130](../adr/0130-ordinary-observation-continuity.md),
the [Taskmaster spec](../../specs/taskmaster.md#conditional-post-completion-follow-up-pilot-2763),
and the [reviewed implementation plan](../superpowers/plans/2026-12-04-ordinary-observation-continuity.md).
The approval gate for that architecture is satisfied; the storage implementation
and its qualification gates are not. The receipt expiry decision is still separate.

Reviewed and tested `06e16f705c0c1084140409a13c84b70772075d82` on
macOS arm64 27.2.1 (build 26B131). This is current main at the start of this
task; there are four intervening commits after #2890 and no intervening
observation-store or session-application source changes. The Rust binary is
unchanged source. Tests used synthetic temporary stores only. By integration
base `92b65564`, #2907 and #2913 had added the independent Windows controls
above and a Windows-only test; no Linux/macOS runtime source changed. This
Unix qualification work neither extends nor replaces that Windows profile.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd workflow_observations::
```

Exit 0: **130 passed, 0 failed**. Includes cloned/captured ordering,
intentional sequence gaps, reopen/corruption, retention, durable unlink against
retired physical directories, independent legacy admissions, and source-only
SQL refusal and checked descriptor reader/writer controls. SQL tests are
compatibility controls, not qualification or activation of SQL feedback.

The following filters were run individually with the same cargo command
substituting the filter for `workflow_observations::` (exit 0 each):

| Filter | Passed |
|---|---:|
| `evaluation_close_workspace_reload_preserves_observation_recorded_during_cutoff` | 1 |
| `evaluation_close_workspace_lease_reference_must_survive_adoption_revalidation` | 1 |
| `checked_workspace_open_revokes_independent_legacy_instances_and_never_adopts_state` | 1 |
| `evidence_original_owner_replacements_cannot_capture_or_publish` | 1 |
| `evidence_admitted_old_owner_returns_detached_without_scheduling_replacement` | 1 |
| `evidence_composition_cannot_adopt_store_replaced_since_original_capture` | 1 |
| `complete_recommendation` | 2 |

The first test is a permanent application-level ordinary reopen control: a
report accepted during the evaluation cutoff survives adoption, the duplicate
retry retains its identity, and the next accepted report advances sequence.
The other tests preserve lease currentness, detached evidence and completion
failure behavior. They do not certify the new lifetime authority.

### Native operation compatibility control

A separate Python 3 temporary-directory fixture used the actual macOS
filesystem and descriptor-relative operations, not an OrkWorks store or
mock. It retained metadata root, child directory and exact locked
`.sidecar.lock` descriptors (`os.open` with `O_DIRECTORY | O_NOFOLLOW` for
directories; `fcntl.flock(LOCK_EX | LOCK_NB)` for the lease). Identity
comparison used `os.fstat(fd)` versus `os.stat(name, dir_fd=parent,
follow_symlinks=False)` and the device/inode pair. Created each temporary
counter with `O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW`, mode 0600, wrote and
fsynced it, then used `os.replace(temp, "sequence", src_dir_fd=directory,
dst_dir_fd=directory)` and `os.fsync(directory)`.

Exit 0, four assertions/groups passed:

1. Replacing counter bytes `1` with `2` changes the retained old counter
   inode but leaves the pinned directory identity unchanged.
2. Rename the observation child aside, create a replacement child with
   sentinel counter bytes, and perform the same descriptor-relative replace
   to `3`. Only the original directory changes; the replacement sentinel
   survives. Checking the current child against the pinned descriptor
   detects the change.
3. Rename the metadata root aside and create a replacement root and lock.
   The original root's lock still validates against the held lease, while
   comparing the original root descriptor with the current root path fails.
   Thus a checked lease alone does not establish current canonical root.
4. Rename the original lock entry and create a different entry inside the
   original root. Comparing the held lease to the new entry fails.

This verifies necessary physical operation semantics for the local macOS
fixture. It does not prove crash/power-loss persistence, every filesystem,
actual Rust ordinary-file effect routing, or Linux behavior. No live records,
test source, or runtime behavior were changed.

### Qualification matrix disposition

| Required arm | Baseline / disposition |
|---|---|
| Independent opens and clone ordering | Existing shared-clone ordering passes; the documented independent-cache gap remains. New generation admission and retirement not implemented/tested. |
| App reopen, admitted and delayed old writers; failed preflight | Ordinary cutoff case passes; old-owner detachment controls pass for source-only SQL. New ordinary owner replacement, delayed admission, preflight and failure-after-retirement tests pending. |
| Physical root/child/lease replacement while operation is held | macOS descriptor/lock primitive fixture and existing durable deletion/SQL controls pass. Ordinary anchored append/counter/repair/trim effects pending. |
| Missing/malformed/regressed counter, uncertain persistence | Existing malformed counter degradation and recovery/gap controls pass; permanent feedback invalidation and fault-injection matrix pending. |
| Intentional counter replacement/gap/trim/deletion | Native replace and existing retention tests pass; coherent lifetime H and bounded accepted-slot projection pending. |
| Source-only SQL refusal / unsupported platform | Existing SQL refusal controls pass on macOS; no Windows activation or qualification. Linux execution of the new storage implementation remains required. |
| Completion and publication | Existing two completion controls pass. First-success ordered post-event capture, privacy/access, and publication remain a separate reviewed step. |

Disposition: **baseline passed; new ordinary continuity domain remains
unqualified and unavailable**. The next runtime change must implement and
test the reviewed plan rather than rely on these controls as proof. No
receipts, API, expiry policy, history read, retention or completion changes.
Keep #2763 open.

## Source-only ordinary Linux/macOS file adapter - 2026-12-04

The next implementation slice follows ADR 0130 and the merged generation
reservation prerequisite (#2921), at base
`6ec86bcaac12e27f59fcd596721a85043f92928f`. The internal
`workflow_observations/ordinary_io.rs` adapter is compiled only on
Linux/macOS, with no production caller. It retains the original metadata
and observation directory descriptors and exact lease, checks the current
root and child identities, and returns separate physical identities for
future registry admission. Ordinary file effects use the original
descriptor, not a path resolved after admission. No existing legacy or
SQL write/read path is redirected to this adapter.

The ten synthetic controls cover bounded read, ordinary byte-preserving
append/replacement, segment recovery truncation and deletion, unsupported
inputs, exact lease/root/child currentness, and a held original-directory
publication versus replacement, refusal of a changed staged target, and
pre-open classification of ordinary single-link entries and refusal of an
expected deletion when the current entry changed, basic POSIX mode preservation,
and the complete component-name length limit.
The source-only primitives classify regular single-link entries before opening existing
operands and recheck the descriptor identity/type, preserve the
ordinary new-file creation mode/umask, preserve existing basic POSIX mode and
owner/group on replacement (or refuse), use exclusive same-directory staging,
explicit file/directory sync, and return errors on detected uncertainty.
An error after a publication is not a rollback claim. Deletion retains the expected handle, revalidates immediately before
unlink and requires its post-removal unlinked state. This is not an
atomic POSIX inode comparison; the future exclusive managed domain is
still required. Basic POSIX mode checks do not certify extended ACLs or other
metadata; the future domain must qualify the supported profile. The future domain
must invalidate continuity on uncertainty and provide its own exclusive
admission and inner synchronization; the adapter alone is not a grant.

Linux x86_64 WSL ran the tests on actual temporary Linux directories with
an isolated Rust stable 1.100.1 toolchain and OpenSSL development inputs.
RED: the new test module failed compilation because the adapter was
missing (E0432). GREEN: first three native tests passed, followed by the
full observation group including all six controls: 139 passed, zero
failed. Independent review requested pre-open classification; the new
regression first failed with E0425 (missing classification helper), then
the final observation group passed 140 tests, including all seven adapter
controls. A hosted review then requested retaining the expected deletion
handle; the new expected-deletion test failed with E0425 before the helper
and the final group passed 141 tests including eight adapter controls.
Another hosted review requested basic permission preservation and physical
component length checking. Both tests failed against the prior code (mode
changed and wrong over-limit error), then the final Linux observation group
passed 143 tests including ten adapter controls. Rust formatting passed.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd workflow_observations::
```

The complete local Rust build succeeded. The broad WSL Rust test workflow
had 4,002 passed, three failed and 27 ignored in the bulk unit run; the
failures were the Git repository-root fixture (the Windows worktree
pointer is not a native WSL Git worktree) and two fixtures requiring
uninstalled desktop dependencies (fs-ext and xterm). They are not
adapter-test failures. The full repository verifier stopped at those
missing desktop dependencies. No full-green local claim is made.

The existing hosted macOS arm64 proof job now explicitly discovers and
runs the ten adapter controls; actual macOS results must be recorded
before treating this adapter as tested on that host.

This is partial implementation evidence, not qualification of the new
owner lifetime. Native macOS execution of this adapter, bounded directory
inventory/reconstruction, physical owner registry, attached domain
admission/retirement, strict counter and cache qualification/invalidation,
application adoption and coherent snapshot interleavings remain gates.
No Windows qualification, SQL activation, completion behavior, new wire
or storage format, API, receipt, access, retention or inference changed.
Keep #2763 open.

## Weak physical registry and checked generation reservation — 2026-12-04

Following #2921 (generation token) and #2926 (native ordinary I/O adapter),
this slice binds the source-only generation reservation to the **same** weak
owner registry used by existing legacy and checked SQL admission. Initial
source base `b667d7c9`; macOS arm64 27.2.1 (26B131), Rust 1.96.0.
Only synthetic temporary directories and leases were used.

The registry now indexes canonical path plus independent physical root and
observation-child identities on Linux/macOS. Both physical keys are backed
by retained directory descriptors; registry entries are weak. Native
probes occur before the registry mutex, opening the child relative to the
retained no-follow root. Distinct live path/root/child owner claims refuse
rather than merge. Ordinary open registers before preflight and refreshes
after mkdir, before parsing or repair, with the original legacy permit
still held. The final cleanup anchor or canonical alias recheck must agree
with the enrolled pair. This does not redirect the existing tolerant
ordinary file effects to the new adapter or certify a legacy cache.

A traversable but unreadable root retains ordinary compatibility without
physical proof. Permission-only probe failure, missing final pin, or
failed final anchor recheck produces a lifetime-retained unresolved
registration; any live unresolved registration and checked authority
exclude each other, symmetrically and atomically under the registry
mutex. Existing checked SQL candidate and settled owner retain their
original claims and checked fence; no SQL selection or admission grant
was added. A canonical alias that fails the original no-follow cleanup
anchor may still prove the same physical pair through the canonical root;
that does not grant the original cleanup operation.

The source-only bound reservation validates the original adapter root,
directory and exact lease before and after checked registration and an
exclusive generation reservation. Each admitted operation retains the
original registration and adapter/lease through settlement. Idle retirement
and same-binding replacement use the existing generation token; busy
retirement does not revoke the current token or wait. A changed binding does
not silently replace the generation. All ordinary data-path effects and
completion behavior remain unchanged; Windows retains path-only admission.

### Synthetic evidence

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd workflow_observations::
```

Final focused macOS exit 0: **152 passed, zero failed** (nine new registry
controls, including the existing-source permission subprocess and weak
uncertainty fence unit control). Red/green sequence:

- Missing bound registry seam: compile failure E0433; first five native
  registry tests then passed; full group 148 passed.
- Real traversal-only root: new ordinary open initially refused with
  PermissionDenied; after retaining unresolved registration it succeeded
  without qualifying checked authority. The added renamed-root checked SQL
  uncertainty arm initially failed, then passed with the retained checked
  fence. Full group 150 passed. The local Mac actually exercised the mode
  restriction; a superuser host cannot establish that specific permission
  refusal, while the isolated weak-fence control remains deterministic.
- Missing final physical pair and failed final anchor recheck: E0599 for
  missing lifecycle seams; controls passed after enrollment persisted
  uncertainty and allowed checked admission only after the last registration
  dropped. Final group 152 passed, including existing native adapter,
  retention, recovery, clone/independent store and source-only SQL controls.

The native registry controls also cover a legacy operation held across a
root rename, checked reservation against the active legacy owner, observed
root-only alias (no mkdir on refusal), a moved child under a different
root/lease, conflicting existing physical owners, competing reservations,
original permits retained after the domain handle drops, idle retirement
and stale-generation rejection, and settled checked SQL ownership across a
rename. The installation-wide unresolved/checked controls run in isolated
test-binary subprocesses so unrelated parallel SQL fixtures do not alter their
outcomes. No live observation records or provider state were read.

An earlier iteration with the first five registry controls passed the full
repository verifier: bulk Rust 4,039 passed plus one isolated control,
27 ignored; integration suites, OpenCode reporters, 2,073 Desktop tests
(5 skipped), native ABI/type/build and docs checks/build passed. Subsequent
permission/missing-pin and anchor-recheck changes require the final exact
code verification; this earlier run is not claimed as that proof.

Disposition: the physical registry and bound admission seam are implemented,
but the ordinary exclusive sequence/cache lifetime is **not qualified**.
Still required: bounded ordinary inventory and strict counter/cache starting
and permanent invalidation proof, integration of all ordinary file effects
with that same admitted cache, application adoption/retirement (including
changed physical binding), and coherent bounded snapshot. Linux execution,
first-success completion ordering, expiry, privacy/access and publication
remain gates. No receipt, new API/read grant, feedback projection, storage
format or retention change, Windows qualification, SQL activation or
effectiveness claims. Keep #2763 open.

## Source-only bounded ordinary inventory — 2026-12-04

Independent native inventory prerequisite following the merged #2926 adapter.
Source base `63b896bb`; #2936 physical registry remains a separate unmerged
review-gated PR. This slice neither contains that registry diff nor selects
the adapter in production. Synthetic temporary Linux/macOS profile only;
actual local evidence here is macOS arm64 27.2.1 (26B131), Rust 1.96.0.

The source-only adapter now copies a bounded raw ordinary inventory from
the retained observation-directory descriptor. A fresh descriptor-relative
directory stream enumerates names, validates supported sequence/session
entries and singly linked regular leaves, captures metadata stamps, and
checks the original directory before and after enumeration. File reads
require the captured leaf stamp, copy no more than its exact bounded size,
then recheck it; the full manifest is rechecked after copying, and the
original root/child/lease binding is validated again before any result is
returned. No partial result, repair, file mutation or pathname fallback.
A missing counter remains absent, an empty counter remains present/empty:
neither establishes zero. Unknown names (including leftover temporary
entries), unsupported operands, duplicate names, detected changes and
errors refuse the inventory rather than silently omit an entry.

The conservative default caps are 4,097 directory entries, 4,096 segments,
64 MiB total copied payload (including sequence bytes), the existing 2 MiB
ordinary segment cap, and a 64-byte raw counter cap. These match the checked
reader's entry/aggregate envelope with a small explicit raw counter bound;
larger/unsupported historical stores remain ordinary-compatible but cannot
establish this proof. A supplied deadline is capped at two seconds.
Inventory byte copying checks before and after each at-most 8 KiB read,
including interrupted reads. Synchronous filesystem calls can stall;
this is cooperative work/deadline enforcement and a successful-result
cutoff, not a hard real-time bound. Requested byte allocations and manifest
counts are bounded; this is not an exact native heap or latency certificate.
Existing single-entry source reads retain their original read-to-end
behavior.

### Synthetic evidence

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd workflow_observations::
```

Final local focused result: **151 passed, 0 failed**, including eight
new inventory controls. RED E0432/E0599 for the missing inventory interface;
first six inventory tests passed. Expanded default-budget/operand
controls found that the actual APFS host refused creating a non-UTF-8 byte
name (EILSEQ); the fixture now only exercises native invalid-name
refusal when creation is supported, and a separate parser test rejects
the invalid byte name on every supported host. Independent read-only
source review identified the per-copy deadline gap. The new deterministic
mid-copy/interrupted-read regression failed E0422 before the checked
reader existed, then passed with cooperative per-chunk checks. The exact
source re-review found the required item resolved and no new Critical or
Required issues; it did not independently execute tests or satisfy the
native PR review gate.

Controls cover:
- explicit missing and present-empty counter; raw bytes and deterministic
  segment order without a write, repeated scans on fresh streams;
- independent exact/over entry, segment, aggregate and per-file caps,
  actual oversized ordinary segment and counter refusal;
- unknown/invalid names, symlinks, hardlinks, directory and FIFO operands;
- leaf change between enumeration and copy and after copy, legitimate
  atomic counter replacement invalidating the old inventory without losing
  the physical directory binding, and namespace/binding replacement;
- expired capture/read/verification and deterministic expiration during
  successful or interrupted byte reads.

Disposition: native bounded copying is a prerequisite only. It is not an
atomic snapshot against arbitrary external editors; the future exclusive
managed generation and inner synchronization must surround the operation.
Strict ordinary JSON record/line decoding, exact identity/sequence
uniqueness including tombstones, trustworthy starting counter and sticky
invalidation, application adoption/retirement, coherent bounded window
snapshot and the full Linux/macOS continuity matrix remain gates. No new
data-access route, raw evidence exposed to renderer, receipt, inference,
SQL activation, Windows qualification, format/retention or completion
behavior. Keep #2763 open.

## Source-only strict ordinary reconstruction - 2026-12-04

Independent prerequisite from merged base
`6610d1458aea3fb58fb03b7fea78b1feafdaae62` under ADR 0130:
`workflow_observations/ordinary_reconstruction.rs` reconstructs a candidate
counter, sorted per-session ordinary cache and live retry map from borrowed
complete inventory bytes. It has no file effects, admission, cache publication
or production caller. It does not qualify inventory completeness, exclusive
creation, physical identity, counter currentness or the lifetime itself.

Strict decoding refuses a missing, empty, zero, noncanonical, overflowed or
exhausted counter, a retained slot above the counter, duplicate segment/slot/ID
(including tombstone identity), conflicting live retry keys, unsupported
record tags or fields, duplicate JSON fields, invalid record identities,
times, sources, fingerprints and payload hashes, and incomplete or malformed
lines. A gap or a counter above the retained maximum is not itself an error.
The existing 15-minute retry test is reused, including legitimate expired
key reuse. Legacy missing `problemArea` remains supported; exact capped
trailing-space areas produced by normalize-then-truncate are accepted by
proving a writer preimage, without changing the retained value or its
identity. Other representations whose canonical origin cannot be established
conservatively refuse qualification; this does not change ordinary recovery.
The decoder cannot establish zero: separate exclusive empty-store
initialization proof remains required.

The candidate is all-or-nothing under a 4,096-segment, 64 MiB total byte
(including counter), 65,536-line, 64 KiB line (excluding terminator), 64-byte
counter and existing 2 MiB/1,000-observation/1,024-tombstone per-segment
envelope. A monotonic caller deadline, capped at two seconds, is checked
between segments, before and after bounded record decode and after sorting.
This is a cooperative work cap, not a hard real-time guarantee. No partial
state is returned on failure; ordinary tolerant parse/recovery remains
unchanged.

Local macOS arm64, Rust 1.96.0, isolated synthetic fixtures only. Initial RED
failed compilation for the absent reconstruction API (E0422/E0425); GREEN
passed all seven initial contract tests. Independent source review identified
the normalize-then-truncate boundary, and a real temporary-store ordinary
writer fixture failed with InvalidData before the correction. The reviewer
rechecked the revised source and found no remaining required changes.

Final focused command, exit 0: 151 passed, zero failed (including all eight
reconstruction controls and unchanged observation, retention and SQL controls).

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd workflow_observations::
```

Exact tested module SHA-256:
`d055260a87c6726820f224e723593badf2f074fef2910508e43166f0ad576685`;
test module SHA-256:
`133070accc8a875db77bbbf97e280eecc5056a679f3e0f14f4ee871f6815e523`.
Linux execution of this new fixture matrix, native admission/inventory
integration, uncertainty invalidation, retirement/adoption, and coherent
snapshot/publication checks remain qualification gates. No Windows
qualification, new history or wire format, SQL activation, completion
change, receipt or expiry implementation, or effectiveness inference.
The pilot remains inactive; keep #2763 open.

Full local `bash scripts/verify-repo.sh` exited 0: formatting and Rust build;
4,064 bulk Rust tests passed, zero failed, 27 ignored, plus one separately
run unit test and all integration arms; reporter, desktop type/native ABI,
2,073 desktop tests passed (five skipped), desktop build, 2,798 docs checks
passed, docs build, diff, documentation and worktree checks. Documentation
currency warned about public claims; no user-facing behavior or installer
changed, so no public page adjustment is warranted. Worktree warnings
concerned other tasks, which were not modified.

Reconciliation on December 5: the unchanged decoder and tests also ran on
hosted Linux in [PR #2971's original Rust job](https://github.com/Rambolarsen/orkworks/actions/runs/47421671277/job/145351629610):
all eight reconstruction tests passed; 4,040 bulk tests passed, zero failed
(27 ignored). The original head was
`ccf2bd7e3ad9b4fbacaa5fe21356fd2a79ff84ef`.
Reconciled with merged main `0a1fc1b80913b2637cf47fb59429c15de019d17b`
after #2936 (physical registry), #2958 (bounded inventory) and #2974 (bounded
window selector); retained the entire current evidence document and exact
reconstruction append. The two decoder/test source SHA-256 values above
and the parent module-registration edit bytes remain identical. Local
macOS arm64 focused command above exited 0: 176 passed, zero failed,
including all the staged prerequisites. This is a combined source/test
control, not integrated domain admission or runtime continuity proof.

Reconciled full local verifier exited 0 after rebuilding the existing
host-Node fs-ext ABI as directed by its prerequisite check. Rust formatting,
Ollama route policy dependency graph, build, 4,097 bulk Rust tests passed
(zero failed, 30 ignored) plus isolated and integration controls; reporter,
desktop type/native ABI, 2,079 desktop tests passed (five skipped), desktop
build, 2,798 docs checks and docs site build, diff and currency checks all
passed. Documentation currency warnings cover already merged main changes
and the staged source-only decoder, which changes no user-facing behavior,
release input or architecture decision; no additional public/README claim
change is warranted. Worktree warnings concern other tasks. No production
caller was added and the restricted pilot remains unavailable.

## Source-only integrated existing-store starting proof - 2026-12-05

[Task claim](https://github.com/Rambolarsen/orkworks/issues/2763#issuecomment-7436501413)
on merged base `0ebbea28f7cef472e727f99ad2d1126804385648`. The new
Linux/macOS `workflow_observations/operation/starting.rs` seam reserves
the exact physically bound owner and starts pending. It checks the existing
`format.json` and `session-store` refusal markers relative to the retained
root without following or opening marker contents; marker absence is not a
SQL grant. Under original admission and one inner guard, it attempts strict
reconstruction once. The candidate uses the existing `StoreInner` cache and
issued counter; no second cache or raw inventory is published.

The native inventory's original manifest now remains retained throughout
bounded pure decoding. Original leaf stamps, directory stamp and exact physical
root/child/lease binding are verified after decoding, followed by a bounded
checked read of the canonical counter and SQL-marker/currentness checks
before making the cache available. A missing or zero initial counter remains
unproved; no inferred maximum or exclusive-new-store creation is implemented.
A counter inode alone is not continuity: an exact same-value replacement is
allowed, but a detected missing, changed, malformed or exhausted value,
physical/lease/SQL-marker uncertainty or expired proof permanently makes this
generation unavailable. The single cooperative two-second budget covers
inventory, decode and the final checks; fixed syscalls are not a hard real-time
guarantee. Unsupported arbitrary external edits restored between checks
remain outside the profile.

A busy retirement leaves the original proof intact; successful retirement
closes admission before clearing it. Admission precedes inner acquisition,
inner release precedes permit release, and no registry/state mutex spans
file effects or the inner guard. This read-only seam is not an adoption
grant: legacy paths still use the existing ordinary tolerant recovery,
retention, writes, deletion and completion semantics. No production caller,
new history read, receipt, expiry, SQL activation or Windows qualification.

Synthetic macOS arm64 RED failed compilation for absent starting types
(E0425/E0433). Ten initial controls passed. Independent review then found a
decode-to-publication manifest lifetime gap; a new same-counter segment
change control failed against the original implementation. The corrected
manifest remains live through decoding and verifies before candidate return.
The reviewer rechecked the revised code and found no remaining required
changes. No native review gate is claimed by this independent review.

Final focused command, exit 0: 188 passed, zero failed (all twelve new
starting-proof controls). The fixture matrix covers an actual ordinary
writer cache, legitimate counter gaps, exclusive old-writer/SQL refusal,
single concurrent publication, invalid startup and later counters,
SQL-marker appearance, root/child/lease replacement with restoration,
retirement Busy/idle, deadline, and counter/segment/namespace change
between decoding and publication. All changes are synthetic temporary
stores and original bytes are never repaired by the starting seam.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd workflow_observations::
```

Exact tested starting module SHA-256:
`b2e029548f34c17f79930c6265f32f25be9d02fb3e3be92cc7b04c69ba01114e`;
test module SHA-256:
`ab5162a014209b96c9041827cb8bcf2b7698a62b84d1375a423c3e9de65ef5cf`.

Full local `bash scripts/verify-repo.sh` exited 0: formatting, dependency
graph and Rust build, 4,109 bulk Rust tests passed (zero failed, 30 ignored),
plus separately run unit and integration controls; reporter, desktop
type/native ABI, 2,079 desktop tests passed (five skipped), desktop build,
2,798 docs checks passed, docs build and diff/currency checks. Doc drift
warned about public claims, but no user-facing behavior or released
installer changed; no public documentation adjustment is warranted.
Worktree warnings concern other tasks, left intact.

Disposition: the source-only existing-store starting proof is implemented.
Linux fixture execution and the applicable current-diff review remain gates.
Exclusive new-store initialization, anchored ordinary mutations and
invalidation on uncertain persistence, application adoption/fallback and
retirement, and coherent owner-bound window/capture/publication remain
unqualified. The pilot stays inactive and #2763 remains open.

## Source-only checked existing counter reservation - 2026-12-05

[Task claim](https://github.com/Rambolarsen/orkworks/issues/2763#issuecomment-7439300572),
merged base `ef19af9321ba69251ab0f64b722277784075567d`. Independent of pending
#3004. The native `ordinary_io/counter.rs` primitive reserves exactly one
additional issued slot using the original directory descriptor. It refuses
a missing, malformed, noncanonical, regressed or unexpected counter and uses
checked arithmetic; zero and advancing into the exhausted u64 maximum remain
outside this existing-store qualification effect. The prior bounded exact
counter bytes and stamp govern replacement. Scratch creation retains the
existing basic mode/owner/group checks, with final physical/deadline checking
after staging and sync and before rename. After rename it always attempts
directory sync and verifies the published stamp. The final checked read uses
that exact stamp (not a new baseline), compares the canonical next value and
the prior basic POSIX mode/owner/group, and rechecks current physical binding.
The two-second deadline is cooperative, including a pre-rename check; fixed
native operations may complete after it, in which case success is refused.

An error may follow durable publication on the original directory. It is
uncertainty, not a promise of rollback, and a future integrated owner must
invalidate continuity under its existing inner guard rather than retry stale
state. No detached path can receive a replacement effect. POSIX stamp checks
are not atomic compare-and-swap against arbitrary external editors; the
approved single managed owner and non-restored detected-change boundary
remain required. This primitive does not grant or retain authority, initialize
zero, mutate a cache or call runtime producers; the existing recovery, ordinary
retention and completion paths are unchanged.

Local macOS arm64 synthetic TDD RED failed for absent reservation method and
test hooks (E0599/E0425); eight initial controls passed. Independent review
found same-inode metadata change after publication, confirmed RED by chmod
regression. The first correction retained the definitive published stamp and
checked currentness immediately before rename; the focused group passed 185.
Review identified a remaining metadata change during settlement before
capturing that stamp, confirmed RED by the staged-permission control. The
final correction compares mode/UID/GID with the exact prior counter as well
as the checked publication stamp and bytes. The independent reviewer
rechecked the final source with no required findings. No native review gate
claimed.

Final focused command, exit 0: 186 passed, zero failed (ten new controls).
The synthetic fixtures verify exact ordinary prior/next bytes, unchanged
other segment bytes, basic POSIX mode and owner/group, missing/noncanonical/
out-of-range and linked-operand refusal, changed target after staging,
physical replacement before and after publication, same-byte replacement
inode, permission changes during and after settlement, and deadline refusal.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd workflow_observations::
```

Exact tested counter module SHA-256:
`716e658ef7b0073ab99519366f647e9d095ec66a414c407082a8a2d8a753096f`;
test module SHA-256:
`9abb492b8de0bb1ccbcc7568ed37448145cf0644f66682fec36bb4b446690c74`.

Local `bash scripts/verify-repo.sh` passed prerequisites, Rust formatting,
Ollama policy graph, Rust build and tests (4,124 bulk passed, zero failed,
31 ignored, plus isolated/integration arms), OpenCode reporter, desktop
type/native ABI, then exited 1 in the unchanged broad desktop suite:
2,087 passed, five skipped, two Electron subprocess timeouts (coding-tools
keyboard and image composer). Both passed a serial isolated retry with
unchanged assertions/timeouts. One broad desktop-stage retry passed 2,086,
five skipped, three different subprocess timeouts (inert improvement,
shared controls palette, WebGL normal/bold/italic glyphs); all three passed
their serial isolated retries. Several timed-out subprocesses logged
completed assertions and app exit. No desktop diff or timeout adjustment;
do not claim a single full-green local verifier. Remaining independent
desktop build and docs checks (2,798 passed)/site build exited 0.

Disposition: native source-only checked existing-counter effect implemented,
not an integrated owner mutation or production continuity grant. Linux
fixture execution, applicable exact-diff review, new-store zero proof,
owner-bound persistence and cache publication/invalidation, application
adoption/retirement and snapshot/capture/publication remain gates. No
receipt, expiry, Windows qualification, SQL activation, or new access.
Keep #2763 open.

## Source-only owner-bound existing-store accepted writes - 2026-12-05

[Task claim](https://github.com/Rambolarsen/orkworks/issues/2763#issuecomment-7444488752),
merged base `4582321f56a489c763994c5a37a35b80ab13964a`, after #3004/#3019.
The source-only starting domain now exercises an accepted-record operation
under its original admission and unique inner guard. Ordinary candidate
validation, fingerprint and payload identity, retry/conflict, rate limits,
sequence-before-row ordering and per-session append/rewrite retention logic
are shared with the existing ordinary writer; only the persistence authority
differs. The bound effect refuses unsupported session components without
mutating or poisoning an otherwise coherent lifetime.

Before cache-dependent retry/rate decisions or sequence reservation, the
original pinned target must be absent if no cached segment exists, or be
strictly decoded and equal to the retained cached observations and tombstones.
The prepared witness retains the original directory, exact target stamp or
absence, and bounded bytes. The time-dependent reconstructed retry map is not
used to replace the authoritative live retry map. Before affecting the row,
the original admitted counter must still equal the checked reserved slot.
Append and replacement retain the prepared operand evidence; the append
uses exclusive creation for an absent segment and verifies the resulting
length, and rewrite uses the existing checked scratch publication. Both
verify exact expected final bytes and definitive stamp, prior basic mode/UID/GID
where present, physical binding, SQL marker absence and cooperative deadline.
After the row effect or cache-dependent no-effect decision, the original
admission rechecks the counter and target witness before releasing the guard.
Any uncertain effect discards the qualified inner state permanently; an issued
gap or already durable row is not a rollback guarantee, and restoring bytes
does not rehabilitate the lifetime. No production writer selects this seam.
The managed-owner assumption and limits on detecting arbitrary external
edits remain as specified by ADR 0130.

Local macOS arm64 synthetic TDD RED failed for absent record method and two
test hooks (E0599/E0425); the initial 19 starting-domain controls passed.
Independent source review required a nonpoisoning actual filesystem
filename-length check and recommended additional pre-effect checks. The
correction uses the pinned directory's component limit and verifies the
reserved counter after retention planning before row persistence, with
cooperative physical/deadline checks before append effects. Independent
re-review found no outstanding required findings. No native review command
claimed.

Final focused command (exit 0), 209 passed, zero failed, including 11 new
synthetic controls. These cover accepted sequence and exact ordinary bytes,
ordinary retry/conflict/validation, legacy admission exclusion, changed
same-counter target on retry, missing previously empty segment, count-bound
rewrite with preserved tombstone retry, rate limit without sequence advance,
unsupported filename without poisoning, original-directory replacement after
reservation, target replacement after preparation, counter change before
row effect, uncertainty after row effect, and concurrent unique issuance.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd workflow_observations::
```

Exact tested owner-bound write module SHA-256:
`685108b1d70c1bc8172c2a1572c344eeb5767a41b4d226f846ca1a4f2f977cb5`;
prepared native segment module:
`84f3c2a7b7369bc610a7b8890ccad188abf6bfaf587647519968c92d2495c3fb`;
starting test module:
`4fd9f8d4ee608f86cdec30bd24a381c53279dcdbd6032001041c1ee91cd01722`.

Full local `bash scripts/verify-repo.sh` exited 0: Rust formatting, policy
graph and build, 4,165 bulk Rust passed (zero failed, 34 ignored), plus
isolated and integration controls; OpenCode reporter 59 passed; desktop
type/native checks, 2,109 desktop tests passed (five skipped); desktop and
docs site builds, docs checks 1 + 2,798 passed, and diff/currency checks.
Doc currency warned about public claims, but the new seam has no production
caller or released user-facing behavior; no user documentation changes
are warranted. Other-worktree warnings were reviewed and left untouched.

Disposition: this is existing-store accepted-write qualification evidence,
not production adoption or all ordinary effects. Linux fixture execution
and applicable current-diff review remain gates. Exclusive zero proof,
anchored trim/deletion/recovery, application adoption/retirement and coherent
owner-bound window/capture/publication remain unqualified. No receipt, expiry,
SQL activation, Windows qualification, format or retention policy change, or
new authority. Keep #2763 open and the pilot inactive.

## Exclusive new-store zero proof - 2026-12-06

[Task claim](https://github.com/Rambolarsen/orkworks/issues/2763#issuecomment-7452742097),
merged base `18a5116b6e3d5b798991814ae0c5236d396b7a05`.
The preceding accepted-write slice [#3035](https://github.com/Rambolarsen/orkworks/pull/3035)
merged after explicit owner authorization of its medium in-session review
substitute. All 20 applicable hosted checks passed; its
[Linux Rust job](https://github.com/Rambolarsen/orkworks/actions/runs/47565461556/job/145816137747)
passed 4,140 bulk tests and all 11 new controls, verified individually in the
actual log (zero failed, 32 ignored). The new slice does not select any
production writer.

A new zero is a positive exclusive-creation proof, never an inference from a
missing counter or empty existing observation directory. Preflight pins the
current canonical metadata root and exact held workspace lease, checks SQL
marker absence and proves the observation child is absent. Enroll the exact
root-only physical registration with the checked/unresolved fence. Refuse
other live physical claims of the same owner, including a previously
observed child that has gone missing, before and again after reserving
the generation; do not nest registry/owner-state locks. The original
admission and root fence govern exclusive descriptor-relative mkdir
(ordinary mode/umask; no adoption on EEXIST), immediate non-following
child pin, and exact same-owner root/child enrollment. SQL and legacy
admission remain excluded throughout initialization. POSIX mkdirat does
not atomically return a child descriptor; the proof applies under managed
exclusion, with observed physical/lease changes refused, not a guarantee
against arbitrary external edits.

Before a counter effect, validate the bound root/child/lease and marker
absence, sync the original root and verify a complete empty inventory.
Exclusively create the existing ordinary `sequence` file (ordinary mode,
umask), check the initial empty stamp and binding before writing canonical
`0`, then sync the file and original observation directory. Carry the exact
definitive post-file-sync stamp (including original identity/mode/UID/GID)
through directory settlement, bounded complete one-counter/no-segments
inventory and final physical/marker/deadline checks. Failure retires the
reservation after releasing its original operation while retaining the
registration/fence, never rolls back or reuses partial storage. A new
empty cache is published only after successful definitive settlement.

The exclusive generation privately retains the exact zero proof. A checked
zero currentness or first reservation must reverify its exact stamp and
empty manifest; the native first effect still compares the exact prior
stamp before reserving slot 1 and uses the existing checked durable
counter replacement. Ordinary existing-store reconstruction and ordinary
native existing-counter reservation still refuse zero; replacement
generations cannot inherit this proof. No 0-to-0 legitimate rewrite.
Repeated requests and first-slot gaps preserve the existing accepted-write
policy/invalidation, not a reset. No persistent epoch or receipt.

Local macOS arm64 TDD RED: missing constructor and test hooks (E0432/E0599).
Initial 11 controls passed. Independent review drove precise initial
metadata and definitive settlement checks, plus the live prior storage
claim regression; the latter failed at the expected refusal assertion on
the pre-fix code. Check prior live claims inside root-only checked enrollment
and again under the reserved domain before mkdir. Independent final
re-review found no required findings. No native review gate claimed.

Final focused command, exit 0: 228 passed, zero failed, including 19 new
exclusive-zero fixture tests. These cover the exclusive empty proof and
first accepted/duplicate slot, rejection of existing/missing-counter
children and zero reopen/replacement, same-byte zero replacement before
publication and first issuance, concurrent initializers and legacy/SQL
exclusion, child appearing before mkdir, root/child/lease replacement,
preexisting/appearing markers, wrong lease/symlink, deadline, extra segment
before publication or first issuance, settlement metadata, prior-live
storage and first-issued gap. All use synthetic temporary stores.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd workflow_observations::
```

Exact tested new-store file SHA-256:
`b77c2410101523520a2dfb222e34b22a39d05a4233f948c616a8d9914c0c51d3`;
counter module:
`c9b5dc8a78f336ad56383b65b0b186ef09de5e7bb59dd403181d5d39633301f6`;
registry module:
`926a03c7dfbaa9b77370118043a25c990261ee215535cd2ba27968340b1b68a2`;
new synthetic controls:
`c56f174f31fce91f070cd9e2a79f1bb95972ab7c186ea0f3369b6b78d02230f5`.

Full local `bash scripts/verify-repo.sh` exited 0: formatting, policy graph,
Rust build, 4,186 bulk Rust tests passed (zero failed, 34 ignored) plus
isolated/integration controls; OpenCode reporter 59 passed; desktop type
and native checks, 2,120 desktop passed (five skipped); desktop and docs
builds, docs 1 + 2,798 passed, diff and currency checks. Public-doc currency
warning reviewed: no production caller or released behavior changed.
Other-worktree warnings left untouched.

Disposition: source-only exclusive-zero qualification evidence; Linux
fixture execution and applicable current-diff review remain gates.
Existing ordinary recovery and all existing disk/wire formats and retention
policy remain unchanged. Anchored maintenance/deletion/recovery, application
adoption/retirement, coherent window/capture/publication, receipts and
expiry remain gated. Windows qualification, SQL activation, new access and
pilot activation remain excluded. Keep #2763 open.

## Source-only owner-bound retention and durable deletion - 2026-12-06

[Task claim](https://github.com/Rambolarsen/orkworks/issues/2763#issuecomment-7453259477),
merged base `bafacc13f7f32f18983b88a15269a3a311914e74`.
The exclusive-zero slice [#3040](https://github.com/Rambolarsen/orkworks/pull/3040)
merged after explicit owner authorization of its medium in-session review
substitute; all 20 applicable hosted checks passed. Its
[Linux Rust job](https://github.com/Rambolarsen/orkworks/actions/runs/47618130678/job/145982907832)
passed 4,163 bulk tests (zero failed, 32 ignored), with all 19 new exclusive
initialization controls individually verified in the actual log.

The source-only bound maintenance seam holds the original domain admission
before locking its unique inner state, across all file effects, settlement,
and final currentness checks. Shared ordinary trim planning and per-session
recomputation/intersection preserve the existing Peon fingerprint/time rule,
the first/latest/protected IDs, live retry tombstones, serialization and
idempotency behavior. The plan is maintenance intent only, not a read grant
or continuity proof; the bound planner checks the issued counter before and
after and cooperatively checks its deadline per session. Applying a plan
bounds its requested IDs to one segment, checks the original current counter,
and strictly compares the prepared target's retained observations/tombstones
and presence to the cache (the same preparation as accepted writes). No-op
decisions also require the exact witness; no stale plan can override current
protection or retention rules. The native rewrite uses the original prepared
stamp and exact verified replacement bytes, with no counter advance.
Legacy production callers retain their existing behavior.

Bound deletion revokes the session's permits before preparation and forgets
its cache, retry entries and diagnostics only after durable settlement.
A valid but physically impossible exact filename is a no-unlink cleanup as
in ordinary durable deletion: reject an unexpected cache entry, revoke and
sync the original child/root and recheck impossibility/currentness. Invalid
identities and oversized trim intents are nonpoisoning input refusals. For
a possible component, verify the exact prepared stamp or known absence,
retain the original root descriptor before attempting the original-directory
unlink, compare original regular-file identity and post-unlink link count,
attempt both original directory and root syncs even if either fails after
possible unlink, and verify final absence without adopting a new operand.
For each mutation or no-op, verify final unchanged issued counter and
updated prepared witness under the guard before returning success. On any
uncertainty discard the qualified inner state; restored files/counter never
rehabilitate it. No counter reuse, rollback guarantee, legacy fallback or
new deletion authority is granted. POSIX effects are qualified under managed
owner exclusion, not against arbitrary external namespace edits.

Local macOS arm64 TDD RED for missing maintenance methods/hooks
(E0425/E0432/E0599); initial 14 controls passed. Independent source review
confirmed ordinary-policy sharing, exact preparation, lock/revocation and
settlement ordering with no required findings. Test-evidence review
strengthened the root-replacement control to verify the actual child/root
sync descriptors' dev/inode and clarified the already-expired plan control.
Final independent re-review clear; no native review gate claimed.

The expanded observation suite passed 247 tests, zero failed, including 19
new controls before the test-evidence clarification. Final exact-source
focused run also passed all 247, including all 19 new controls. The tests
verify byte-identical ordinary trim parity, stale-plan current protection,
tombstone retry and structural gap, deletion revocation/forget and retry as
a new slot, untouched other segment and counter, absent vs present empty
segments and no-op, invalid/impossible component and intent limits,
already-expired planning, leaf/directory/root/counter change before and
after effects, recreated leaf refusal, each injected sync failure with both
attempts and revocation, exact original sync descriptor identities, busy
retirement, concurrent accepted record and trim, and zero no-op maintenance
followed by first issuance. All use synthetic temporary stores.

To accommodate tight local disk space, only the owned task's generated
Rust target was cleaned; final exact-source verification disables debug
symbols and incremental build artifacts (unoptimized/debug assertions and
test selection unchanged). Hosted Linux uses normal repository CI settings.

```sh
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 \
  cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd workflow_observations::
```

Exact tested shared store module SHA-256:
`0df93010a8750a3651134b85003cb8a78b15e2555f9a8bcf1f09e1229aba20fa`;
registry:
`9eb35f401230d0bdc0c87e89f80705ecad6b4f7d96ae225a5e4168fdccf833a2`;
owner-bound maintenance:
`2de125a6f425e79200bc1b916ca7bd9ef1e37fd921727a7084deb5bcfe8deac3`;
native segment:
`6e88a6aea9f60df2168bf37bc7445dc15755d3449cd61744f3891ca342e1f6af`;
synthetic controls:
`fa6de05a535642ed6269d6dad4d36434060182733221a8ab9554057144b87cfe`.

Full local `bash scripts/verify-repo.sh` with the same artifact settings
exited 0: prerequisites, formatting, policy graph and Rust build; 4,213 bulk
Rust tests passed (zero failed, 34 ignored), plus isolated/integration
controls; 59 reporter tests, desktop type/native checks, 2,121 desktop
tests passed (five skipped); desktop and docs builds, docs 1 + 2,798 passed,
diff and currency checks. Public-doc currency warning reviewed: no
production caller or released behavior changed. Other-worktree warnings
left untouched.

Disposition: source-only anchored trim and deletion evidence, not a production
continuity grant. Linux fixture execution and applicable current-diff review
remain gates. Tolerant recovery/adoption, application retirement and
coherent window/capture/publication, receipts and expiry remain gated. No
Windows qualification, SQL activation, new access, format/retention change
or pilot activation. Keep #2763 open.

## Source-only anchored unqualified ordinary recovery - 2026-12-06

[Task claim](https://github.com/Rambolarsen/orkworks/issues/2763#issuecomment-7454317286),
merged base `e8fc4c1edfa3c23774cfe20d5c87f2966e4a0ca7`.
The maintenance slice [#3051](https://github.com/Rambolarsen/orkworks/pull/3051)
merged as `224c65f5835ac87553983b8de023bb0daea8c81e` after explicit owner
authorization of its medium in-session review substitute; all 20 applicable
hosted checks passed. Its [Linux Rust job](https://github.com/Rambolarsen/orkworks/actions/runs/47622777166/job/145997411299)
passed 4,184 bulk tests (zero failed, 32 ignored), with all 19 new controls
individually verified in actual logs.

Recovery is a distinct **unqualified** replacement lifetime, not strict
reconstruction. A source-only caller must explicitly retire the original idle
generation; inert physical/SQL-marker preflight and the original
`BoundDomain::replace` bind a new token on the same root/child/lease. One
original admission and the unique recovery-state guard span a single
Pending-to-Unavailable attempt and any eventual publication of the settled
ordinary cache. There is no conversion from recovered state into a qualified
starting state and no read/write/receipt grant. An uncertain attempt remains
terminal; a fresh unqualified retry requires explicit idle retirement and
replacement, never obtaining authority from a retired old token.

The unchanged ordinary tolerant parser and cache construction are shared:
whitespace and valid unterminated final rows are retained, malformed interior
records are diagnosed and skipped without rewriting them, malformed final
chunks plan a truncate to the unchanged consumed prefix; the same sorted
rows/tombstones, retry entries, diagnostics and retained maximum are
reconstructed. Missing counter and invalid UTF-8 follow the existing
read-error fallback to the retained maximum; valid text follows trimmed
u64/max semantics; malformed UTF-8-valid counter text degrades with the
ordinary diagnostic. Recovery does not write, repair or infer a continuity
counter. Existing ordinary path-based recovery continues its previous
best-effort truncation and read-skip behavior unchanged.

The anchored path captures a bounded native manifest with every name
charged, ignoring non-target names (including ordinary temporary files
and dotfiles) without opening them. Actual sequence/segment operands must
be supported, non-followed, singly linked regular files within the existing
inventory envelope (4,097 entries, 4,096 segments, 64 MiB aggregate,
2 MiB segments, 64 counter bytes). The shared legacy preflight lexical
reserved-SQL-record guard and aggregate 65,536-line / 64 KiB line limits
apply to exact descriptor-derived segment bytes, including malformed
interior/trailing chunks, before any repair. Unsupported names, links,
ill-typed targets, read uncertainty, bounds or changed physical/SQL
currentness refuse without repair at preflight. This is a conservative
source-only anchored envelope; it does not weaken or replace ordinary
tolerant compatibility on unsupported storage.

Pure decoding and repair planning retain the original complete manifest.
Before the first effect verify all original stamps/namespace and binding;
before each effect recheck the original directory stamp, exact counter
stamp or absence, physical/lease and marker/deadline currentness. The
original file handle must match the exact planned regular-file stamp;
shrink only to the original prefix, perform file synchronization and
verify the definitive published stamp, identity/mode/UID/GID and exact
prefix bytes. Update only the repaired manifest entry; in-place truncate
does not re-baseline directory/counter/other leaves. Final reverify all
original or definitively updated stamps, counter presence/absence,
namespace and physical/marker binding before returning the candidate.
Checks are cooperative within the approved single managed owner model,
not a hard real-time guarantee or atomic whole-store repair against
arbitrary external editors. A later failure can leave earlier original
repairs in place; no rollback or partial cache publication.

Local macOS arm64 TDD RED for missing recovery domain methods/types/hooks
(E0425/E0432/E0433/E0599); initial implementation compilation caught
test-hook re-export visibility (E0364/E0603), corrected before testing.
Independent design review required reuse of the lexical SQL line guard
and limits. Final independent source review confirmed exact manifest/counter
and original-prefix settlement, distinct terminal old/recovery generations,
legacy parity and no required findings. No native review gate claimed.

All 17 new synthetic recovery tests passed (zero failed), covering ordinary
byte/cache/diagnostic/tombstone parity, missing/regressed/malformed/invalid
UTF-8/canonical counter behavior with no counter effect, multiple exact
tail repairs, reserved SQL tags in valid and malformed interior/trailing
records without markers, unsupported targets/names and aggregate/line
limits, active/retired ownership and marker preflight, marker or non-target
change after planning, leaf/child replacement before and after truncate,
same-byte rebaseline refusal, counter change preventing a subsequent
repair, sync uncertainty, fresh explicit unqualified retry and busy
retirement/legacy/SQL exclusion. All use temporary synthetic stores.

Final focused command (exit 0), 264 passed, zero failed:

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml \
  --bin orkworksd workflow_observations::
```

Exact tested shared store module SHA-256:
`c70f6beacc1e448d96e5ded12a7ccf947fa0464b12a4f609a09ce1ed4a8e84a5`;
shared lexical preflight:
`8b15981efc8f5342c6001661e497383980b5a0c5e461ad1808462f3ec1338743`;
original inventory:
`a55034dcd062a87c731a88f2a7eba2663bb960afd768077e0a1048a6e24cba12`;
native recovery:
`42a7928040d87571e6893e148a91328c3f083d7c65edaf68985a1504e6c2d054`;
unqualified state:
`fc48b355e5c85dccc1c365e9594d40742190eac248fdd3658f26a44fe7e9be68`;
synthetic controls:
`b4e91515b53a80432de3523e53bcf9c2de03c23d4f8f46a7c5337030219b2313`.

Full local `bash scripts/verify-repo.sh` exited 0: formatting, policy graph
and Rust build; 4,246 bulk Rust tests passed (zero failed, 36 ignored), plus
isolated and integration controls; 59 reporter tests, desktop type/native
checks, 2,125 desktop tests passed (five skipped); desktop and docs builds,
docs 1 + 2,798 passed, diff and currency checks. Public-doc currency
warning reviewed: shared legacy behavior unchanged and no production
recovery caller or released feature added. Other-worktree warnings left
untouched.

Disposition: source-only anchored recovery and tested compatibility within
the native envelope, not ordinary application adoption or feedback
qualification. Linux fixture execution and applicable current-diff review
remain gates. Application adoption/retirement with actual old captured
writers, operational unqualified fallback, coherent window/capture/
publication and later receipt/expiry gates are not implemented here.
No production selection, new access, SQL activation, Windows qualification,
format/retention change or pilot activation. Keep #2763 open.
