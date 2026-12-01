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

## Remaining qualification evidence

A further synthetic run needs the version and hash of the actual API module and console host image. A child-input capture during a query-only phase can identify a locally generated response before host injection. A separate injection control needs a capture in both pipe directions. Writer qualification also requires mode-change, backpressure, cancellation and child-exit evidence. [Issue #2599](https://github.com/Rambolarsen/orkworks/issues/2599)
