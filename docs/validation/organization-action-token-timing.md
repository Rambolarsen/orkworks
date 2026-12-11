---
type: Validation Evidence
title: Organization action-token fence timing
description: Synthetic measurement and correctness evidence for settling only list and stream organization action-token cache misses outside the shared input fence.
tags: [orkworks, terminal, performance, concurrency, organization]
---

# Organization action-token fence timing

Follow-up to [#1222](https://github.com/Rambolarsen/orkworks/issues/1222)
and the accepted [ADR 0102 amendment](../adr/0102-terminal-projection-input-fence.md#amendment-2026-12-11-deferred-organization-action-token-settlement).

The [organization I/O phase study](https://github.com/Rambolarsen/orkworks/issues/1222#issuecomment-7601204765)
measured about 8.1–8.8 ms of cold action-token lookup/generation in an
800-row synthetic store, including a store with no organization records.
The largest populated-store phase was authoritative open (12.27 ms).
Do not weaken freshness or bypass those reads.

The [accepted prototype and design](https://github.com/Rambolarsen/orkworks/issues/1222#issuecomment-7611538729)
demonstrated that unrelated accepted input and normal organization mutations
could progress while token settlement waited. In the first paired prototype,
32/32 measured cold pairs reduced fence hold (median within-pair reduction
8.53–10.23 ms across the four full/status and empty/populated groups).
The cache-miss-only refinement retained exact warm hits. Subsequent
populated-store timings varied markedly, including total-refresh regressions,
so this is not proof of a general latency improvement.

## Maintained implementation controls

The source implementation on base `7fd9e721d87670de1ca0ca1523d439fda4d9f422`
retains the exact token bytes, current authoritative record reads and
ordinary command admission. Only successful token-cache misses create a
receipt. The owner settles them outside the shared guards; the row is not
returned until settlement and owner validation.

The deterministic regression failed on the unmodified path with
`token work must not hold projection fence`. All five focused
`deferred_action_token` tests then passed: actual synthetic input/ACK
and stale Favorite/Unfavorite precondition behavior, malformed record
(no fabricated token), replaced workspace and same-lease reopened store
in full and status modes, stale runtime and same-ID creation replacement,
and exact warm-hit behavior. The platform-neutral managed-worktree control
also passed the unchanged token-byte oracle and cache-hit equality for all
four cleanup statuses. No strong workspace lease is retained.
The mutation controls use disposable fixture records, not user sessions.

## Source-candidate paired qualification — 2026-12-11

Darwin arm64, unoptimized Rust test build with debug symbols and incremental
compilation disabled. Four independently seeded processes, nine pairs each
(first retained as warmup, excluded below); 72 cold plus 72 warm refreshes
all passed full sorted row equality, exact authoritative read counts and
token settlement counts. Cold candidate arms settled exactly 800 misses;
eager arms settled none. Every warm arm had zero receipts and zero record
reads; their rows matched the respective cold result.

| Mode/profile | Eager/deferred median cold hold (ms) | Median paired cold hold change (ms) | Shorter pairs | Median paired total refresh change (ms) | Median paired warm hold change (ms) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Status empty | 58.15 / 50.99 | -7.28 | 6/8 | +1.94 | +0.01 |
| Status populated | 71.29 / 61.51 | -6.90 | 6/8 | -7.00 | -0.68 |
| Full empty | 53.31 / 41.91 | -10.99 | 8/8 | -0.22 | +0.09 |
| Full populated | 87.25 / 86.99 | +2.66 | 3/8 | +14.54 | +0.90 |

These are wall times on a shared host. Paired differences, not subtraction
of independently aggregated medians, describe the paired samples. The
full-populated arm was variable (paired hold change -26.81 to +22.32 ms);
neither it nor total refresh timings establish a consistent improvement.
The safe deterministic gain is that other input can settle while a token
miss calculation waits outside the shared guards. A warm cache hit never
creates deferred work. No claim of live typing or release performance
follows, and the owner-controlled workload and remaining cold authoritative
I/O qualification stay open under #1222. Raw synthetic receipt SHA-256
`37cf4d6a5cbd8cd39352ee8918af7a125145c773e07f95df7c4fcf645fe675fc`.

## Reproduction

The paired manual benchmark reuses the existing leased 800-row fixture.
Each run alternates eager/deferred order, resets only logical directory
and organization caches before each cold arm, and follows each cold refresh
with one warm refresh. Every pair checks full sorted row equality including
token bytes, exact history and organization open counts, exact miss receipt
count, and zero warm receipts/reads. The populated arm has 400 archived and
400 favorited rows. OS filesystem caches are not controlled; these are not
release-optimized or real coding-session measurements.

On Unix, run each supported mode, with and without
`ORKWORKS_COLD_POPULATED=1`:

```sh
cargo test --locked --offline --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd deferred_action_token
ORKWORKS_DEFERRED_TOKEN_BENCH=1 ORKWORKS_COLD_BENCH=status-prepared cargo test --locked --offline --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd benchmark_shared_history_input_fence_wait -- --ignored --nocapture
```

Use `full-prepared` for the full-list arm. The test-only eager arm is
the original synchronous path, not a production option.
