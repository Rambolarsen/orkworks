$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/claude-guest-isolation.ps1"

function Assert-Equal($Expected, $Actual, [string]$Label) {
    if ($Expected -cne $Actual) {
        throw "$Label expected $Expected, observed $Actual"
    }
}

$addresses = @(
    [pscustomobject]@{ IPAddress = '127.0.0.1'; InterfaceIndex = 1 }
    [pscustomobject]@{ IPAddress = '::1'; InterfaceIndex = 1 }
)
$loopbackRoutes = @(
    [pscustomobject]@{ InterfaceIndex = 1; DestinationPrefix = '127.0.0.1/32' }
    [pscustomobject]@{ InterfaceIndex = 1; DestinationPrefix = '::1/128' }
)
$counts = Measure-GuestTopology -Addresses $addresses -Adapters @() -Routes $loopbackRoutes
Assert-Equal 0 $counts.activeAdapters 'loopback-only active adapters'
Assert-Equal 0 $counts.externalRoutes 'loopback-only routes'

$active = [pscustomobject]@{ InterfaceIndex = 9; Status = 'Up' }
$down = [pscustomobject]@{ InterfaceIndex = 8; Status = 'Disabled' }
$external = [pscustomobject]@{ InterfaceIndex = 9; DestinationPrefix = '::/0' }
$counts = Measure-GuestTopology -Addresses $addresses -Adapters @($active, $down) -Routes ($loopbackRoutes + $external)
Assert-Equal 1 $counts.activeAdapters 'one unexpected active adapter'
Assert-Equal 1 $counts.externalRoutes 'non-loopback IPv6 path'

$bogus = @(
    [pscustomobject]@{ InterfaceIndex = 1; DestinationPrefix = '198.51.100.0/24' }
    [pscustomobject]@{ InterfaceIndex = 1 }
)
$counts = Measure-GuestTopology -Addresses $addresses -Adapters @() -Routes ($loopbackRoutes + $bogus)
Assert-Equal 2 $counts.externalRoutes 'unexpected and incomplete loopback-index routes'

$refused = $false
try {
    Measure-GuestTopology -Addresses @($addresses[0]) -Adapters @() -Routes @() | Out-Null
} catch {
    $refused = $true
}
Assert-Equal $true $refused 'missing IPv6 loopback witness'

$refused = $false
try {
    Get-CanaryOutcome -Address '127.0.0.1' -Port 12345 | Out-Null
} catch {
    $refused = $true
}
Assert-Equal $true $refused 'loopback canary must be refused'
$refused = $false
try {
    Get-CanaryOutcome -Address '192.0.2.1' -Port 12345 | Out-Null
} catch {
    $refused = $true
}
Assert-Equal $true $refused 'external canary must be refused without dialing'
Assert-Equal $true (Test-GuestLoopback -Challenge ('ab' * 16)) 'actual challenge echo'
Write-Output 'Guest topology and harmless loopback checks passed.'
