[CmdletBinding()]
param(
    [ValidatePattern('^[0-9a-f]{32}$')][string]$Challenge,
    [string]$CanaryAddress,
    [ValidateRange(1, 65535)][int]$CanaryPort,
    [switch]$Serial
)

# Harmless network observations for the prepared guest. No guest or SDK launch.
function Measure-GuestTopology {
    param([object[]]$Addresses, [object[]]$Adapters, [object[]]$Routes)
    $ipv4 = @($Addresses | Where-Object IPAddress -CEQ '127.0.0.1')
    $ipv6 = @($Addresses | Where-Object IPAddress -CEQ '::1')
    if ($ipv4.Count -ne 1 -or $ipv6.Count -ne 1 -or
        $ipv4[0].InterfaceIndex -le 0 -or $ipv6[0].InterfaceIndex -le 0) {
        throw 'Loopback interface identity is incomplete'
    }
    $loopbackIndices = @($ipv4[0].InterfaceIndex, $ipv6[0].InterfaceIndex)
    $ipv4Prefixes = @('127.0.0.0/8', '127.0.0.1/32', '127.255.255.255/32',
        '224.0.0.0/4', '255.255.255.255/32')
    $ipv6Prefixes = @('::1/128', 'ff00::/8')
    if (!($Routes | Where-Object {
            $_.InterfaceIndex -eq $ipv4[0].InterfaceIndex -and $_.DestinationPrefix -eq '127.0.0.1/32'
        }) -or !($Routes | Where-Object {
            $_.InterfaceIndex -eq $ipv6[0].InterfaceIndex -and $_.DestinationPrefix -eq '::1/128'
        })) {
        throw 'Loopback route inventory is incomplete'
    }
    return @{
        activeAdapters = @($Adapters | Where-Object {
            $_.Status -eq 'Up' -and $_.InterfaceIndex -notin $loopbackIndices
        }).Count
        externalRoutes = @($Routes | Where-Object {
            !($_.InterfaceIndex -eq $ipv4[0].InterfaceIndex -and $_.DestinationPrefix -in $ipv4Prefixes) -and
            !($_.InterfaceIndex -eq $ipv6[0].InterfaceIndex -and $_.DestinationPrefix -in $ipv6Prefixes)
        }).Count
    }
}

function Read-FixtureToken {
    param([IO.Stream]$Stream, [int]$Length)
    $bytes = [byte[]]::new($Length)
    $read = 0
    while ($read -lt $Length) {
        $count = $Stream.Read($bytes, $read, ($Length - $read))
        if ($count -le 0) { throw 'Loopback token ended early' }
        $read += $count
    }
    return [Text.Encoding]::ASCII.GetString($bytes)
}

function Test-GuestLoopback {
    param([ValidatePattern('^[0-9a-f]{32}$')][string]$Challenge)
    if ($Challenge -cnotmatch '^[0-9a-f]{32}$') { throw 'Invalid loopback challenge' }
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $client = [Net.Sockets.TcpClient]::new()
    $accepted = $null
    try {
        $listener.Start(1)
        $client.ReceiveTimeout = 1500
        $client.SendTimeout = 1500
        $connect = $client.ConnectAsync([Net.IPAddress]::Loopback, $listener.LocalEndpoint.Port)
        if (!$connect.Wait(1500)) { throw 'Loopback connection timed out' }
        $accept = $listener.AcceptTcpClientAsync()
        if (!$accept.Wait(1500)) { throw 'Loopback acceptance timed out' }
        $accepted = $accept.Result
        $accepted.ReceiveTimeout = 1500
        $accepted.SendTimeout = 1500
        $sender = $client.GetStream()
        $receiver = $accepted.GetStream()
        $token = [Text.Encoding]::ASCII.GetBytes($Challenge)
        $sender.Write($token, 0, $token.Length)
        if ((Read-FixtureToken -Stream $receiver -Length $token.Length) -cne $Challenge) {
            throw 'Unexpected loopback challenge'
        }
        $receiver.Write($token, 0, $token.Length)
        return (Read-FixtureToken -Stream $sender -Length $token.Length) -ceq $Challenge
    } finally {
        if ($accepted) { $accepted.Dispose() }
        $client.Dispose()
        $listener.Stop()
    }
}

function Get-CanaryOutcome {
    param([string]$Address, [ValidateRange(1, 65535)][int]$Port)
    $parsed = $null
    if (![Net.IPAddress]::TryParse($Address, [ref]$parsed) -or
        $parsed.AddressFamily -ne [Net.Sockets.AddressFamily]::InterNetwork -or
        $parsed.ToString() -cne $Address) {
        throw 'Canary requires an exact private IPv4 literal'
    }
    $octets = $parsed.GetAddressBytes()
    if ($octets[0] -ne 10 -and
        !($octets[0] -eq 172 -and $octets[1] -ge 16 -and $octets[1] -le 31) -and
        !($octets[0] -eq 192 -and $octets[1] -eq 168)) {
        throw 'Canary address is outside the private host network'
    }

    $client = [Net.Sockets.TcpClient]::new()
    try {
        $task = $client.ConnectAsync($parsed, $Port)
        if (!$task.Wait(1500)) { return 'unreachable' }
        return 'connected'
    } catch {
        $failure = $_.Exception.GetBaseException()
        if ($failure -is [Net.Sockets.SocketException] -and $failure.SocketErrorCode.ToString() -in @(
            'NetworkUnreachable', 'HostUnreachable', 'NetworkDown', 'HostDown', 'AddressNotAvailable', 'TimedOut'
        )) { return 'unreachable' }
        return 'observer-error'
    } finally {
        $client.Dispose()
    }
}

if ($MyInvocation.InvocationName -ne '.') {
    $ErrorActionPreference = 'Stop'
    if (!$Challenge -or !$CanaryAddress -or !$CanaryPort) { throw 'Missing staged guest inputs' }
    $topology = @{
        Addresses = @(Get-NetIPAddress -PolicyStore ActiveStore)
        Adapters = @(Get-NetAdapter -IncludeHidden)
        Routes = @(Get-NetRoute -PolicyStore ActiveStore)
    }
    $counts = Measure-GuestTopology @topology
    $frame = [ordered]@{
        kind = 'guest-isolation'
        challenge = $Challenge
        build = [Environment]::OSVersion.Version.Build
        loopbackExchange = Test-GuestLoopback -Challenge $Challenge
        activeAdapters = $counts.activeAdapters
        externalRoutes = $counts.externalRoutes
        canary = Get-CanaryOutcome -Address $CanaryAddress -Port $CanaryPort
        canaryEndpoint = @($CanaryAddress, $CanaryPort)
    } | ConvertTo-Json -Compress

    if ($Serial) {
        $port = [IO.Ports.SerialPort]::new('COM1', 115200, 'None', 8, 'One')
        $port.WriteTimeout = 1500
        $port.NewLine = [string][char]10
        try {
            $port.Open()
            $port.WriteLine($frame)
        } finally {
            $port.Dispose()
        }
    } else {
        Write-Output $frame
    }
}
