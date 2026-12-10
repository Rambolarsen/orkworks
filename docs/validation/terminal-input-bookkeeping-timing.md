---
type: Validation Evidence
title: Terminal input bookkeeping fence timing
description: Synthetic accepted-input measurements separate ordinary typing from durable topic and attention writes under the existing projection fence.
tags: [orkworks, terminal, performance, qualification]
status: draft
---

# Terminal input bookkeeping fence timing

[#1222](https://github.com/Rambolarsen/orkworks/issues/1222) remains open for
residual fenced I/O and owner-controlled live validation. The December 8
[isolated live measurements](https://github.com/Rambolarsen/orkworks/issues/1222#issuecomment-7515251782)
showed a cold projection snapshot hold of 119.87 ms and an average input
bookkeeping hold of 6.31 ms. This follow-up classifies the latter by input
and attention state; it does not address the cold snapshot or establish
live improvement.

## Method

On 2026-12-10, Darwin arm64/macOS 27.2.1 (26B131), Rust 1.96.0,
base `2cdcaaba327d9baa16b020be1da43984b06ba8f6`, unoptimized test binary:
use the existing `prompted_session_state` fixture with a fresh temporary
unleased JSON metadata store per sample. Replace its detached runtime with
the ordinary runtime channel, and acknowledge exactly one synthetic input
as the PTY writer. No PTY, model, installed tool or live sidecar is started.
For already-working cases, prime the synthetic prompt with bare Enter
outside the measurement. Rotate case order each round; 20 samples per case.
Read the real `terminal_input_prepare` and `terminal_input_bookkeeping`
fence counters after settlement, requiring one acquisition of each. The
probe checks that the input generation advances once, that both live and
persisted attention are Working, and that only submitted lines record the
synthetic last-user-input value. The final run also asserts exact durable
metadata revision advancement.

The first run without the revision control passed all 80 samples. The
final run with that control passed all 80 samples (one ignored/manual test
executed, one passed, zero failed, 3897 other tests filtered out).

## Final result

Values are lock **hold**, in microseconds; they are not end-to-end input
latencies or CPU samples. With 20 samples, p50 and p95 are the tenth and
nineteenth sorted samples (nearest-rank). No threshold on elapsed time is
asserted; the revision counts and delivery effects are deterministic controls.

| Initial attention / input | Durable revision increments | Prepare min / p50 / p95 / max (μs) | Bookkeeping min / p50 / p95 / max (μs) |
| --- | ---: | ---: | ---: |
| Working / printable | 0 | 4 / 6 / 12 / 120 | 5 / 6 / 8 / 11 |
| Working / submitted line | 1 | 124 / 156 / 287 / 329 | 4850 / 5701 / 6552 / 10364 |
| Needs You / printable | 1 | 3 / 5 / 10 / 11 | 4093 / 5797 / 5903 / 6574 |
| Needs You / submitted line | 2 | 122 / 154 / 203 / 203 | 9663 / 11698 / 12643 / 12713 |

The earlier timing-only run had bookkeeping medians of 11, 5579, 5786 and
11067 μs in the same case order. Both runs show that the ordinary printable
path is very short when it does not trigger an attention transition. A
submitted line records its topic/last input, a qualifying prompt response
persists the attention transition, and the combined case advances the
revision twice. Those paths currently execute under the global fence:
`record_terminal_input_impl` calls `mark_committed_input_working` and
`SessionApplication::record_user_input_topic`. The metadata transaction
stages, syncs, replaces and syncs the parent directory before returning.
The exact revision checks establish how many durable mutations occurred.
They do **not** isolate the time spent in each individual filesystem call
or prove that `sync_all` alone accounts for the observed duration.

## Reproduce

Use an isolated checkout at the base above, with the repository's normal
Rust toolchain/cache. The repository-only temporary patch,
`docs/validation/terminal-input-bookkeeping-timing.patch`,
(SHA-256 `9b0bbd877cc933a7e7b0b3f82b754db636e022a2c18bcb1cc5b8a189b3f1e151`)
adds only the manual fixture (applied Rust blob
`401ece6f1af8f21fffc994b2fbd259b4ffb6ae56`). Copy the retained patch into the base checkout
at the path below. Preserve the test source after applying it;
reverse the patch afterward. Do not run against real user data or submit
input to existing sessions.

```sh
git apply --unidiff-zero --check docs/validation/terminal-input-bookkeeping-timing.patch
git apply --unidiff-zero docs/validation/terminal-input-bookkeeping-timing.patch
cargo test --locked --offline --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd input_bookkeeping_fence_classification_probe -- --ignored --nocapture
git apply --unidiff-zero -R docs/validation/terminal-input-bookkeeping-timing.patch
```

The patch is retained as validation evidence, not compiled by production
or CI. The temporary source edit was removed after both experiments.
No production behavior, metadata semantics, synchronization, permissions,
or retention changed.

## Disposition

Prioritize the cold projection snapshot for the largest measured input
stall. For bookkeeping, the next potentially useful bounded experiment is
whether expensive durable staging or post-publication directory sync can
move outside the projection fence while preserving the exact input owner,
current runtime/workspace, session revision, summary and label-epoch
preconditions, publication/error semantics, and no-resend invariant of
[ADR 0075](../adr/0075-responsive-pty-input-delivery.md). Do not simply
combine the two durable writes: their attention and topic decisions and
failure behavior need independent proof. The existing
[output recency precedent](../superpowers/plans/2026-11-19-terminal-output-recency-contention.md)
may inform that design but does not authorize repeating it for accepted input.
Any runtime authority or transaction change requires a reviewed, owner-approved
concrete design. Real live typing/CPU validation remains owner-controlled.


## Durable write phase breakdown — 2026-12-10

Follow-up at base `53872e3b9ad8bf18b2118a42a15ee67b722c7607` on
the same Darwin arm64/macOS 27.2.1 (26B131), Rust 1.96.0 debug profile.
The temporary fixture adds timers to `atomic_write` for the exact synthetic
session JSON path, not unrelated writes. Per-sample events must occur in
order file sync, total staging (including file sync), replace/publication,
parent-directory sync, once per durable mutation. The real input owner and
all previous generation, revision, attention and last-input assertions are
unchanged. No raw paths, payloads, actual PTY, other processes or live store
were inspected. The 80-sample run passed (one manual test passed, zero
failed, 3897 other tests filtered).

Median hold/work per case (μs; 20 samples each):

| Case | Bookkeeping hold | Total staging | of which file sync | Replace/publication | Parent sync |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Working / printable | 7 | 0 | 0 | 0 | 0 |
| Working / submitted line | 4624 | 1646 | 1442 | 175 | 2648 |
| Needs You / printable | 5496 | 1839 | 1676 | 162 | 2861 |
| Needs You / submitted line | 9728 | 4098 | 3800 | 332 | 5254 |

For the working submitted line the hold range was 2646–6146 μs
(p95 5663); staging 1133–2879 μs (p95 2759), file sync 1004–2676 μs
(p95 2598), replacement 129–283 μs (p95 243), and parent sync
995–3533 μs (p95 3219). Medians are aggregated independently; do not
add/subtract them as paired samples or forecast an exact speedup.
Stage total includes file sync (do not count twice). Measurements include
scheduling and probe overhead; this is not an optimized implementation,
end-to-end latency, live attribution or release performance evidence.

The repository-only temporary patch is
`docs/validation/terminal-input-durable-staging-cost.patch`
(SHA-256 `a86a505c5620a9b5426209ec955dec5536463b30dce4f722bad4c7d2e855829f`).
Applied Rust blobs were `810e7b0b6bd0e357a068ef1278f7d132b8ce708e`
(`metadata/atomic_write.rs`) and `26e296dccae53137b6036e5f6de0ad97babed37d`
(`runtime/terminal_runtime.rs`). Copy the patch into an isolated base
checkout; it already includes the earlier manual fixture, so do not also
apply that patch.

```sh
git apply --unidiff-zero --check docs/validation/terminal-input-durable-staging-cost.patch
git apply --unidiff-zero docs/validation/terminal-input-durable-staging-cost.patch
cargo test --locked --offline --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd input_durable_staging_cost_probe -- --ignored --nocapture
git apply --unidiff-zero -R docs/validation/terminal-input-durable-staging-cost.patch
```

Parent sync has the larger median than staging in all writing groups.
Do not introduce speculative user-input staging across workspace switches
just to avoid the smaller phase. The narrower
[plain-input directory-sync proposal](../superpowers/specs/2026-12-10-plain-input-directory-sync-design.md)
records the owner’s later scoped acceptance of post-rename visibility and
the sync/error contract; no production implementation or timing benefit
is claimed here. The cold projection snapshot remains the largest
measured input stall in #1222.


## Plain-input directory-sync implementation — 2026-12-10

The accepted [scope](../superpowers/specs/2026-12-10-plain-input-directory-sync-design.md)
is implemented in the source candidate on base
`f56adea493c963722473f5ec46d97ddbec3d8a0f`. The optimization is limited to
leased, adopted Unix JSON metadata stores, positively process-owned Working
input with an eligible persisted record, no summary/reset/label effect, and
exact current directory and record identity. It bounds the new candidate
read/write to 1 MiB and validates ordinary single-link files and session
leaf IDs; anything unqualified before an attempt uses the unchanged path.
The exact directory descriptor owns staging, file sync, replacement and
parent sync; the receipt carries no path or lease in production. The
accepted input owner still awaits the receipt after releasing shared guards.

TDD on Darwin arm64: the real synthetic input owner test first failed at
`unrelated input blocked by parent sync: Elapsed(())`; the candidate passed.
The final `plain_input` filter passed 11 tests (one manual probe ignored).
Controls assert B finishes while A's parent sync is blocked, A's runtime
gate remains held, visible exact bytes/revision and no label hint, a later
user title mutation and post-rename sync error preserve the delivered ACK
without resend, and no stale write after same-path reopen or workspace/runtime
replacement. The original synchronous route is exercised for missing
adoption/lease, waiting or mismatched persisted attention, label seed,
saved summary and reset. Sensitive, rejected, retired and pre-publication
failed inputs do not publish. Metadata tests cover wrong lease, ineligible
record, file-sync failure, changed record/root before rename, owned stage
cleanup, deletion after publication, and the exact old directory receipt
with both old/new lease reacquisition. No real user profile, session or
sidecar was used.

The manual `plain_input_sync_timing_probe` exercised 160 fresh synthetic
samples, 20 each in eight rotated arms. Both arms have the same leased
fixture shape; the synchronous arm withholds its adopted-identity marker
so that it executes the original fallback, not a different binary or store.
Every sample validates the exact synthetic input, writer ACK, Working status
and durable revision count; the exact per-path receipt observer verifies 20/20
eligible candidate lines and no receipts in the other 140 trials.

| Case | Synchronous p50/p95 hold (μs) | Candidate p50/p95 hold (μs) | Synchronous p50/p95 settlement (μs) | Candidate p50/p95 settlement (μs) |
| --- | ---: | ---: | ---: | ---: |
| Working / printable | 7 / 16 | 6 / 10 | 104 / 419 | 103 / 196 |
| Working / line | 6000 / 7703 | 3715 / 3988 | 6256 / 8060 | 6820 / 9877 |
| Waiting / printable | 5640 / 7775 | 4919 / 7267 | 5781 / 7860 | 5079 / 7382 |
| Waiting / line | 10475 / 15311 | 10649 / 16262 | 10695 / 15670 | 10941 / 16600 |

The eligible line's median shared hold fell about 38% while median owner
settlement increased about 9%; p95 hold fell and p95 settlement increased.
The earlier same-process run before the final eligibility tightening also
reduced the median hold (5543 → 2684 μs) with similar settlement (5898 → 5856 μs).
Variation of the ineligible arms does not establish a causal change; all
used the same old write path. The measured benefit is shared-lock availability
and the controlled other-runtime progress, not faster same-session input,
live typing, or release performance. This is a synthetic Darwin debug build;
actual installed tool/workload validation and the cold snapshot investigation
remain open. Reproduce with:

```sh
cargo test --locked --offline --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd plain_input
cargo test --locked --offline --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd plain_input_sync_timing_probe -- --ignored --nocapture
```
