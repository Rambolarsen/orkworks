# Windows PowerShell 5.1. Invoked inside the disposable guest by Autounattend.xml.
param(
    [Parameter(Mandatory)]
    [ValidateSet('Stage', 'Complete', 'Probe', 'Boot')]
    [string]$Phase
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$root = 'C:\OrkWorksNtfs'
$system32 = "$env:SystemRoot\System32"
$powershell = "$system32\WindowsPowerShell\v1.0\powershell.exe"
$python = Join-Path $root 'Python\python.exe'
$setupTask = 'OrkWorksNtfsInstall'
$setupState = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Setup\State'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$systemSid = [Security.Principal.SecurityIdentifier]::new('S-1-5-18')
$adminSid = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-544')
$usersSid = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-545')

function Get-MarkedOpticalDrives([string]$Marker) {
    Get-CimInstance Win32_CDROMDrive | Where-Object {
        $_.MediaLoaded -and $_.Drive -match '^[A-Z]:$' -and
            (Test-Path -LiteralPath "$($_.Drive)\$Marker" -PathType Leaf)
    }
}

function New-PowerShellTaskAction([string]$Script, [string]$Arguments) {
    New-ScheduledTaskAction -Execute $powershell -WorkingDirectory $root -Argument (
        "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File $Script $Arguments"
    )
}

function Add-SourceAccess($Acl, $Sid, $Rights) {
    $rule = [Security.AccessControl.FileSystemAccessRule]::new(
        $Sid, $Rights, 'ContainerInherit,ObjectInherit', 'None', 'Allow'
    )
    $Acl.AddAccessRule($rule)
}

function Enable-FixtureBatchLogon([Security.Principal.SecurityIdentifier]$Sid) {
    # Preserve the guest's default holders of this right and add only the fixture SID.
    $directory = New-Item -ItemType Directory -Path (Join-Path $root 'Policy')
    $policy = Join-Path $directory.FullName 'rights.inf'
    $database = Join-Path $directory.FullName 'rights.sdb'
    try {
        & "$system32\secedit.exe" /export /cfg $policy /areas USER_RIGHTS /quiet
        if ($LASTEXITCODE -ne 0) { throw 'Cannot export guest batch-logon policy.' }
        $setting = Select-String -LiteralPath $policy -Pattern '^SeBatchLogonRight\s*=\s*(.*)$'
        $accounts = @()
        if ($setting) {
            $accounts = @($setting.Matches[0].Groups[1].Value -split ',' | ForEach-Object { $_.Trim() })
        }
        $accounts = ($accounts + "*$($Sid.Value)") | Where-Object { $_ } | Select-Object -Unique
        @(
            '[Unicode]'
            'Unicode=yes'
            '[Version]'
            'signature="$CHICAGO$"'
            'Revision=1'
            '[Privilege Rights]'
            "SeBatchLogonRight = $($accounts -join ',')"
        ) | Set-Content -LiteralPath $policy -Encoding Unicode
        & "$system32\secedit.exe" /configure /db $database /cfg $policy /overwrite /areas USER_RIGHTS /quiet
        if ($LASTEXITCODE -ne 0) { throw 'Cannot assign guest batch-logon right.' }
    } finally {
        Remove-Item -LiteralPath $directory.FullName -Recurse -Force
    }
}

if ($Phase -eq 'Probe') {
    $principal = [Security.Principal.WindowsPrincipal]::new($identity)
    if ($identity.Name -cne "$env:COMPUTERNAME\OrkFixture" -or $principal.IsInRole($adminSid)) {
        throw 'Guest fixture probe did not run as the ordinary local user.'
    }
    $probeFile = Join-Path $root 'probe-write-denied'
    try {
        $stream = [IO.File]::Open($probeFile, 'CreateNew', 'Write')
        $stream.Dispose()
        throw 'The ordinary fixture user can write to the protected source directory.'
    } catch [UnauthorizedAccessException] {
        # The ordinary task must be able to read and execute the source without writing to it.
    }
    & $python -I -B -c 'import ctypes, json, pathlib, sys; assert sys.version_info[:3] == (3, 14, 10); assert sys.maxsize > 2**32'
    exit $LASTEXITCODE
}

if (-not $identity.IsSystem -or $env:SystemDrive -ne 'C:') {
    throw 'Hosted NTFS setup requires LocalSystem on the isolated guest.'
}

if ($Phase -eq 'Boot') {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        $media = @(Get-MarkedOpticalDrives 'OrkWorksNtfsBoot.json')
        if ($media.Count -gt 0) { break }
        Start-Sleep -Seconds 1
    } while ($timer.Elapsed.TotalSeconds -lt 15)
    if ($media.Count -eq 0) { return }
    if ($media.Count -ne 1 -or $env:COMPUTERNAME -ne 'ORKNTFS') {
        throw 'Ambiguous fixture boot media or unexpected guest.'
    }
    & (Join-Path $root 'ntfs_hosted_guest.ps1')
    return
}

