---
type: "Validation Record"
title: "Synthetic live paste transport"
description: "Bounded native PTY byte receipts and synthetic no-Enter controls for Taskmaster live paste, without real editor authority."
tags: [validation, terminal, conpty, taskmaster]
---

# Synthetic live paste transport

[#3168](https://github.com/Rambolarsen/orkworks/issues/3168) reports slow large
Taskmaster prompts on Windows. [#3169](https://github.com/Rambolarsen/orkworks/pull/3169)
merged compact non-rollup defaults. The owner accepted the
[synthetic-only follow-up](https://github.com/Rambolarsen/orkworks/issues/3168#issuecomment-7581850437)
on 2026-12-10. No production writer, authority, API, prompt, or harness
configuration changed in this qualification.

## Fixture and acceptance boundary

The test-only Rust host (`crates/orkworksd/tests/live_paste_transport.rs`)
uses the repository's locked `portable-pty` 0.8.1 (checksum
`806ee80c2a03dbe1a9fb9534f8d19e4c0546b790cde8fd1fea9d6390644cb0be`).
It starts a fresh owned Python peer (`crates/orkworksd/tests/fixtures/live-paste-peer.py`)
in a disposable directory with cleared inherited environment (Windows system
directory only), no coding-tool executable, credentials, external connection,
model call, or user conversation. The Windows child opens its own
`CONIN$` / `CONOUT$`, sets raw virtual-terminal input and output, and reads
console characters with `ReadConsoleW`; the Unix child sets its PTY raw.
Receipts report only the count, SHA-256, CR count and LF count of fixed
ASCII test data. A synthetic phase sentinel is excluded from each receipt;
it is fixture instrumentation, not part of any proposed live submission.

Eight serial native starts compare the same 16-byte single-line and
1,032-byte (48 LF) multiline payloads both ways: legacy payload plus Enter,
and paste start/body/end followed after the successful receipt by a separate
Enter. The child emits the enable marker across two writes; the host scans
bounded combined output before framing and again before a separate Enter,
not assumptions about native chunk boundaries.
The fixture checks reported resize dimensions before the second phase.
Each case has an eight-second I/O deadline, an 8 KiB child input cap, a
16 KiB retained host output cap (subsequent output is drained), and bounded
exit/worker settlement checks, including synchronous native master close on a
separate settling worker. A failed reap or worker settlement fails the fixture.
The CI job timeout is the outer bound for native setup/resize and abnormal
process-level failures. Only the owned fixture child may be terminated.

The negative controls exercise the fixture's decision oracle with unknown,
disabled or malformed mode, failed/partial acknowledgement, mismatched
receipt, changed editor/draft, and stop. Real PTY controls exercise disable
between phases, delivery of an intentionally truncated payload (not a native
short-write syscall), a deliberately competing synthetic input in the
second phase, and owned child cancellation before phase two. The gate
withholds automatic Enter in each negative case. The competing case is
a modeled draft change, not proof of ordering with a real concurrent input
source; there is no automatic retry or fallback. A saturated observed-output
buffer cannot provide a positive mode result.

## Windows observation

Three development passes and the final hardened synthetic suite passed on Windows x64 build **26300.10248**,
Python 3.14.10 and rustc 1.100.0 (`0ef1bc386`), based on main
`ca0027d21b91244daa940d8213a7e58b4f08bce6`. The final fixture run passed both
tests in 2.63 s. Source SHA-256 (LF bytes) was
`f538bfc4f1ca4a3a7a694983cb94b74985495c40c66a2cb0d8ccf7c8d21b731c`
for the Rust host and
`03968b2e87f8555f368efbbc4a5576a0e9dc3963510e8ac5f8f836c0a95a38b7`
for the Python peer. Test binary SHA-256:
`86615c5f0801af342350770bf5bf5925e45b27939cefefd741d8106b7b2fea6c`.

The final run retained these phase receipts (counts exclude sentinel):

| Case | Phase 1 bytes | CR / LF | Phase 1 matched sent bytes | Phase 1 elapsed | Mode before phase 2 | Phase 2 |
| --- | ---: | --- | --- | ---: | --- | --- |
| Short legacy | 17 | 1 / 0 | Yes | 17 ms | Not used | Not used |
| Multiline legacy | 1,033 | 1 / 48 | Yes | 43 ms | Not used | Not used |
| Short paste | 28 | 0 / 0 | Yes | 19 ms | Enabled | One CR, after 204 ms |
| Multiline paste | 1,044 | 0 / 48 | Yes | 42 ms | Enabled | One CR, after 200 ms |
| Disable | 28 | 0 / 0 | Yes | 22 ms | Disabled | Zero data bytes |
| Truncated paste | 522 | 0 / 24 | Yes, truncated; full receipt rejected | 47 ms | Enabled | Zero data bytes |
| Competing input | 28 | 0 / 0 | Yes | 11 ms | Enabled | One ordinary `X`, no CR |
| Cancel | 28 | 0 / 0 | Yes | 11 ms | Enabled | No second phase; owned peer terminated |

The exact full-payload phase-1 hashes were:

- Legacy short: `cfaa91620a967f5977daf6614d859c8b0625d105eb8d4699f474989c2e8a8d25`
- Legacy multiline: `757f861ee688e21e540798d6c85507b44c20633d21070fb0590a8d502daceab4`
- Paste short: `7142e0ae0287ae8045a9dafe264226bc3a920aafe7225bdc035bd203ffc7a913`
- Paste multiline: `8341bf51d727daf90e415fed72e48074f628794bff04faa24e4f3486bc52c44c`

Phase-1 elapsed time includes host transport, synthetic reader and receipt
polling. It is **not** TUI redraw cost, root-turn submission latency,
performance improvement, or evidence that 200 ms suffices for an actual
coding tool. Both transports preserved the synthetic bytes.

## Reproduce and Unix evidence

From an owned checkout with Python 3 on PATH (Windows `python.exe`, Unix
`python3`) and the pinned Rust toolchain:

```bash
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --test live_paste_transport -- --include-ignored --test-threads=1 --nocapture
```

The native case is ignored by default and explicitly executed with receipt
logging in the Unix Rust and Windows custom-inference PR CI jobs. The
standalone decision oracle runs in ordinary tests. Unix results are reported
by the hosted native execution; this local Windows record alone is not a
Unix qualification. A missing mode, mismatched receipt or missing settlement
fails the native test rather than declaring the transport qualified.

## Remaining gates

The synthetic receipt proves bytes reached this disposable raw peer, not
native editor readiness, draft identity, exactly-once root submission,
approval or permission state, or real-tool performance. The current startup
path recognizes paste mode and keeps a separate post-write Enter; a live
editor may expose mode while a trust, modal or permission prompt owns input.
The [task-action design](../superpowers/specs/2026-11-27-session-task-actions-design.md)
also distinguishes editor readiness from terminal mode and excludes the
withdrawn prompt-bearing Start new task proposal.

The actual live approved-input owner's one-command admission, writer receipt,
input bookkeeping, workspace identity, and cancellation contracts remain
unchanged. This test does not exercise a new production multi-phase owner
or prove a real concurrent input race, native short-write cancellation, or
editor/draft revalidation. [ADR 0048](../adr/0048-improve-workflow-accept-sends-fix-prompt-to-active-session.md)
continues to specify the existing keystroke-style behavior. Keep #3168 open
for an independently authorized real-editor comparison (identified
Antigravity version/platform first) and scoped written design review if a
change is justified. No coding harness was started by this fixture.
