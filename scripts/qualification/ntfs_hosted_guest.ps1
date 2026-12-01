# Run only as SYSTEM from the provisioned guest's startup task.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Assert-BootConfig($Config) {
    if ($null -eq $Config -or $Config -isnot [pscustomobject] -or
        @($Config.PSObject.Properties).Count -ne 4 -or
        @('nonce', 'serial', 'mode', 'size' | Where-Object {
            $_ -cnotin $Config.PSObject.Properties.Name
        }).Count -ne 0 -or
        $Config.nonce -isnot [string] -or $Config.nonce -cnotmatch '\A[A-Za-z0-9-]{1,64}\z' -or
        $Config.serial -isnot [string] -or $Config.serial -cnotmatch '\AOW[0-9a-f]{16}\z' -or
        $Config.mode -isnot [string] -or $Config.mode -cnotin @('publish', 'recover', 'exfat') -or
        $Config.size -isnot [int] -or $Config.size -ne 1GB) {
        throw 'Invalid hosted NTFS boot config'
    }
}

function Select-FixtureDisk($Disks, $Config) {
    $matches = @($Disks | Where-Object { ([string]$_.SerialNumber).Trim() -ceq $Config.serial })
    if ($matches.Count -ne 1) { throw 'Expected one unique witnessed scratch serial' }
    $disk = $matches[0]
    if ($disk.Size -ne $Config.size) { throw 'Expected the witnessed 1 GiB scratch disk' }
    if ($disk.BusType -notin @('SATA', 'ATA') -or $disk.Number -lt 0 -or
        $disk.IsSystem -ne $false -or $disk.IsBoot -ne $false -or
        $disk.IsOffline -ne $false -or $disk.IsReadOnly -ne $false -or
        @($disk.OperationalStatus).Count -ne 1 -or $disk.OperationalStatus -ne 'Online') {
        throw 'Expected an online writable SATA data disk outside the boot and system disks'
    }
    return $disk
}

function Assert-NewFixtureDisk($Disk, [bool]$DriveInUse) {
    if ($Disk.PartitionStyle -ne 'RAW' -or $Disk.NumberOfPartitions -ne 0) {
        throw 'New fixture requires a blank RAW witnessed disk'
    }
    if ($DriveInUse) { throw 'Fixture drive R is already assigned' }
}

