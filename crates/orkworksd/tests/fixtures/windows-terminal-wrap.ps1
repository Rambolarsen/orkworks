param([switch]$HoldOpen)

$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

public static class TerminalWrapFixture
{
    [DllImport("kernel32.dll", ExactSpelling = true, CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(string name, uint access, uint share,
        IntPtr security, uint disposition, uint attributes, IntPtr template);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetConsoleMode(SafeFileHandle handle, out uint mode);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetConsoleMode(SafeFileHandle handle, uint mode);

    [DllImport("kernel32.dll", ExactSpelling = true, CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool WriteConsoleW(SafeFileHandle handle, string text, uint count,
        out uint written, IntPtr reserved);

    public static void Write(string text)
    {
        const uint processedOutput = 0x1;
        const uint virtualTerminalProcessing = 0x4;
        const uint readWrite = 0xc0000000;
        const uint shareReadWrite = 3;
        const uint openExisting = 3;
        // The native launcher supplies an attached console, with invalid standard handles.
        using (var output = CreateFileW("CONOUT$", readWrite, shareReadWrite,
            IntPtr.Zero, openExisting, 0, IntPtr.Zero))
        {
            if (output.IsInvalid)
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Open CONOUT$");

            uint mode;
            if (!GetConsoleMode(output, out mode))
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Read console output mode");
            if (!SetConsoleMode(output, mode | processedOutput | virtualTerminalProcessing))
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Enable VT output");

            uint written;
            if (!WriteConsoleW(output, text, (uint)text.Length, out written, IntPtr.Zero))
                throw new Win32Exception(Marshal.GetLastWin32Error(), "Write fixture payload");
            if (written != text.Length)
                throw new InvalidOperationException("Incomplete console payload");
        }
    }
}
'@

$directory = [Environment]::CurrentDirectory
$payload = [IO.File]::ReadAllText([IO.Path]::Combine($directory, 'wrap-payload.txt'))
[TerminalWrapFixture]::Write($payload)

if ($HoldOpen) {
    $release = [IO.Path]::Combine($directory, 'allow-exit')
    $wait = [Diagnostics.Stopwatch]::StartNew()
    while (![IO.File]::Exists($release)) {
        if ($wait.Elapsed.TotalSeconds -ge 8) { throw 'The hard-wrap fixture was not released' }
        Start-Sleep -Milliseconds 20
    }
}
