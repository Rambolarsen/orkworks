$ErrorActionPreference = 'Stop'
$guest = Join-Path $PSScriptRoot 'ntfs_hosted_guest.ps1'
if (-not (Test-Path -LiteralPath $guest)) { throw 'The Windows guest bootstrap is missing' }
. $guest

function Assert-Rejected([scriptblock]$Action, [string]$Message) {
    try { & $Action; throw 'unsafe input was accepted' }
    catch { if ($_.Exception.Message -notlike "*$Message*") { throw } }
}

$disk = [pscustomobject]@{
    Number = 4; SerialNumber = 'OW0123456789abcdef '; Size = 1GB; BusType = 'SATA'
    IsSystem = $false; IsBoot = $false; IsOffline = $false; IsReadOnly = $false
    PartitionStyle = 'RAW'; NumberOfPartitions = 0; OperationalStatus = 'Online'
}
$config = [pscustomobject]@{ nonce = 'a' * 32; serial = 'OW0123456789abcdef'; mode = 'publish'; size = 1GB }
Assert-BootConfig $config
if ((Select-FixtureDisk @($disk) $config).Number -ne 4) { throw 'expected the exact scratch disk' }
Assert-NewFixtureDisk $disk $false

Assert-Rejected { Select-FixtureDisk @($disk, $disk) $config } 'unique'
foreach ($field in 'IsBoot', 'IsSystem', 'IsOffline', 'IsReadOnly') {
    $changed = $disk.PSObject.Copy()
    $changed.$field = $true
    Assert-Rejected { Select-FixtureDisk @($changed) $config } 'online writable'
}
$wrongSize = $disk.PSObject.Copy()
$wrongSize.Size = 2GB
Assert-Rejected { Select-FixtureDisk @($wrongSize) $config } '1 GiB'
$wrongSerial = $disk.PSObject.Copy()
$wrongSerial.SerialNumber = 'ow0123456789abcdef'
Assert-Rejected { Select-FixtureDisk @($wrongSerial) $config } 'unique'

Assert-Rejected { Assert-NewFixtureDisk $disk $true } 'drive R'
$existing = $disk.PSObject.Copy()
$existing.PartitionStyle = 'MBR'
$existing.NumberOfPartitions = 1
Assert-Rejected { Assert-NewFixtureDisk $existing $false } 'blank RAW'
$invalid = $config.PSObject.Copy()
$invalid.mode = 'power-cut'
Assert-Rejected { Assert-BootConfig $invalid } 'config'