function Get-FixtureConfig {
    $files = @(Get-CimInstance Win32_CDROMDrive | Where-Object {
        $_.Drive -match '^[A-Z]:$' -and $_.MediaLoaded
    } | ForEach-Object {
        $file = Join-Path ($_.Drive + '\') 'OrkWorksNtfsBoot.json'
        if (Test-Path -LiteralPath $file -PathType Leaf) { Get-Item -LiteralPath $file }
    })
    if ($files.Count -eq 0) { return }
    if ($files.Count -ne 1 -or $files[0].Length -gt 1024) { throw 'Invalid fixture config media' }
    $config = Get-Content -LiteralPath $files[0].FullName -Raw -Encoding UTF8 | ConvertFrom-Json
    Assert-BootConfig $config
    return $config
}

function Get-FixturePartition($Disk) {
    if ($Disk.PartitionStyle -ne 'MBR' -or $Disk.NumberOfPartitions -ne 1) {
        throw 'Fixture expects one basic MBR data partition'
    }
    $partitions = @(Get-Partition -DiskNumber $Disk.Number)
    if ($partitions.Count -ne 1) { throw 'Expected one partition on the witnessed disk' }
    $partition = $partitions[0]
    if ($partition.DiskNumber -ne $Disk.Number -or $partition.DriveLetter -ne 'R' -or
        $partition.MbrType -ne 7 -or $partition.IsActive -ne $false -or
        $partition.IsSystem -ne $false -or $partition.IsBoot -ne $false -or
        $partition.IsHidden -ne $false -or $partition.IsOffline -ne $false -or
        $partition.IsReadOnly -ne $false -or $partition.IsShadowCopy -ne $false -or
        $partition.Offset -lt 1MB -or $partition.Size -lt 1000MB -or
        ($partition.Offset + $partition.Size) -gt $Disk.Size) {
        throw 'Unsafe physical layout on the witnessed fixture partition'
    }
    $letter = @(Get-Partition -DriveLetter R)
    if ($letter.Count -ne 1 -or $letter[0].DiskNumber -ne $Disk.Number -or
        $letter[0].PartitionNumber -ne $partition.PartitionNumber) {
        throw 'Drive R is not bound to the witnessed partition'
    }
    return $partition
}

function Assert-FixtureCustody([string]$Path, [string]$UserSid, [string]$Mask, [bool]$Setup) {
    $item = Get-Item -LiteralPath $Path
    if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Expected a normal fixture custody directory'
    }
    $sections = [System.Security.AccessControl.AccessControlSections]'Access, Owner'
    $expected = [System.Security.AccessControl.DirectorySecurity]::new()
    $expected.SetSecurityDescriptorSddlForm("O:SYD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;$Mask;;;$UserSid)", $sections)
    if ($Setup) { Set-Acl -LiteralPath $Path -AclObject $expected }
    $actual = Get-Acl -LiteralPath $Path
    $descriptor = [Security.AccessControl.RawSecurityDescriptor]::new($actual.GetSecurityDescriptorBinaryForm(), 0)
    $required = [Security.AccessControl.ControlFlags]'DiscretionaryAclPresent, DiscretionaryAclProtected'
    $expectedMasks = @{ 'S-1-5-18' = 0x1f01ff; 'S-1-5-32-544' = 0x1f01ff }
    $expectedMasks[$UserSid] = [Convert]::ToInt32($Mask.Substring(2), 16)
    if ($descriptor.Owner.Value -cne 'S-1-5-18' -or
        ($descriptor.ControlFlags -band $required) -ne $required -or
        $null -eq $descriptor.DiscretionaryAcl -or $descriptor.DiscretionaryAcl.Count -ne $expectedMasks.Count) {
        throw 'Unexpected fixture directory owner or DACL'
    }
    foreach ($ace in $descriptor.DiscretionaryAcl) {
        if ($ace.AceType -ne 'AccessAllowed' -or $ace.AceFlags -ne 'None' -or
            $expectedMasks[$ace.SecurityIdentifier.Value] -ne $ace.AccessMask) {
            throw 'Unexpected fixture directory access entry'
        }
        $expectedMasks.Remove($ace.SecurityIdentifier.Value)
    }
}

