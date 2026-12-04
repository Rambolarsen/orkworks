---
type: Validation Record
title: Windows ConPTY transport for hard-wrap fixtures
description: Native transport controls and pinned source evidence for the terminal hard-wrap ingestion test gap.
tags: [orkworks, windows, terminal, qualification]
---

# Windows ConPTY transport for hard-wrap fixtures

The three fixtures in issue #2634 check logical-line rejoining, continuation
across reads, and flushing a held full-width row when the child exits. Their
shell commands produce text rows. The runtime recognizes a physical record
at an LF and holds a full-width record for its continuation. The raw replay
retains the bytes read from the PTY. [Issue #2634](https://github.com/Rambolarsen/orkworks/issues/2634) ·
[ADR 0065](../adr/0065-ingestion-time-hard-wrap-reassembly.md) ·
[Record extraction and reassembly](https://github.com/Rambolarsen/orkworks/blob/8ef7a4d9286d944a41fa1208a1404c0f9081acfd/crates/orkworksd/src/runtime/session_runtime.rs#L1456-L1522)

## Unix transport control

Ran the three fixed shell emissions on macOS arm64 27.2.1 (26B131), once
with redirected stdout and once through a local PTY. The control used
Python `pty.openpty()`, set the fixture's column width with `TIOCSWINSZ`,
confirmed `OPOST` and `ONLCR` on the slave, and read the master with a
4,096-byte buffer. Each child exited zero and every captured byte matched
the expected transport output. This control measured shell and PTY behavior
outside the sidecar. [Pinned fixture source](https://github.com/Rambolarsen/orkworks/blob/8ef7a4d9286d944a41fa1208a1404c0f9081acfd/crates/orkworksd/src/runtime/session_runtime.rs#L7294-L7472)

| Payload | Redirected bytes | PTY bytes | PTY CRLF count |
| --- | ---: | ---: | ---: |
| 80 columns, followed by `tail` and `after` | 92 | 95 | 3 |
| Sixteen 511-column rows and an unterminated `tail` | 8,196 | 8,212 | 16 |
| One 80-column row and exit | 81 | 82 | 1 |

A 511-column row occupies 513 bytes after CRLF translation. The long
payload exceeds two 4,096-byte reader buffers, so it necessarily crosses
read boundaries. The observed reads in this control were at most 1,024
bytes. Exact alignment between a read and a row end is unnecessary because
the record extractor carries partial bytes into the next read. [PTY reader](https://github.com/Rambolarsen/orkworks/blob/8ef7a4d9286d944a41fa1208a1404c0f9081acfd/crates/orkworksd/src/runtime/session_runtime.rs#L3361-L3404) ·
[Raw replay assertion](https://github.com/Rambolarsen/orkworks/blob/8ef7a4d9286d944a41fa1208a1404c0f9081acfd/crates/orkworksd/src/runtime/session_runtime.rs#L7439-L7463)

## Windows transport and source evidence

The reported Windows replacement used `cmd.exe /D /C type`. Redirected
stdout reproduced the exact 82-byte row and CRLF. The ConPTY capture for
the same case contained 166 bytes, zero LFs and additional control sequences.
The multi-row capture also joined a full-width row and its continuation
without a delimiter. Those bytes cannot exercise the intended LF-delimited
held-row path for these fixtures. [Native Windows report](https://github.com/Rambolarsen/orkworks/issues/2634#issuecomment-7314580820)

At Microsoft Terminal revision `bcf957a1cda0ea733f6bd784d21e5b4cea0383b5`,
the console write path selects legacy handling unless both processed output
and virtual terminal processing are enabled. The VT path processes the text,
then sends the retained spans through a writer with mode-dependent newline
translation. ConPTY also generates its own startup and shutdown controls.
The revision gives a candidate console mode to test. The native report
does not identify the corresponding console implementation or its output mode.
[Console output dispatch](https://github.com/microsoft/terminal/blob/bcf957a1cda0ea733f6bd784d21e5b4cea0383b5/src/host/_stream.cpp#L389-L423) ·
[Mode selector](https://github.com/microsoft/terminal/blob/bcf957a1cda0ea733f6bd784d21e5b4cea0383b5/src/host/_stream.cpp#L486-L495) ·
[Startup controls](https://github.com/microsoft/terminal/blob/bcf957a1cda0ea733f6bd784d21e5b4cea0383b5/src/host/VtIo.cpp#L196-L206) ·
[Shutdown controls](https://github.com/microsoft/terminal/blob/bcf957a1cda0ea733f6bd784d21e5b4cea0383b5/src/host/VtIo.cpp#L252-L262)

## Native WriteConsoleW control

On hosted Windows x64 reporting version `10.0.26100.0`, a disposable
fixture used the system `CreatePseudoConsole` export from
`System32\KERNEL32.DLL` version `10.0.26100.33822`. The new console
host process was `System32\conhost.exe` version `10.0.26100.1`. The
fixture used creation flags zero, a 24-row screen and the width of each
original fixture. It ran the existing raw-input and query controls first.
[Hosted job and executable hashes](https://github.com/Rambolarsen/orkworks/actions/runs/46742233800/job/142982206142)

Each child started with output mode `0x7`. The legacy arms cleared
`ENABLE_VIRTUAL_TERMINAL_PROCESSING` and confirmed effective mode `0x3`.
The VT arms confirmed `0x7`, including both processed output and VT
processing. Each successful `WriteConsoleW` reported the complete
payload length independently of the host capture. The host drained the
stream through closure and retained its startup and shutdown controls.
[Console output modes](https://learn.microsoft.com/en-us/windows/console/setconsolemode) ·
[WriteConsoleW](https://learn.microsoft.com/en-us/windows/console/writeconsole) ·
[Binary captures and mode receipts](https://github.com/Rambolarsen/orkworks/actions/runs/46742233800/artifacts/15536639909)

| Mode | Payload | Written characters | Captured bytes | LF bytes | CRLF pairs | Full-width rows followed by LF or CRLF | Exact contiguous payload |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| Legacy | Logical lines | 95 | 196 | 2 | 2 | 0 | No |
| Legacy | Read spanning | 8,212 | 8,430 | 14 | 9 | 4 | No |
| Legacy | Exit flush | 82 | 183 | 0 | 0 | 0 | No |
| VT | Logical lines | 95 | 192 | 3 | 3 | 1 | Yes |
| VT | Read spanning | 8,212 | 8,309 | 16 | 16 | 16 | Yes |
| VT | Exit flush | 82 | 179 | 1 | 1 | 1 | Yes |

On this host, VT processing kept every fixture payload and its CRLF
boundaries in the native stream. The system transport control used a
different creation profile from the sidecar's pinned `portable-pty`
route. [Measurement source](https://github.com/Rambolarsen/orkworks/blob/26ee97a168063d1aeb058bdf8f38bf6e6f1affd2/scripts/qualification/windows-conpty-input-mode.cpp) ·
[Issue #2634](https://github.com/Rambolarsen/orkworks/issues/2634)

## Sidecar fixtures

The three sidecar regressions run the original shell fixtures on Unix and
a native Windows PowerShell child on Windows. The Windows child opens
`CONOUT$`, enables processed VT output and checks the `WriteConsoleW`
count for each fixed CRLF payload. The logical assertions account for the
console's VT envelope. The read-spanning test also checks all sixteen
physical rows and compares raw replay byte for byte with the runtime's
output events. Before the final fixture exits, it waits for the test to
confirm the full-width row is held and that the logical buffer is empty.
[Sidecar fixture source](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/tests/fixtures/windows-terminal-wrap.ps1) ·
[Native CI and review](https://github.com/Rambolarsen/orkworks/pull/2684)

## Completion timeout diagnostics

On 2026-12-03, the [Windows custom inference job for PR #2823](https://github.com/Rambolarsen/orkworks/actions/runs/47107067446/job/144255717862)
timed out waiting for the natural completion events of the logical-lines and
read-spanning fixtures. The exit-flush fixture passed. The terminal runtime
and fixtures were unchanged by that PR. At source base `1ddfc9c0`, an
isolated local Windows build passed the first test once and all three fixtures
in three repeated rounds (10 successful tests; the rounds each took about
1.5 seconds per test). That does not establish the cause of the hosted failures.

The test-only diagnostics retain the consumed byte count, the driver's
direct-child-exit observation, and four fixed child progress stages with
elapsed milliseconds: script start, type compilation, payload write, and
readiness to exit. The observer records the driver's receipt of the child
wait result, not a separate OS process-status proof. The existing timeouts,
natural-exit and logical/raw-output assertions are unchanged. A synthetic
timeout regression verifies the failure message retains partial evidence.
[#2827](https://github.com/Rambolarsen/orkworks/issues/2827) remains the
root-cause investigation; no production terminal behavior changed.

## Isolating fixture compilation from the transport assertion

The instrumented [Windows job on PR #2842](https://github.com/Rambolarsen/orkworks/actions/runs/47177701147/job/144508183164)
reported the logical-lines fixture timing out with 115 captured bytes,
no direct-child exit receipt and only `script-started 10ms`. It had not
recorded `type-compiled` or emitted the fixture payload. The other two
native fixtures passed. This locates the observed overrun in fixture
preparation (the PowerShell `Add-Type` stage), not the logical line
assertion; the underlying compiler latency mechanism is not established.

The revised fixture compiles its owned DLL in a bounded piped setup process
before launching the native ConPTY child. The child loads that DLL instead
of compiling source; its progress records `type-loaded` before the unchanged
payload and exit stages. A preparation-specific test checks the DLL exists
before launch and no child progress has been written. The three native
transport assertions and their existing time budgets remain unchanged.


## Pre-PTY preparation timeout diagnostics

The [Windows custom inference job on PR #2945](https://github.com/Rambolarsen/orkworks/actions/runs/47379746702/job/145204468016)
reported four preparation timeouts at the separate 30-second boundary: the
assembly-only test and all three transport fixtures. None reached its terminal
transport assertions. The fixture source was unchanged by that PR. Issue
[#2948](https://github.com/Rambolarsen/orkworks/issues/2948) tracks the unclassified delay.

Preparation now writes three fixed, separate receipts in the owned temporary
directory: script entry into preparation, invocation of `Add-Type`, and
successful return from `Add-Type`. Failure messages report observed receipt
presence, DLL presence, parent elapsed milliseconds, and the bounded probe
outcome (or exit success and captured byte counts). Receipt absence is not
proof that a stage never executed; DLL presence alone is not proof of a
successful compile or exit. No compiler or terminal contents are included in
the preparation diagnostic. The 30-second budget, process owner and child
transport tests remain unchanged. The receipts help distinguish a delay before
compilation, during compilation, or after the compile returns; they do not
identify its underlying cause.