$installMedia = @(Get-MarkedOpticalDrives 'OrkWorksNtfsInstall.txt')
if ($installMedia.Count -ne 1) { throw 'Expected one read-only provisioning disc.' }
$installRoot = "$($installMedia[0].Drive)\"
$setupScript = Join-Path $root 'ntfs_hosted_setup.ps1'
$system = New-ScheduledTaskPrincipal -UserId $systemSid.Value -LogonType ServiceAccount -RunLevel Highest

if ($Phase -eq 'Stage') {
    if ($PSCommandPath -ne (Join-Path $installRoot 'ntfs_hosted_setup.ps1') -or (Test-Path -LiteralPath $root)) {
        throw 'Unexpected provisioning script location or pre-existing destination.'
    }
    $edition = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
    if ($edition.EditionID -ne 'EnterpriseEval' -or $edition.CurrentBuildNumber -ne '26300') {
        throw 'Expected the pinned Enterprise Evaluation guest build.'
    }
    $acl = [Security.AccessControl.DirectorySecurity]::new()
    $acl.SetAccessRuleProtection($true, $false)
    $acl.SetOwner($systemSid)
    Add-SourceAccess $acl $systemSid 'FullControl'
    Add-SourceAccess $acl $adminSid 'FullControl'
    [IO.Directory]::CreateDirectory($root, $acl) | Out-Null
    $files = @(
        'ntfs_hosted_setup.ps1'
        'ntfs_hosted_guest.ps1'
        'ntfs_hosted_guest.py'
        'ntfs_hosted_wire.py'
        'ntfs_registry_durability.py'
        'ntfs_registry_durability_acl.py'
        'Python'
    )
    foreach ($file in $files) {
        Copy-Item -LiteralPath (Join-Path $installRoot $file) -Destination $root -Recurse -Force
    }
    $triggers = @(
        New-ScheduledTaskTrigger -Once -At ((Get-Date).AddSeconds(20))
        New-ScheduledTaskTrigger -AtStartup
    )
    $action = New-PowerShellTaskAction $setupScript '-Phase Complete'
    $settings = New-ScheduledTaskSettingsSet -StartWhenAvailable -ExecutionTimeLimit (New-TimeSpan -Minutes 12)
    Register-ScheduledTask -TaskName $setupTask -Action $action -Principal $system -Trigger $triggers -Settings $settings |
        Out-Null
    return
}

if ($PSCommandPath -ne $setupScript) { throw 'Finalization requires the protected copy of the setup script.' }

# Let Windows Setup finish before deleting its cached answer or powering down.
$timer = [Diagnostics.Stopwatch]::StartNew()
do {
    $state = (Get-ItemProperty -LiteralPath $setupState -Name ImageState).ImageState
    $configuration = Get-Item -LiteralPath 'HKLM:\SYSTEM\Setup'
    if ($state -eq 'IMAGE_STATE_COMPLETE' -and $configuration.GetValue('SystemSetupInProgress', 0) -eq 0 -and
        $configuration.GetValue('OOBEInProgress', 0) -eq 0) { break }
    if ($timer.Elapsed.TotalMinutes -ge 10) { throw 'Guest setup or OOBE did not complete.' }
    Start-Sleep -Seconds 2
} while ($true)

