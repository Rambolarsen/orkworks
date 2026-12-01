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

A follow-up transport control can compare the existing command against a fixed
Windows child that reads and sets its console output mode before writing the
same rows through `WriteConsoleW`. Record the console implementation, the actual
mode, and the startup, payload and exit bytes. Accept fixture equivalence only
after the native capture has the required physical rows and the runtime tests
prove the same rejoining, cross-read continuation and held-row flush. Retain the
complete captured stream for the raw replay comparison. [Issue #2634](https://github.com/Rambolarsen/orkworks/issues/2634)
