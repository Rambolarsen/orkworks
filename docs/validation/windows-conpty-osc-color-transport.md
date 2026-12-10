---
type: Validation Record
title: Windows ConPTY transport for OSC color queries
description: Native Windows Shell observations and source findings for the managed OSC 10 and 11 reply gate.
tags: [orkworks, windows, terminal, qualification]
---

# Windows ConPTY transport for OSC color queries

The Windows x64 Shell profile tested in issue #2599 remains on the legacy path. Managed replies require the writer to see the original query, check the live runtime and its input mode before dispatch, and finish the write within a finite lifetime. [Issue #2599](https://github.com/Rambolarsen/orkworks/issues/2599) · [ADR 0128](../adr/0128-live-pty-color-reply-ownership.md)

## Native observation

Three runs of the same synthetic fixture on Windows x64 build `26300.9974` used `portable-pty 0.8.1` and executable SHA-256 `5dc7cddc7f5a0d72f1627235011502e0f4d4701d4986609ab0c4927b7fea49cb`. Ordinary input and output passed. The host output capture contained no exact OSC 10 or 11 query with either BEL or ST termination. When the host injected fixed replies in the raw phase, the child saw the following sentinel with zero injected reply bytes ahead of it. [Native transport record](https://github.com/Rambolarsen/orkworks/issues/2599#issuecomment-7306133345)

Both representative anonymous-pipe endpoints returned Win32 error 6 from `GetConsoleMode`. The child and an isolated helper attached to its console observed `0x03f0` with line input and echo disabled, then `0x01f7` with both enabled. The helper reading is a snapshot and leaves a race with the child's next mode change. [Native transport record](https://github.com/Rambolarsen/orkworks/issues/2599#issuecomment-7306133345)

## Source findings

- The pinned `portable-pty` implementation exposes the host ends of two pipes. It prefers a loadable `conpty.dll` after confirming system support and otherwise uses the system API. Creation sets the resize-quirk and Win32-input flags. The passthrough flag is declared and unused by this path. The fixture report identifies the OS build, dependency and fixture executable, leaving the loaded console implementation unidentified. [Pipe construction](https://github.com/wezterm/wezterm/blob/4afedd626dadd15d9c2929bab0e2063b54f61393/pty/src/win/conpty.rs#L12-L32) · [Loader and creation flags](https://github.com/wezterm/wezterm/blob/4afedd626dadd15d9c2929bab0e2063b54f61393/pty/src/win/psuedocon.rs#L25-L89)
- At Microsoft Terminal revision `bcf957a1cda0ea733f6bd784d21e5b4cea0383b5`, the output parser dispatches OSC 10 and 11 inquiries to the color resource handler. The handler builds an OSC report from the console's color state when the resource has a valid color. This shows how the console can consume a query before the host-side pipe sees it. Whether the native child received a locally generated report remains open. [Output dispatch](https://github.com/microsoft/terminal/blob/bcf957a1cda0ea733f6bd784d21e5b4cea0383b5/src/terminal/parser/OutputStateMachineEngine.cpp#L797-L819) · [Color report construction](https://github.com/microsoft/terminal/blob/bcf957a1cda0ea733f6bd784d21e5b4cea0383b5/src/terminal/adapter/adaptDispatch.cpp#L3401-L3423)
- The same Microsoft revision asks the parser to forward OSC input through its raw input path. Microsoft's earlier change introducing dynamic-color queries described a ConPTY input path that dropped OSC. That history makes implementation identity material to interpreting the injected reply result. The native evidence leaves the parser revision unidentified. [Current input dispatch](https://github.com/microsoft/terminal/blob/bcf957a1cda0ea733f6bd784d21e5b4cea0383b5/src/terminal/parser/InputStateMachineEngine.cpp#L568-L578) · [Upstream dynamic-color change](https://github.com/microsoft/terminal/pull/17729)
- Microsoft's ConPTY contract uses synchronous I/O for its communication channels. `CancelSynchronousIo` requests cancellation on the issuing thread and can return while the write is still pending. A successful cancellation request alone leaves the write outcome unresolved. [ConPTY channel contract](https://learn.microsoft.com/en-us/windows/console/creating-a-pseudoconsole-session#preparing-the-communication-channels) · [Cancellation contract](https://learn.microsoft.com/en-us/windows/win32/api/ioapiset/nf-ioapiset-cancelsynchronousio#remarks)

## System ConPTY query-only control

On Windows 11 x64 build `10.0.26300.9974`, a disposable fixture called the
system `CreatePseudoConsole` export with flags zero. It took inventory of its
own direct console-host children before creation and again before starting
the fixture child. Each run found one new `System32\conhost.exe`. The
`CreatePseudoConsole` export address resolved to `System32\kernel32.dll`.
The separate `portable-pty` observation above used a loader and flags of
its own.

| Identified file | File version | SHA-256 of the file on disk |
| --- | --- | --- |
| `kernel32.dll` | `10.0.26100.9974` | `970e5e15eed7d53c8b88e06ddc71884c31804f1cb5286abf01fbce39b7f0e29f` |
| `conhost.exe` | `10.0.26100.1` | `dd5c3514132d92052004d302c66c756ffb6beef572de6538b4fc55f62579eb11` |

The child enabled virtual terminal output and raw virtual terminal input.
It issued OSC 10 and OSC 11 independently with ST terminators. For 350 ms
after each query it counted key-down characters from its attached `CONIN$`
with `ReadConsoleInputW`. The capture could retain up to 128 characters.
The host drained the output throughout and sent no input during these
windows. Both windows returned zero characters, and the host saw neither
query with an ST or BEL terminator. The same reader then saw a single
synthetic control character queued directly to the child's input buffer.
The ordinary raw and cooked input and echo controls passed after the modes
were restored. Three runs of the same executable agreed.
A temporary build that queued the wrong control character failed before
reporting query completion.
[ReadConsoleInputW](https://learn.microsoft.com/en-us/windows/console/readconsoleinput)

Use the build and bounded launcher in the
[Windows mode fixture](windows-conpty-input-mode.md) with
`-ArgumentList '--query-only'` on `Start-Process`. Running the same binary
without an argument exercises the original mode control. Both profiles
passed with MSVC `19.52.37029` x64 and linker `14.52.37029.0`. The
recorded source SHA-256 was
`e50c138eaba37219d9a45605df1199064266bd1632139909bce8edbbe39249c7`,
and the executable SHA-256 was
`72dd46ad0a1cceb727eb8b0bae1e132d6ba1e5aae654197d5ffba15f6879906b`.

## Portable-PTY identity and bounded writer qualification

On Windows 11 x64 build `10.0.26300.9974` with `rustc 1.100.0 (0ef1bc386 2026-11-09)`
and OrkWorks' locked `portable-pty 0.8.1`, the test-only Rust qualification suite
(`crates/orkworksd/src/runtime/terminal_color_write_windows.rs`, compiled only under
`#[cfg(all(test, windows))]`) ran three consecutive serial passes (`--test-threads=1`,
6/6 tests passing per run) plus a parallel pass of all 15 `terminal_color` tests
using test binary SHA-256
`200b1e412bd651644b23bdef79c744ec3f12fa1a4a950ea6c1426bd2a32c5620`.

### Portable-PTY console-host identity and ordinary I/O

Each of the three runs snapshotted loaded process modules and direct console-host
children around `portable_pty::native_pty_system().openpty(...)`, then verified
ordinary output, ordinary input round-trip, clean child exit, and post-close write
behavior with `cmd.exe`:

| Identified file | Route role | File version | SHA-256 of the file on disk |
| --- | --- | --- | --- |
| `conpty.dll` | Optional loader override | Not loaded (`None`) | — |
| `C:\WINDOWS\System32\KERNEL32.DLL` | System `CreatePseudoConsole` fallback | `10.0.26100.9974` | `970e5e15eed7d53c8b88e06ddc71884c31804f1cb5286abf01fbce39b7f0e29f` |
| `C:\Windows\System32\conhost.exe` | Direct console-host child | `10.0.26100.1` | `dd5c3514132d92052004d302c66c756ffb6beef572de6538b4fc55f62579eb11` |

These disk identities match the system `CreatePseudoConsole` control above,
confirming that the pinned `portable-pty 0.8.1` route on this host did not load
`conpty.dll` and ran against the system `kernel32.dll` / `conhost.exe` pair.
Ordinary output (`OW_CONPTY_READY`) and input (`ow-input-ok` echoed back as
`OW_GOT=ow-input-ok`) succeeded, `cmd.exe` exited with code `0`, and writing a
25-byte OSC 11 reply to the detached PTY writer after `ClosePseudoConsole`
failed closed immediately with Win32 error `232` (`ERROR_NO_DATA`).

### Bounded single-reply writer qualification

A test-only single-owner worker-thread writer (`BoundedWindowsColorWriter`) using
Win32 `WriteFile` and `CancelSynchronousIo` established the following behavior on
synchronous anonymous pipes (`CreatePipe`):

- **Safety-check and pre-dispatch gating:** `GetConsoleMode` on the host pipe write
  handle returned Win32 error `6` (`ERROR_INVALID_HANDLE`). Unavailable safety checks,
  unsafe-mode checks, and pre-dispatch cancellation sent zero bytes (zero `WriteFile`
  attempts). An eligible attempt wrote the exact 25-byte fixed reply once.
- **Backpressure and in-flight cancellation:** On a single-owner pipe saturated to
  zero free bytes (filled under temporary `PIPE_NOWAIT` and restored to blocking
  `PIPE_WAIT`), both deadline expiry (`150 ms`) and in-flight cancellation aborted
  the blocked `WriteFile` via `CancelSynchronousIo`, settled with Win32 error `995`
  (`ERROR_OPERATION_ABORTED`), and poisoned the writer so subsequent attempts
  returned `DroppedAfterAmbiguousWrite` with zero retries. During fixture diagnosis,
  a second thread blocked on a duplicated handle to the same synchronous `FILE_OBJECT`
  prevented `CancelSynchronousIo` from reaching an active IRP (`ERROR_NOT_FOUND`,
  `1168`), confirming that single-owner serialized writes are required for cancellable
  synchronous ConPTY writes.
- **Peer exit / broken pipe:** Writing to a closed anonymous pipe returned
  `PeerClosed` (`ERROR_NO_DATA = 232` or `ERROR_BROKEN_PIPE = 109`) and poisoned the
  writer with zero retries. Closing the read end while `WriteFile` was blocked on a
  saturated pipe unblocked promptly (well under the `2 s` deadline); on Windows NPFS,
  read-end cleanup can drain the queued buffer before subsequent writes deterministically
  fail with `PeerClosed` and poison the writer with zero retries.

## Remaining qualification evidence

The `portable-pty 0.8.1` loaded module and console-host file identity, ordinary
ConPTY I/O, and the test-only bounded single-reply writer under backpressure,
cancellation, and peer/child exit are now verified on Windows 11 x64 build
`10.0.26300.9974`. Windows managed replies remain unactivated and the legacy xterm
reply path stays in use: host-side OSC 10/11 query visibility and a dispatch-time
input-mode check remain unresolved on this ConPTY route, and any production writer
or mode-inspection design requires separate owner review before activation.
[Issue #2599](https://github.com/Rambolarsen/orkworks/issues/2599)

## Updated system ConPTY control — 2026-12-10

The system files changed after the previous native observation. On Windows
11 26H2 x64 build `10.0.26300.10248`, a fresh build of the unchanged
`scripts/qualification/windows-conpty-input-mode.cpp` from
`4336f5134b9e98baf116074473e8e46c090b865a` ran the documented mode and
`--query-only` profiles three times each. Each run exited 0 with `PASS`
within the existing 35-second outer bound. The fixture still uses flags zero
and its owned synthetic child; no coding tool, application session, or
production writer was launched.

| Identity | Observed value |
| --- | --- |
| Source Git blob | `acd7a09723e9cee1f2db0bd74c11d5c76c813d6c` |
| Source SHA-256, checked-out CRLF bytes | `b501b8eb30fb225ad0bf31b1fe0488f38664e92ab0836376f1baea9a5f236758` |
| Source SHA-256, LF-normalized (matches prior query-only control) | `e50c138eaba37219d9a45605df1199064266bd1632139909bce8edbbe39249c7` |
| Compiler / linker | MSVC `19.52.37035` x64 / `14.52.37035.0` |
| Fixture executable SHA-256 | `c7b8ee729ad8a2b65e4a1e3a097c0def702b5a92db7da94b831d9a9abbff9709` |
| System32 kernel32.dll | `10.0.26100.10068`, SHA-256 `4851a2b1b4feda8c7ed37d2fae1452bc16cfee8b302268898793f162bb39466f` |
| System32 conhost.exe | `10.0.26100.10248`, SHA-256 `64a39be6e0c45db821a6670a2f842b26ffb07f95134e97e61e88dc0c988f03b3` |

All three query-only runs identified the CreatePseudoConsole export in the
system kernel32.dll and one new direct system conhost.exe; file versions
and hashes above describe those files on disk, not a source revision of the
loaded implementation.

| Control | Result |
| --- | --- |
| Raw and subsequent line/echo inputs | All 6 runs: child `0x1f1` then `0x1f7`; ordinary raw byte, cooked line, and echo verified. |
| Input-write and output-read host pipe GetConsoleMode | All 6 runs: error 6 in both child modes. |
| OSC 10 query with ST | All 3 query-only runs: host query absent; child captured 0 characters and no report in the bounded window. |
| OSC 11 query with ST | All 3 query-only runs: host query absent; child captured 0 characters and no report in the bounded window. |

The fixture source and assertions are unchanged. A passing negative control
does not establish query forwarding or a dispatch-time mode gate. On the
updated system route neither prerequisite improved. This test did not rerun
the separately pinned portable-pty creation profile or the bounded writer;
the earlier qualification evidence remains tied to its recorded build.

### Passthrough flag feasibility

The pinned `portable-pty 0.8.1` [creation code](https://github.com/wezterm/wezterm/blob/4afedd626dadd15d9c2929bab0e2063b54f61393/pty/src/win/psuedocon.rs#L25-L89)
declares but does not pass the experimental passthrough flag. Installed
Windows SDK 10.0.26100.0 and 10.0.28000.0 `um/consoleapi.h` define only
the inherit-cursor creation flag, consistent with the
[public CreatePseudoConsole contract](https://learn.microsoft.com/en-us/windows/console/createpseudoconsole).
Microsoft's own [March 2024 change](https://github.com/microsoft/terminal/pull/16954)
removed the experimental VT passthrough implementation from the upstream
Terminal source, citing unresolved terminal behavior and performance concerns.
This upstream change does not identify the source revision of the Windows
system binaries, but it rules out treating the historical unused constant
as a supported forwarding contract. No alternate flags were tested,
dependencies changed, or undocumented capability assumed.

**Disposition:** retain the Windows legacy xterm path. The current control
still cannot establish host-visible fresh queries or the mode check required
before a managed reply. The bounded anonymous-pipe writer alone cannot
supply either. A materially different transport or cooperative reader
protocol would need separately reviewed native evidence and owner-approved
design before any production change; do not repeat the same build probe as
if it could activate the path. [#2599](https://github.com/Rambolarsen/orkworks/issues/2599)
remains open for the unresolved integrated qualification.