if ($env:COMPUTERNAME -ne 'ORKNTFS') { throw 'Unexpected guest computer name.' }
$user = Get-LocalUser -Name 'OrkFixture'
$ordinary = Get-LocalGroupMember -SID $usersSid | Where-Object { $_.SID -eq $user.SID }
$elevated = Get-LocalGroupMember -SID $adminSid | Where-Object { $_.SID -eq $user.SID }
if ($user.Name -cne 'OrkFixture' -or $user.PrincipalSource -ne 'Local' -or
    -not $user.Enabled -or -not $ordinary -or $elevated) {
    throw 'Expected one enabled ordinary local OrkFixture account.'
}

Enable-FixtureBatchLogon $user.SID
$acl = Get-Acl -LiteralPath $root
Add-SourceAccess $acl $user.SID 'ReadAndExecute'
Set-Acl -LiteralPath $root -AclObject $acl

$fixture = New-ScheduledTaskPrincipal -UserId $user.SID.Value -LogonType S4U -RunLevel Limited
$probeTask = 'OrkWorksNtfsInstallProbe'
$probeAction = New-PowerShellTaskAction $setupScript '-Phase Probe'
Register-ScheduledTask -TaskName $probeTask -Action $probeAction -Principal $fixture | Out-Null
try {
    $previousRun = (Get-ScheduledTaskInfo -TaskName $probeTask).LastRunTime
    Start-ScheduledTask -TaskName $probeTask
    $timer.Restart()
    do {
        Start-Sleep -Seconds 1
        $task = Get-ScheduledTask -TaskName $probeTask
        $result = Get-ScheduledTaskInfo -TaskName $probeTask
        if ($timer.Elapsed.TotalSeconds -ge 60) { throw 'Ordinary guest task probe timed out.' }
    } until ($result.LastRunTime -ne $previousRun -and $task.State -eq 'Ready')
    if ($result.LastTaskResult -ne 0) { throw 'Ordinary guest task probe failed.' }
} finally {
    Unregister-ScheduledTask -TaskName $probeTask -Confirm:$false
}

$fixtureAction = New-ScheduledTaskAction -Execute $python -WorkingDirectory $root -Argument (
    '-I -B C:\OrkWorksNtfs\ntfs_hosted_guest.py'
)
Register-ScheduledTask -TaskName 'OrkWorksNtfsFixture' -Action $fixtureAction -Principal $fixture | Out-Null
$bootAction = New-PowerShellTaskAction $setupScript '-Phase Boot'
$bootTrigger = New-ScheduledTaskTrigger -AtStartup
Register-ScheduledTask -TaskName 'OrkWorksNtfsBoot' -Action $bootAction -Principal $system -Trigger $bootTrigger |
    Out-Null

& "$system32\powercfg.exe" /hibernate off
if ($LASTEXITCODE -ne 0) { throw 'Cannot disable Windows hibernation and Fast Startup.' }
foreach ($power in 'ac', 'dc') {
    & "$system32\powercfg.exe" "/set${power}valueindex" SCHEME_CURRENT SUB_BUTTONS PBUTTONACTION 3
    if ($LASTEXITCODE -ne 0) { throw 'Cannot configure orderly guest ACPI shutdown.' }
}
& "$system32\powercfg.exe" /setactive SCHEME_CURRENT
if ($LASTEXITCODE -ne 0) { throw 'Cannot apply guest power scheme.' }

foreach ($answer in 'Panther\Unattend.xml', 'Panther\Autounattend.xml') {
    $path = Join-Path $env:WINDIR $answer
    if (Test-Path -LiteralPath $path -PathType Leaf) {
        Remove-Item -LiteralPath $path -Force
    }
}
Unregister-ScheduledTask -TaskName $setupTask -Confirm:$false

$serial = [IO.Ports.SerialPort]::new('COM1', 115200, 'None', 8, 'One')
try {
    $serial.WriteTimeout = 3000
    $serial.Open()
    $serial.WriteLine('ORKWORKS_NTFS_INSTALLED')
    $serial.BaseStream.Flush()
} finally {
    $serial.Dispose()
}
& "$system32\shutdown.exe" /s /t 0
if ($LASTEXITCODE -ne 0) { throw 'Cannot request orderly guest shutdown.' }
