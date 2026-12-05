---
type: Validation Record
title: Windows ConPTY input mode visibility
description: Native Windows observations of input discipline on the ConPTY host pipe handles and an attached fixture child.
tags: [validation, windows, terminal, conpty]
status: stable
---

# Windows ConPTY input mode visibility

On Windows x64 build `10.0.26300.9974`, both ConPTY host pipe handles
returned `ERROR_INVALID_HANDLE` (6) from `GetConsoleMode` in both tested
child modes. The attached child's `CONIN$` handle reported the mode change.
This gives [#2599](https://github.com/Rambolarsen/orkworks/issues/2599)
native evidence for the input-discipline prerequisite in
[ADR 0128](../adr/0128-live-pty-color-reply-ownership.md).

## Native fixture

The fixture calls `CreatePseudoConsole` with two synchronous `CreatePipe`
channels and starts itself as the sole console child. The host checks its
input-write and output-read handles. The child opens `CONIN$` and `CONOUT$`
directly so redirected standard streams cannot affect the measurement.
The host drains the output on a separate thread.
[Microsoft's ConPTY setup](https://learn.microsoft.com/en-us/windows/console/creating-a-pseudoconsole-session)
and [console handle documentation](https://learn.microsoft.com/en-us/windows/console/console-handles)
describe the handle roles. [GetConsoleMode](https://learn.microsoft.com/en-us/windows/console/getconsolemode)
reads the mode of a console input or screen buffer.

The OrkWorks sidecar lockfile at repository commit
`0667d4f6998e9306125f301fa647d42745149bca` pins the crates.io
`portable-pty` `0.8.1` package with SHA-256
`806ee80c2a03dbe1a9fb9534f8d19e4c0546b790cde8fd1fea9d6390644cb0be`.
Its `src/win/conpty.rs` opens the same host and child pipe directions.
The sidecar takes its reader and writer through `MasterPty`. This fixture
exercises the underlying Windows transport directly.

| Step | Child input mode | Host input-write query | Host output-read query | Ordinary input control |
| --- | --- | --- | --- | --- |
| Raw input | `0x1f1`, line and echo bits clear | Error 6 | Error 6 | `R` arrived without a carriage return. |
| After the child enables line input and echo | `0x1f7`, both bits set | Error 6 | Error 6 | The witness echoed while `ReadConsoleA` waited. The child read the exact line after a carriage return. |

In this fixture, raw input means line input and echo are disabled. The probe
leaves other console mode bits as inherited.

The host sent only the ordinary input controls. The child exited successfully
and the fixture drained its output to `ERROR_BROKEN_PIPE`, the documented
result when the writer closes an anonymous pipe.
[ReadFile](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-readfile)

## Reproduce

From the repository root in PowerShell with the Visual Studio x64 C++ tools
on `PATH`, build and run the owned fixture in a fresh temporary directory.
The host assigns its child to a kill-on-close job at process creation. The launcher
enforces a 35-second outer limit.

```powershell
$source = (Resolve-Path 'scripts/qualification/windows-conpty-input-mode.cpp').Path
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('orkworks-conpty-mode-' + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $scratch | Out-Null
Push-Location $scratch
try {
    cl /std:c++17 /EHsc /W4 /WX /O2 /MT $source /Fe:conpty-mode.exe
    if ($LASTEXITCODE -ne 0) { throw 'Fixture compilation failed' }
    $proc = Start-Process -FilePath (Join-Path $scratch 'conpty-mode.exe') -WindowStyle Hidden `
        -PassThru -RedirectStandardOutput 'fixture.out' -RedirectStandardError 'fixture.err'
    $null = $proc.Handle
    if (-not $proc.WaitForExit(35000)) {
        $proc.Kill()
        $proc.WaitForExit()
        throw 'Fixture exceeded its deadline'
    }
    $output = Get-Content 'fixture.out'
    $output
    Get-Content 'fixture.err'
    if ($proc.ExitCode -ne 0 -or $output -notcontains 'PASS') { throw 'Fixture failed' }
} finally {
    Pop-Location
}
```

Recorded build uses MSVC `19.52.37029` x64 and linker `14.52.37029.0`.
SHA-256 values for the recorded source and compiled fixture are
`1d2647a8d9202f5a1e14759e07918cd6654dbc16b3922a727ff90dbe49bcd947` and
`8df3a82c0c535c20a5d6a01c566e9388580298c8f6301d6758975a0bfbb46c93`.

## Negative controls

The two fault-injection runs used separate temporary copies of the fixture
source. For each control, apply only its change and rebuild with the command
above. Both modified executables should exit with code 2.

- For the wrong-mode control, change `original & ~line_echo` to
  `original | line_echo` in the first `SetConsoleMode` call. The child
  reports `unexpected child input mode failed` before the host sends input.
- For the output-read control, use a local `HANDLE read_from = host_output`
  in the output thread and pass it to `ReadFile` in place of `host_output`.
  After appending a chunk that makes `OW_LINE_ORDINARY_INPUT_OK` visible in
  `output`, set `read_from` to `INVALID_HANDLE_VALUE` before notifying the
  host. The next read fails and the revised probe reports
  `output ReadFile failed (6)`.

## Qualification boundary

The measured host pipe query cannot supply ADR 0128's dispatch-time
check. An unavailable check drops the reply. A Windows managed path would
need reviewed evidence for how it obtains the live input mode and bounds a
single write through backpressure, cancellation and child exit. The current
Windows path uses the existing xterm reply behavior.