function Get-FixtureWriteCache([int]$Number) {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

public static class OrkWorksFixtureStorage {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFile(
        string name, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool DeviceIoControl(
        SafeFileHandle handle, uint code, byte[] input, uint inputSize, [Out] byte[] output,
        uint outputSize, out uint bytes, IntPtr overlapped);

    public static int[] WriteCache(int diskNumber) {
        using (var disk = CreateFile(@"\\.\PhysicalDrive" + diskNumber, 0, 3, IntPtr.Zero, 3, 0, IntPtr.Zero)) {
            if (disk.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error());
            // STORAGE_PROPERTY_QUERY: StorageDeviceWriteCacheProperty, PropertyStandardQuery.
            byte[] query = {4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0};
            byte[] result = new byte[28]; // STORAGE_WRITE_CACHE_PROPERTY
            uint size;
            if (!DeviceIoControl(disk, 0x002D1400, query, (uint)query.Length,
                    result, (uint)result.Length, out size, IntPtr.Zero))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            if (size != result.Length || BitConverter.ToUInt32(result, 0) != result.Length ||
                    BitConverter.ToUInt32(result, 4) != result.Length)
                throw new InvalidOperationException("Unexpected storage write-cache descriptor size");
            return new[] {BitConverter.ToInt32(result, 8), BitConverter.ToInt32(result, 12),
                BitConverter.ToInt32(result, 20), (int)result[24]};
        }
    }
}
'@
    $cache = [OrkWorksFixtureStorage]::WriteCache($Number)
    if ($cache[0] -notin @(1, 2, 3) -or $cache[1] -notin @(1, 2) -or
        $cache[2] -notin @(0, 1, 2) -or $cache[3] -ne 1) {
        throw 'Scratch write-cache state or flush support could not be verified'
    }
    return @{
        type = @('unknown', 'none', 'write-back', 'write-through')[$cache[0]]
        enabled = ($cache[1] -eq 2)
        flushSupported = ($cache[3] -eq 1)
    }
}

function Start-FixtureGuest {
    $config = Get-FixtureConfig
    if ($null -eq $config) { return }
    if ([Security.Principal.WindowsIdentity]::GetCurrent().User.Value -ne 'S-1-5-18') {
        throw 'Fixture bootstrap must run as SYSTEM'
    }

    $user = Get-LocalUser -Name OrkFixture
    $admin = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-544')
    if (-not $user.Enabled -or $user.PrincipalSource -ne 'Local' -or
        @((Get-LocalGroupMember -SID $admin).SID.Value) -contains $user.SID.Value) {
        throw 'Expected the ordinary local OrkFixture account'
    }

    $disk = Select-FixtureDisk @(Get-Disk) $config
    $writeCache = Get-FixtureWriteCache $disk.Number
    $setup = $config.mode -ne 'recover'
    $filesystem = if ($config.mode -eq 'exfat') { 'exFAT' } else { 'NTFS' }
    if ($setup) {
        $driveInUse = @(Get-CimInstance Win32_LogicalDisk -Filter "DeviceID='R:'").Count -ne 0
        $disk = Select-FixtureDisk @(Get-Disk) $config
        Assert-NewFixtureDisk $disk $driveInUse
        Initialize-Disk -InputObject $disk -PartitionStyle MBR -Confirm:$false
        $disk = Select-FixtureDisk @(Get-Disk) $config
        if ($disk.PartitionStyle -ne 'MBR' -or $disk.NumberOfPartitions -ne 0) {
            throw 'Expected the newly initialized empty MBR disk'
        }
        New-Partition -InputObject $disk -UseMaximumSize -MbrType IFS -DriveLetter R | Out-Null
    }
    $disk = Select-FixtureDisk @(Get-Disk) $config
    $partition = Get-FixturePartition $disk
    if ($setup) {
        Format-Volume -Partition $partition -FileSystem $filesystem -Confirm:$false | Out-Null
        $disk = Select-FixtureDisk @(Get-Disk) $config
        $partition = Get-FixturePartition $disk
    }
    $volumes = @(Get-Volume -Partition $partition)
    if ($volumes.Count -ne 1 -or $volumes[0].DriveLetter -ne 'R' -or
        $volumes[0].DriveType -ne 'Fixed' -or $volumes[0].FileSystem -cne $filesystem -or
        $volumes[0].Path -notmatch '\A\\\\\?\\Volume\{[0-9a-f-]{36}\}\\\z') {
        throw 'Fixture drive R must identify the exact fixed scratch filesystem'
    }

    $anchor = 'R:\OrkWorksNtfs'
    if ($config.mode -ne 'exfat') { Assert-FixtureCustody 'R:\' $user.SID.Value '0x120089' $setup }
    if ($setup) { New-Item -Path $anchor -ItemType Directory | Out-Null }
    if ($config.mode -ne 'exfat') {
        # FILE_GENERIC_READ plus creating a child directory, with no DELETE or WRITE_DAC.
        Assert-FixtureCustody $anchor $user.SID.Value '0x12008d' $setup
    }

    $result = @{
        nonce = $config.nonce; serial = $config.serial; mode = $config.mode;
        filesystem = $filesystem; volumePath = $volumes[0].Path;
        userSid = $user.SID.Value; writeCache = $writeCache
    }
    $witness = Join-Path $PSScriptRoot 'witness.json'
    [IO.File]::WriteAllText($witness, ($result | ConvertTo-Json -Compress), [Text.UTF8Encoding]::new($false))

    # Provisioning registers the on-demand task under the ordinary user's Limited S4U token.
    Start-ScheduledTask -TaskName 'OrkWorksNtfsFixture'
}

if ($MyInvocation.InvocationName -ne '.') { Start-FixtureGuest }
