$ErrorActionPreference = 'Stop'
$os = Get-CimInstance Win32_OperatingSystem
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
Write-Host "$($os.Caption), build $($os.BuildNumber), CPU architecture $($cpu.Architecture)"
if ($os.Caption -notlike '*Windows 11*' -or $cpu.Architecture -ne 9) {
    throw 'Expected a Windows 11 x64 guest'
}
$env:PATH = "$PSScriptRoot;$env:PATH"
$env:GITHUB_ACTIONS = 'true'
$env:RUNNER_TEMP = Join-Path $env:TEMP 'orkworks-appx-vm'
New-Item -Path $env:RUNNER_TEMP -ItemType Directory | Out-Null
& "$PSScriptRoot/windows-appx-test.ps1" -PackageDirectory $PSScriptRoot
