# Test-only fixture; the default Library mode has no runtime side effects.
param([ValidateSet('Library','Host','Guest')][string]$Mode = 'Library')
$ErrorActionPreference = 'Stop'

function Get-AhpPins {
    @{
        commit = 'fd90a6deb021003d28f232fd2199a70348aa3d28'
        image = 'mcr.microsoft.com/windows/servercore@sha256:e3945d74c66f90f05c156bf32ad22f6642f27166a090cbd45a2035aab054c83e'
        imageId = 'sha256:793f7bf4733a1846f4c7f31c14dff835a8ad348613e979c943cd804c54a3ba16'
        osVersion = '10.0.26100.33828'
        archives = @(
            @{ name='vscode_cli_win32_x64_cli.zip'; size=6847519; sha='18da48bb6bfb57bccada04524b34b9d8bbffe9528be2850ee19f6a506541a2d9' },
            @{ name='vscode-server-win32-x64.zip'; size=207764044; sha='476864183a9c72b3683e7f5461f95cc6f028e70bd55cbea6e99bcf1a71db75b4' }
        )
        members = @{
            'code.exe' = '86132593b1ea87b1bcbd4e2a1a4375cc2ba66ed72240faf87fe7f89381230e9c'
            'bin\code-server.cmd' = 'cdd0f3593fa8c83ea9cd29fa7e6a99b76b3cae864263ab5edc82ed4bdafc144b'
            'node.exe' = 'a85dfbfed9b1a98a6dd1f0118c2113977850ac50ed1565a745a1cee5c3144360'
            'out\server-main.js' = '40672aed85938bae6f663e1b3f05c43ba94cc605545bd4ec4fd409cd540db500'
            'product.json' = 'e202dfb631c1b5d454a9eef1ed26d9744204091afb2027b5e34e279daeeb1d93'
            'node_modules\@microsoft\copilot-sdk\package.json' = 'ed78671b210fd718fe3c3959bfa574834bf1a3fb4ba1e46a915cc18077e39980'
        }
    }
}

function Assert-AhpContainer($Record, [string]$Name) {
    if ($Record.Id -isnot [string] -or $Record.Name -isnot [string] -or $Record.Image -isnot [string] -or
        $Record.Config.User -isnot [string] -or $Record.HostConfig.Isolation -isnot [string] -or $Record.HostConfig.NetworkMode -isnot [string] -or
        $Record.Id -cnotmatch '^[a-f0-9]{64}$' -or $Record.Name -cne "/$Name" -or
        $Record.Image -cne (Get-AhpPins).imageId -or $Record.Config.User -cne 'ContainerUser' -or
        $Record.HostConfig.Isolation -cne 'process' -or $Record.HostConfig.NetworkMode -cne 'none' -or
        $Record.HostConfig.Privileged -eq $true -or
        @($Record.Mounts | Where-Object { $null -ne $_ }).Count -ne 0 -or
        @($Record.HostConfig.Binds | Where-Object { $null -ne $_ }).Count -ne 0 -or
        @($Record.HostConfig.SecurityOpt | Where-Object { $null -ne $_ }).Count -ne 0 -or
        ($null -ne $Record.HostConfig.PortBindings -and ($Record.HostConfig.PortBindings -isnot [pscustomobject] -or @($Record.HostConfig.PortBindings.PSObject.Properties).Count -ne 0)) -or
        ($null -ne $Record.NetworkSettings.Ports -and ($Record.NetworkSettings.Ports -isnot [pscustomobject] -or @($Record.NetworkSettings.Ports.PSObject.Properties).Count -ne 0)) -or
        $Record.HostConfig.PublishAllPorts -eq $true -or
        ($Record.PSObject.Properties.Name -cnotcontains 'Mounts') -or
        ($Record.HostConfig.PSObject.Properties.Name -cnotcontains 'PortBindings') -or
        ($Record.NetworkSettings.PSObject.Properties.Name -cnotcontains 'Ports') -or
        $Record.NetworkSettings.Networks -isnot [pscustomobject]) { throw 'container-config' }
    foreach ($variable in $Record.Config.Env) {
        if ($variable -notmatch '^(PATH|HOSTNAME)=') { throw 'container-environment' }
    }
    foreach ($network in $Record.NetworkSettings.Networks.PSObject.Properties) {
        if ($network.Name -cne 'none' -or $network.Value.PSObject.Properties.Name -cnotcontains 'EndpointID' -or
            $network.Value.PSObject.Properties.Name -cnotcontains 'IPAddress' -or $network.Value.EndpointID -or
            $network.Value.IPAddress -or $network.Value.GlobalIPv6Address -or
            $network.Value.Gateway -or $network.Value.IPv6Gateway) { throw 'container-network' }
    }
}

function Assert-AhpNetwork([string[]]$Addresses, [int[]]$LoopbackIndexes, [int[]]$RouteIndexes, [bool]$RoundTrip) {
    if ($Addresses -notcontains '127.0.0.1' -or $LoopbackIndexes.Count -eq 0 -or
        $RouteIndexes.Count -eq 0 -or -not $RoundTrip) { throw 'network-evidence' }
    foreach ($address in $Addresses) {
        if (-not [Net.IPAddress]::IsLoopback([Net.IPAddress]::Parse($address))) { throw 'network-address' }
    }
    foreach ($index in $RouteIndexes) {
        if ($LoopbackIndexes -notcontains $index) { throw 'network-route' }
    }
}

function Confirm-AhpGuestNetwork {
    $addresses = @(); $indexes = @()
    foreach ($nic in [Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces()) {
        if ($nic.OperationalStatus -ne [Net.NetworkInformation.OperationalStatus]::Up) { continue }
        if ($nic.NetworkInterfaceType -ne [Net.NetworkInformation.NetworkInterfaceType]::Loopback) { throw 'network-adapter' }
        $properties = $nic.GetIPProperties()
        $addresses += @($properties.UnicastAddresses | ForEach-Object { $_.Address.ToString() })
        if ($nic.Supports([Net.NetworkInformation.NetworkInterfaceComponent]::IPv4)) { $indexes += $properties.GetIPv4Properties().Index }
        if ($nic.Supports([Net.NetworkInformation.NetworkInterfaceComponent]::IPv6)) { $indexes += $properties.GetIPv6Properties().Index }
    }
    $routes = @(Get-NetRoute -PolicyStore ActiveStore | ForEach-Object { $_.InterfaceIndex })
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
    $client = [Net.Sockets.TcpClient]::new()
    $peer = $null; $roundTrip = $false
    try {
        $listener.Start()
        $pending = $client.BeginConnect([Net.IPAddress]::Loopback,$listener.LocalEndpoint.Port,$null,$null)
        if (-not $pending.AsyncWaitHandle.WaitOne(5000)) { throw 'loopback-timeout' }
        $client.EndConnect($pending)
        if (-not $listener.Pending()) { throw 'loopback-accept' }
        $peer = $listener.AcceptTcpClient()
        $client.ReceiveTimeout = 5000; $peer.ReceiveTimeout = 5000
        $client.SendTimeout = 5000; $peer.SendTimeout = 5000
        $client.GetStream().WriteByte(37)
        if ($peer.GetStream().ReadByte() -ne 37) { throw 'loopback-read' }
        $peer.GetStream().WriteByte(91)
        $roundTrip = $client.GetStream().ReadByte() -eq 91
    } finally {
        if ($peer) { $peer.Dispose() }
        $client.Dispose(); $listener.Stop()
    }
    Assert-AhpNetwork $addresses $indexes $routes $roundTrip
}

function Assert-AhpEndpoint($Entry, [int]$OwnerPid, [string]$Token) {
    if (($Entry.schemaVersion -isnot [int] -and $Entry.schemaVersion -isnot [long]) -or
        ($Entry.pid -isnot [int] -and $Entry.pid -isnot [long]) -or
        $Entry.instanceId -isnot [string] -or $Entry.connectionToken -isnot [string] -or
        $Entry.type -isnot [string] -or $Entry.endpoint.type -isnot [string] -or $Entry.endpoint.host -isnot [string] -or
        $Entry.schemaVersion -ne 2 -or $Entry.type -cne 'standalone' -or
        $Entry.pid -ne $OwnerPid -or $Entry.instanceId -cnotmatch '^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$' -or
        $Entry.connectionToken -cne $Token -or $Entry.endpoint.type -cne 'tcp' -or
        $Entry.endpoint.host -cne '127.0.0.1' -or
        ($Entry.endpoint.port -isnot [int] -and $Entry.endpoint.port -isnot [long]) -or
        $Entry.endpoint.port -lt 1 -or $Entry.endpoint.port -gt 65535) { throw 'endpoint-identity' }
}

function Get-AhpMessage([ValidateSet('initialize','listSessions','unsubscribe')][string]$Method, [int]$Id) {
    $message = [ordered]@{ jsonrpc='2.0'; method=$Method; params=@{ channel='ahp-root://' } }
    if ($Method -ne 'unsubscribe') {
        if ($Id -le 0) { throw 'request-id' }
        $message.id = $Id
    }
    if ($Method -eq 'initialize') {
        $message.params.protocolVersions = @('1.1.0')
        $message.params.clientId = 'synthetic-read-only-observer'
        $message.params.initialSubscriptions = @('ahp-root://')
    }
    $message | ConvertTo-Json -Depth 5 -Compress
}

function Assert-AhpReply([string]$Text,[int]$Id,[ValidateSet('initialize','listSessions')][string]$Method) {
    if ([Text.Encoding]::UTF8.GetByteCount($Text) -gt 1MB -or -not $Text.TrimStart().StartsWith('{')) { throw 'reply-shape' }
    $reply = ConvertFrom-Json -InputObject $Text
    $names = @($reply.PSObject.Properties.Name)
    if ($names.Count -ne 3 -or $names -cnotcontains 'jsonrpc' -or $names -cnotcontains 'id' -or
        $names -cnotcontains 'result' -or $reply.jsonrpc -isnot [string] -or $reply.jsonrpc -cne '2.0' -or
        ($reply.id -isnot [int] -and $reply.id -isnot [long]) -or $reply.id -ne $Id -or
        $reply.result -isnot [pscustomobject]) { throw 'reply-envelope' }
    $resultNames = @($reply.result.PSObject.Properties.Name)
    if ($Method -eq 'initialize') {
        if ($resultNames -cnotcontains 'protocolVersion' -or $reply.result.protocolVersion -isnot [string] -or
            $reply.result.protocolVersion -cne '1.1.0') { throw 'reply-protocol' }
    } elseif ($resultNames.Count -ne 1 -or $resultNames -cnotcontains 'items' -or
        $reply.result.items -isnot [array] -or $reply.result.items.Count -ne 0) {
        throw 'reply-catalogue'
    }
}

function Get-AhpZipRelativePath([string]$Name,[string]$Prefix) {
    if ($Name.Contains('\') -or $Name.StartsWith('/') -or $Name.Contains(':')) { throw 'zip-path' }
    if ($Prefix) {
        if (-not $Name.StartsWith("$Prefix/",[StringComparison]::Ordinal)) { throw 'zip-prefix' }
        $Name = $Name.Substring($Prefix.Length+1)
    }
    $name = $Name.TrimEnd('/')
    if (-not $name) { return '' }
    foreach ($part in $name.Split('/')) {
        if (-not $part -or $part -in '.','..' -or $part.EndsWith('.') -or $part.EndsWith(' ') -or
            $part.IndexOfAny([IO.Path]::GetInvalidFileNameChars()) -ge 0 -or
            $part -match '^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\.|$)') { throw 'zip-member' }
    }
    $name.Replace('/','\')
}

function Assert-AhpFile([string]$Path,[string]$Sha,[long]$Size=-1) {
    $file = Get-Item -LiteralPath $Path
    if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        ($Size -ge 0 -and $file.Length -ne $Size) -or
        (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() -cne $Sha) { throw 'file-pin' }
}


function Expand-AhpArchive([string]$Zip,[string]$Destination,[string]$Prefix,[int]$Count) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $null = New-Item -ItemType Directory -Path $Destination
    $root = [IO.Path]::GetFullPath($Destination) + '\'
    $archive = [IO.Compression.ZipFile]::OpenRead($Zip)
    try {
        if ($archive.Entries.Count -ne $Count) { throw 'zip-count' }
        $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        foreach ($entry in $archive.Entries) {
            $relative = Get-AhpZipRelativePath $entry.FullName $Prefix
            if (-not $relative) {
                if (-not $entry.FullName.EndsWith('/')) { throw 'zip-root' }
                continue
            }
            if (-not $seen.Add($relative)) { throw 'zip-duplicate' }
            $target = [IO.Path]::GetFullPath((Join-Path $Destination $relative))
            if (-not $target.StartsWith($root,[StringComparison]::OrdinalIgnoreCase)) { throw 'zip-containment' }
            if ($entry.FullName.EndsWith('/')) { $null = [IO.Directory]::CreateDirectory($target) }
            else {
                $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))
                [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$target,$false)
            }
        }
    } finally { $archive.Dispose() }
}

function New-AhpSocket([int]$Port,[string]$Token) {
    $socket = [Net.WebSockets.ClientWebSocket]::new()
    $socket.Options.Proxy = $null
    $deadline = [Threading.CancellationTokenSource]::new(5000)
    try {
        $uri = [Uri]("ws://127.0.0.1:{0}/?tkn={1}" -f $Port,[Uri]::EscapeDataString($Token))
        $socket.ConnectAsync($uri,$deadline.Token).GetAwaiter().GetResult()
        return $socket
    } catch { $socket.Dispose(); throw 'websocket-connect' }
    finally { $deadline.Dispose() }
}

function Send-AhpMessage($Socket,[string]$Method,[int]$Id) {
    $bytes = [Text.Encoding]::UTF8.GetBytes((Get-AhpMessage $Method $Id))
    $deadline = [Threading.CancellationTokenSource]::new(5000)
    try {
        $Socket.SendAsync([ArraySegment[byte]]::new($bytes),[Net.WebSockets.WebSocketMessageType]::Text,$true,$deadline.Token).GetAwaiter().GetResult()
    } finally { $deadline.Dispose() }
}

function Receive-AhpReply($Socket,[int]$Id,[string]$Method) {
    $deadline = [Threading.CancellationTokenSource]::new(5000)
    $buffer = [byte[]]::new(8192)
    $data = [IO.MemoryStream]::new()
    try {
        do {
            $message = $Socket.ReceiveAsync([ArraySegment[byte]]::new($buffer),$deadline.Token).GetAwaiter().GetResult()
            if ($message.MessageType -ne [Net.WebSockets.WebSocketMessageType]::Text -or
                $data.Length + $message.Count -gt 1MB) { throw 'websocket-message' }
            $data.Write($buffer,0,$message.Count)
        } until ($message.EndOfMessage)
        Assert-AhpReply ([Text.UTF8Encoding]::new($false,$true).GetString($data.ToArray())) $Id $Method
    } finally { $data.Dispose(); $deadline.Dispose() }
}

function Confirm-AhpDenied([int]$Port) {
    # One fixed invalid-token upgrade, only to the verified owned loopback port.
    $tcp = [Net.Sockets.TcpClient]::new()
    $timer = [Diagnostics.Stopwatch]::StartNew()
    try {
        $pending = $tcp.BeginConnect([Net.IPAddress]::Loopback,$Port,$null,$null)
        if (-not $pending.AsyncWaitHandle.WaitOne(5000)) { throw 'denial-connect' }
        $tcp.EndConnect($pending)
        $stream = $tcp.GetStream()
        $stream.WriteTimeout = 5000
        $request = @(
            'GET /?tkn=wrong-synthetic-token HTTP/1.1',
            "Host: 127.0.0.1:$Port",
            'Connection: Upgrade',
            'Upgrade: websocket',
            'Sec-WebSocket-Key: MDEyMzQ1Njc4OWFiY2RlZg==',
            'Sec-WebSocket-Version: 13', '', ''
        ) -join ([string][char]13 + [char]10)
        $bytes = [Text.Encoding]::ASCII.GetBytes($request)
        $stream.Write($bytes,0,$bytes.Length)
        $line = [Text.StringBuilder]::new()
        $complete = $false
        while ($line.Length -lt 256) {
            $remaining = 5000 - [int]$timer.ElapsedMilliseconds
            if ($remaining -le 0) { throw 'denial-timeout' }
            $stream.ReadTimeout = $remaining
            $byte = $stream.ReadByte()
            if ($byte -lt 0) { break }
            if ($byte -eq 10) { $complete = $true; break }
            $null = $line.Append([char]$byte)
        }
        if (-not $complete -or -not $line.ToString().EndsWith([string][char]13) -or $line.ToString() -notmatch '^HTTP/1\.1 403(?: |[\r]?$)') { throw 'denial-status' }
    } finally { $tcp.Dispose() }
}

function Start-AhpChild([string]$Executable,[string]$Arguments,[string]$Root,[hashtable]$Environment) {
    $info = [Diagnostics.ProcessStartInfo]::new($Executable,$Arguments)
    $info.UseShellExecute = $false; $info.CreateNoWindow = $true
    $info.WorkingDirectory = $Root
    $info.RedirectStandardOutput = $true; $info.RedirectStandardError = $true; $info.RedirectStandardInput = $true
    $info.EnvironmentVariables.Clear()
    foreach ($key in $Environment.Keys) { $info.EnvironmentVariables[$key] = $Environment[$key] }
    $process = [Diagnostics.Process]::Start($info)
    if (-not $process) { throw 'child-start' }
    $process.StandardInput.Close()
    # Native output stays private; park the asynchronous drains on a null stream.
    $null = $process.StandardOutput.BaseStream.CopyToAsync([IO.Stream]::Null)
    $null = $process.StandardError.BaseStream.CopyToAsync([IO.Stream]::Null)
    $process
}

function Get-AhpEntry([string]$UserData,$Process,[string]$Token,[string]$Executable) {
    $entries = Join-Path $UserData 'agent-host\local-endpoint\entries'
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.Elapsed.TotalSeconds -lt 20 -and -not $Process.HasExited) {
        if (Test-Path -LiteralPath $entries -PathType Container) {
            $files = @(Get-ChildItem -LiteralPath $entries -File -Filter '*.json')
            if ($files.Count -gt 1) { throw 'endpoint-count' }
            if ($files.Count -eq 1) {
                if ($files[0].Length -gt 16KB -or ($files[0].Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'endpoint-file' }
                $entry = Get-Content -LiteralPath $files[0].FullName -Raw | ConvertFrom-Json
                Assert-AhpEndpoint $entry $Process.Id $Token
                $row = Get-CimInstance Win32_Process -Filter "ProcessId=$($Process.Id)"
                if ($row.ExecutablePath -ine $Executable) { throw 'endpoint-process' }
                $listener = @(Get-NetTCPConnection -State Listen -OwningProcess $Process.Id)
                if ($listener.Count -ne 1 -or $listener[0].LocalAddress -cne '127.0.0.1' -or
                    $listener[0].LocalPort -ne $entry.endpoint.port) { throw 'endpoint-listener' }
                return $entry
            }
        }
        Start-Sleep -Milliseconds 100
    }
    throw 'endpoint-timeout'
}

function Get-AhpOwnedChildren([int]$OwnerPid) {
    # Read only descendants of the live foreground process, never another
    # profile's process inventory or command lines.
    $queue = [Collections.Generic.Queue[int]]::new()
    $queue.Enqueue($OwnerPid)
    $seen = [Collections.Generic.HashSet[int]]::new()
    $null = $seen.Add($OwnerPid)
    $rows = @()
    while ($queue.Count) {
        $parent = $queue.Dequeue()
        foreach ($row in @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$parent" -Property ProcessId,ParentProcessId,ExecutablePath,CommandLine)) {
            if ($row.ParentProcessId -ne $parent -or -not $seen.Add([int]$row.ProcessId) -or $seen.Count -gt 32) { throw 'owned-tree' }
            $rows += $row
            $queue.Enqueue([int]$row.ProcessId)
        }
    }
    $rows
}

function Get-AhpBackend([int]$OwnerPid,[string]$ExpectedNode) {
    $rows = @(Get-AhpOwnedChildren $OwnerPid)
    $nodes = @($rows | Where-Object { $_.ExecutablePath -ieq $ExpectedNode -and $_.CommandLine -match 'server-main\.js' })
    if ($nodes.Count -ne 1) { throw 'backend-identity' }
    @{ pid=[int]$nodes[0].ProcessId; ids=@($rows | ForEach-Object { [int]$_.ProcessId }) }
}

function Invoke-AhpGuest {
    $pins = Get-AhpPins
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $root = 'C:\Users\ContainerUser\ahp-fixture'
    $receipt = [ordered]@{
        pass=$false; stage='identity'; failure=$null; isolationVerified=$false; nativeHostStarted=$false;
        denied=$false; protocolVersion=$null; emptyCatalogues=0; reconnected=$false;
        unsubscribeSent=$false; normalClose=$false; hostExited=$false; elapsedSeconds=0
    }
    $hostProcess = $null; $socket = $null
    try {
        $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = [Security.Principal.WindowsPrincipal]::new($identity)
        if (($identity.Name -split '\\')[-1] -cne 'ContainerUser' -or
            $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) -or
            $env:USERPROFILE -ine 'C:\Users\ContainerUser' -or $PSScriptRoot -ine $root -or
            ((Get-Item -LiteralPath $root).Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'identity' }
        foreach ($path in '.gitconfig','.git-credentials','.ssh','.azure','.aws','.copilot','.config\gh','AppData\Roaming\Code') {
            if (Test-Path -LiteralPath (Join-Path $env:USERPROFILE $path)) { throw 'profile-not-fresh' }
        }
        foreach ($name in (Get-ChildItem Env:).Name) {
            if ($name -match 'TOKEN|SECRET|CREDENTIAL|AUTH|PROXY|COPILOT|VSCODE|GITHUB|^GH_|^ACTIONS_|^AZURE_|^AWS_|^SSH_') { throw 'guest-environment' }
        }
        $receipt.stage = 'network'
        Confirm-AhpGuestNetwork
        $receipt.stage = 'staging'
        foreach ($pin in $pins.archives) { Assert-AhpFile (Join-Path $root $pin.name) $pin.sha $pin.size }
        $cli = Join-Path $root 'cli-bin'
        $data = Join-Path $root 'cli-data'
        $server = Join-Path $data ("servers\stable-{0}\server" -f $pins.commit)
        foreach ($dir in 'cli-data','cli-bin','user-data','server-data','copilot-home','temp','profile','token') {
            if (Test-Path -LiteralPath (Join-Path $root $dir)) { throw 'roots-not-fresh' }
        }
        foreach ($dir in 'user-data','server-data','copilot-home','temp','profile','profile\AppData\Roaming','profile\AppData\Local') {
            $null = New-Item -ItemType Directory -Path (Join-Path $root $dir)
        }
        Expand-AhpArchive (Join-Path $root $pins.archives[0].name) $cli '' 1
        Expand-AhpArchive (Join-Path $root $pins.archives[1].name) $server 'vscode-server-win32-x64' 4418
        $exe = Join-Path $cli 'code.exe'
        $node = Join-Path $server 'node.exe'
        foreach ($member in $pins.members.Keys) {
            $path = if ($member -eq 'code.exe') { $exe } else { Join-Path $server $member }
            Assert-AhpFile $path $pins.members[$member]
        }
        $receipt.stage = 'launch-gate'
        Confirm-AhpGuestNetwork
        $receipt.isolationVerified = $true
        $profile = Join-Path $root 'profile'
        $childEnv = @{
            SystemRoot='C:\Windows'; WINDIR='C:\Windows'; COMSPEC='C:\Windows\System32\cmd.exe';
            PATH='C:\Windows\System32;C:\Windows'; PATHEXT='.COM;.EXE;.BAT;.CMD';
            USERPROFILE=$profile; HOME=$profile; HOMEDRIVE='C:'; HOMEPATH=$profile.Substring(2);
            APPDATA=(Join-Path $profile 'AppData\Roaming'); LOCALAPPDATA=(Join-Path $profile 'AppData\Local');
            TEMP=(Join-Path $root 'temp'); TMP=(Join-Path $root 'temp');
            COPILOT_HOME=(Join-Path $root 'copilot-home'); VSCODE_CLI_INITIAL_AH_VERSION=$pins.commit
        }
        $userData = Join-Path $root 'user-data'
        $serverData = Join-Path $root 'server-data'
        $token = [guid]::NewGuid().ToString('N') + [guid]::NewGuid().ToString('N')
        $tokenFile = Join-Path $root 'token'
        [IO.File]::WriteAllText($tokenFile,$token,[Text.UTF8Encoding]::new($false))
        $receipt.stage = 'startup'
        $receipt.nativeHostStarted = $null
        $hostProcess = Start-AhpChild $exe "agent host --foreground --new-instance --host 127.0.0.1 --port 0 --connection-token-file $tokenFile --cli-data-dir $data --user-data-dir $userData --server-data-dir $serverData --disable-telemetry" $root $childEnv
        $receipt.nativeHostStarted = $true
        $entry = Get-AhpEntry $userData $hostProcess $token $exe
        $port = [int]$entry.endpoint.port
        $receipt.stage = 'denial'
        Confirm-AhpDenied $port
        $receipt.denied = $true
        $backend = 0
        for ($connection = 1; $connection -le 2; $connection++) {
            $receipt.stage = if ($connection -eq 1) { 'first-catalogue' } else { 'reconnect-catalogue' }
            $socket = New-AhpSocket $port $token
            Send-AhpMessage $socket 'initialize' 1
            Receive-AhpReply $socket 1 'initialize'
            $receipt.protocolVersion = '1.1.0'
            Send-AhpMessage $socket 'listSessions' 2
            Receive-AhpReply $socket 2 'listSessions'
            $receipt.emptyCatalogues++
            $current = Get-AhpEntry $userData $hostProcess $token $exe
            if ($current.instanceId -cne $entry.instanceId -or $current.endpoint.port -ne $port) { throw 'changed-endpoint' }
            $currentBackend = Get-AhpBackend $hostProcess.Id $node
            foreach ($member in $pins.members.Keys) {
                $path = if ($member -eq 'code.exe') { $exe } else { Join-Path $server $member }
                Assert-AhpFile $path $pins.members[$member]
            }
            if ($connection -eq 1) { $backend = $currentBackend.pid; $socket.Abort() }
            else {
                if ($currentBackend.pid -ne $backend) { throw 'changed-backend' }
                $receipt.reconnected = $true
                Send-AhpMessage $socket 'unsubscribe' 0
                $receipt.unsubscribeSent = $true
                $deadline = [Threading.CancellationTokenSource]::new(5000)
                try {
                    $socket.CloseAsync([Net.WebSockets.WebSocketCloseStatus]::NormalClosure,'',$deadline.Token).GetAwaiter().GetResult()
                    if ($socket.State -ne [Net.WebSockets.WebSocketState]::Closed) { throw 'close-state' }
                    $receipt.normalClose = $true
                } finally { $deadline.Dispose() }
            }
            $socket.Dispose(); $socket = $null
        }
        $receipt.stage = 'shutdown'
        $current = Get-AhpEntry $userData $hostProcess $token $exe
        if ($current.instanceId -cne $entry.instanceId) { throw 'changed-endpoint' }
        $owned = Get-AhpBackend $hostProcess.Id $node
        if ($owned.pid -ne $backend) { throw 'changed-backend' }
        # The registry is our new instance only; never stop any other host.
        $stop = Start-AhpChild $exe "agent kill --instance-id $($entry.instanceId) --user-data-dir $userData --cli-data-dir $data --disable-telemetry" $root $childEnv
        try {
            if (-not $stop.WaitForExit(5000) -or $stop.ExitCode -ne 0) { throw 'owned-stop' }
        } finally { $stop.Dispose() }
        if (-not $hostProcess.WaitForExit(5000)) { throw 'host-exit' }
        foreach ($ownedPid in $owned.ids) {
            if (Get-CimInstance Win32_Process -Filter "ProcessId=$ownedPid" -Property ProcessId) { throw 'owned-process-remains' }
        }
        $receipt.hostExited = $true
        $receipt.stage = 'passed'
        $receipt.pass = $true
    } catch {
        $receipt.failure = Get-AhpFailureCode $_.Exception.Message
    } finally {
        if ($socket) { $socket.Dispose() }
        if ($hostProcess) { $hostProcess.Dispose() }
    }
    $receipt.elapsedSeconds = [int]$timer.Elapsed.TotalSeconds
    'AHP_NATIVE_GUEST=' + ($receipt | ConvertTo-Json -Depth 4 -Compress)
}

function Assert-AhpGuestReceipt($Guest) {
    foreach ($name in 'pass','isolationVerified','denied','reconnected','unsubscribeSent','normalClose','hostExited') {
        if ($Guest.$name -isnot [bool]) { throw 'guest-receipt' }
    }
    if (($null -ne $Guest.nativeHostStarted -and $Guest.nativeHostStarted -isnot [bool]) -or
        ($Guest.emptyCatalogues -isnot [int] -and $Guest.emptyCatalogues -isnot [long]) -or $Guest.emptyCatalogues -lt 0 -or $Guest.emptyCatalogues -gt 2 -or
        ($Guest.elapsedSeconds -isnot [int] -and $Guest.elapsedSeconds -isnot [long]) -or $Guest.elapsedSeconds -lt 0 -or $Guest.elapsedSeconds -gt 90 -or
        ($null -ne $Guest.protocolVersion -and ($Guest.protocolVersion -isnot [string] -or $Guest.protocolVersion -cne '1.1.0')) -or
        ($null -ne $Guest.failure -and ($Guest.failure -isnot [string] -or $Guest.failure -cne (Get-AhpFailureCode $Guest.failure))) -or
        $Guest.stage -isnot [string] -or
        $Guest.stage -cnotmatch '^(identity|network|staging|launch-gate|startup|denial|first-catalogue|reconnect-catalogue|shutdown|passed)$') { throw 'guest-receipt' }
    if ($Guest.pass -and ($null -ne $Guest.failure -or -not $Guest.isolationVerified -or -not $Guest.nativeHostStarted -or -not $Guest.denied -or
        $Guest.protocolVersion -cne '1.1.0' -or $Guest.emptyCatalogues -ne 2 -or -not $Guest.reconnected -or
        -not $Guest.unsubscribeSent -or -not $Guest.normalClose -or -not $Guest.hostExited -or $Guest.stage -ne 'passed')) { throw 'guest-incomplete' }
    [ordered]@{pass=$Guest.pass; stage=$Guest.stage; failure=$Guest.failure; isolationVerified=$Guest.isolationVerified;
        nativeHostStarted=$Guest.nativeHostStarted; denied=$Guest.denied; protocolVersion=$Guest.protocolVersion;
        emptyCatalogues=$Guest.emptyCatalogues; reconnected=$Guest.reconnected; unsubscribeSent=$Guest.unsubscribeSent;
        normalClose=$Guest.normalClose; hostExited=$Guest.hostExited; elapsedSeconds=$Guest.elapsedSeconds}
}


# Host-only commands use pwsh's argument list (no shell interpolation). Docker
# commands are limited to the local engine and an empty, owned config directory.
# Retain only a coded description of the first bounded diagnostic chunk.
# Matching a phrase is evidence of a reported error category, not proof of cause.
function Get-AhpCommandDiagnostic([int]$ExitCode,[byte[]]$Prefix,[int]$Count) {
    if ($ExitCode -eq 0 -or $Count -lt 0 -or $Count -gt 4096 -or $Count -gt $Prefix.Length) { throw 'diagnostic-shape' }
    $text = [Text.Encoding]::UTF8.GetString($Prefix,0,$Count)
    $category = switch -Regex ($text) {
        'access is denied|permission denied|unauthorized:|authentication required|denied: requested access' { 'access-denied'; break }
        'cannot connect to the docker daemon|error during connect|docker_engine.*(?:cannot find|not found)' { 'engine-unreachable'; break }
        'no space left|not enough space on the disk|insufficient disk space' { 'storage-unavailable'; break }
        'manifest unknown|manifest not found|no matching manifest' { 'manifest-unavailable'; break }
        'dial tcp|no such host|i/o timeout|context deadline exceeded|proxyconnect|connection refused|connection reset|TLS handshake|certificate' { 'network-or-tls'; break }
        'failed to register layer|failed to unpack|failed to extract layer' { 'layer-install'; break }
        default { 'unclassified' }
    }
    [ordered]@{exitCode=$ExitCode;category=$category;prefixBytes=$Count}
}

function Invoke-AhpCommand([string]$Executable,[string[]]$Arguments,[int]$Limit,[switch]$Capture,[switch]$Diagnostic) {
    $remaining = 510 - [int]$script:HostTimer.Elapsed.TotalSeconds
    if ($script:CleaningUp) { $remaining = 30 }
    $seconds = [Math]::Min($remaining,$Limit)
    if ($seconds -le 0) { throw 'host-deadline' }
    if ($Diagnostic) { $script:CommandDiagnostic = $null }
    $info = [Diagnostics.ProcessStartInfo]::new($Executable)
    $info.UseShellExecute = $false; $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true; $info.RedirectStandardError = $true
    foreach ($arg in $Arguments) { $info.ArgumentList.Add($arg) }
    foreach ($name in 'DOCKER_HOST','DOCKER_CONTEXT','DOCKER_TLS_VERIFY','DOCKER_CERT_PATH','DOCKER_CONFIG') {
        $null = $info.Environment.Remove($name)
    }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $p = [Diagnostics.Process]::Start($info)
    try {
        $out = if ($Capture) { $p.StandardOutput.ReadToEndAsync() } else { $p.StandardOutput.BaseStream.CopyToAsync([IO.Stream]::Null) }
        if ($Diagnostic) {
            # Fill only the first 4KiB (or EOF), then discard the rest.
            # Every read uses the same original command deadline.
            $prefix = [byte[]]::new(4096)
            $count = 0
            while ($count -lt $prefix.Length) {
                $read = $p.StandardError.BaseStream.ReadAsync($prefix,$count,$prefix.Length-$count)
                if (-not $read.Wait([Math]::Max(0,$seconds*1000 - [int]$timer.ElapsedMilliseconds))) { throw 'command-timeout' }
                $chunk = $read.GetAwaiter().GetResult()
                if ($chunk -eq 0) { break }
                $count += $chunk
            }
        }
        $null = $p.StandardError.BaseStream.CopyToAsync([IO.Stream]::Null)
        if (-not $p.WaitForExit([Math]::Max(0,$seconds*1000 - [int]$timer.ElapsedMilliseconds))) { throw 'command-timeout' }
        if ($p.ExitCode -ne 0) {
            if ($Diagnostic) { $script:CommandDiagnostic = Get-AhpCommandDiagnostic $p.ExitCode $prefix $count }
            throw 'command-failed'
        }
        if ($Capture) {
            if (-not $out.Wait([Math]::Max(0,$seconds*1000 - [int]$timer.ElapsedMilliseconds))) { throw 'command-timeout' }
            return $out.GetAwaiter().GetResult()
        }
    } catch {
        if (-not $p.HasExited) { $p.Kill($true) }
        throw
    } finally { $p.Dispose() }
}

function Invoke-AhpDocker([string[]]$Arguments,[int]$Limit=20,[switch]$Capture,[switch]$Diagnostic) {
    Invoke-AhpCommand $script:Docker (@('--host','npipe:////./pipe/docker_engine','--config',$script:DockerConfig) + $Arguments) $Limit -Capture:$Capture -Diagnostic:$Diagnostic
}


function Get-AhpContainer([string]$Id,[string]$Name) {
    $record = @(Invoke-AhpDocker @('inspect','--type','container',$Id) 15 -Capture | ConvertFrom-Json)
    if ($record.Count -ne 1 -or $record[0].Id -cne $Id) { throw 'container-inspect' }
    Assert-AhpContainer $record[0] $Name
    $record[0]
}

function Select-AhpCleanupId([string[]]$Owned,[string]$Expected) {
    if ($Owned.Count -gt 1 -or ($Owned.Count -eq 1 -and
        ($Owned[0] -cnotmatch '^[a-f0-9]{64}$' -or ($Expected -and $Owned[0] -cne $Expected)))) { throw 'cleanup-identity' }
    if ($Owned.Count -eq 1) { $Owned[0] }
}

function Get-AhpFailureCode([string]$Message) {
    # Never copy arbitrary exception text into a receipt.
    $known = @('runner-version','runner-disk','docker-unavailable','docker-engine','image-pin','file-pin','command-timeout','command-failed',
        'host-deadline','container-config','container-environment','container-network','container-inspect','container-id',
        'insufficient-run-budget','insufficient-guest-budget','guest-fixture-pin','guest-receipt-missing','guest-unqualified',
        'identity','profile-not-fresh','guest-environment','network-evidence','network-adapter','network-address','network-route',
        'loopback-timeout','loopback-accept','loopback-read','roots-not-fresh','zip-count','zip-path','zip-prefix','zip-member',
        'zip-root','zip-duplicate','zip-containment','child-start','endpoint-timeout','endpoint-identity','endpoint-process',
        'endpoint-listener','endpoint-file','endpoint-count','denial-connect','denial-status','denial-timeout','websocket-connect',
        'websocket-message','reply-shape','reply-envelope','reply-protocol','reply-catalogue','changed-endpoint','changed-backend',
        'backend-identity','owned-tree','close-state','owned-stop','host-exit','owned-process-remains','cleanup-identity',
        'cleanup-container','cleanup-path','guest-receipt','guest-incomplete','fixture-error')
    if ($known -ccontains $Message) { $Message } else { 'fixture-error' }
}

function Invoke-AhpHost {
    if ($PSVersionTable.PSVersion.Major -lt 7 -or $env:GITHUB_REPOSITORY -cne 'Rambolarsen/orkworks' -or
        $env:GITHUB_ACTOR -cne 'Rambolarsen' -or $env:GITHUB_TRIGGERING_ACTOR -cne 'Rambolarsen' -or
        $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:GITHUB_RUN_ATTEMPT -cne '1' -or
        $env:GITHUB_REF -cne 'refs/heads/main' -or $env:GITHUB_SHA -cnotmatch '^[a-f0-9]{40}$' -or
        $env:GITHUB_SHA -cne $env:EXPECTED_REVISION -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
        $env:RUNNER_OS -cne 'Windows' -or $env:RUNNER_ARCH -cne 'X64') { throw 'host-gate' }
    if ($env:EXPECTED_FIXTURE_SHA256 -cnotmatch '^[a-f0-9]{64}$' -or
        (Get-FileHash -LiteralPath $PSCommandPath -Algorithm SHA256).Hash.ToLowerInvariant() -cne $env:EXPECTED_FIXTURE_SHA256) { throw 'fixture-pin' }
    if ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') { throw 'host-gate' }
    $pins = Get-AhpPins
    $script:HostTimer = [Diagnostics.Stopwatch]::StartNew()
    $script:CleaningUp = $false
    $script:CommandDiagnostic = $null
    $name = 'ahp-fixture-' + [guid]::NewGuid().ToString('N')
    $temp = [IO.Path]::GetFullPath($env:RUNNER_TEMP)
    $root = Join-Path $temp $name
    $guestRoot = 'C:\Users\ContainerUser\ahp-fixture'
    $ps = 'C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe'
    $receipt = [ordered]@{
        revision=$env:GITHUB_SHA; imageVersion=$env:ImageVersion; candidateCommit=$pins.commit;
        containerImage=$pins.image; containerImageId=$pins.imageId; stage='runner'; guest=$null; failure=$null; archives=@(); commandDiagnostic=$null;
        nativeHostStarted=$false; cleanupVerified=$false; elapsedSeconds=0; pass=$false
    }
    $created = $false; $id = $null
    try {
        $receipt.stage = 'docker-discovery'
        $script:Docker = (Get-Command docker.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
        if (-not $script:Docker) { throw 'docker-unavailable' }
        $receipt.stage = 'runner'
        $version = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
        $receipt.runnerBuild = "10.0.$($version.CurrentBuildNumber).$($version.UBR)"
        if ($version.CurrentBuildNumber -cne '26100' -or $version.UBR -lt 33828) { throw 'runner-version' }
        if ([IO.DriveInfo]::new([IO.Path]::GetPathRoot($env:ProgramData)).AvailableFreeSpace -lt 12GB) { throw 'runner-disk' }
        $null = New-Item -ItemType Directory -Path $root
        $script:DockerConfig = Join-Path $root 'docker'
        $null = New-Item -ItemType Directory -Path $script:DockerConfig
        $receipt.stage = 'docker-engine'
        $service = Get-Service -Name docker -ErrorAction SilentlyContinue
        $serviceState = [string]$service.Status
        $receipt.dockerService = if ($serviceState -cin @('Running','Stopped','StartPending','StopPending','Paused','PausePending','ContinuePending')) { $serviceState } else { 'unreported' }
        $engine = (Invoke-AhpDocker @('info','--format','{{.OSType}}') 15 -Capture -Diagnostic).Trim()
        if ($engine -cne 'windows') { throw 'docker-engine' }
        $receipt.stage = 'image-pull'
        Invoke-AhpDocker @('pull',$pins.image) 300 -Diagnostic
        $receipt.stage = 'image-inspect'
        $image = @(Invoke-AhpDocker @('image','inspect',$pins.image) 15 -Capture -Diagnostic | ConvertFrom-Json)
        if ($image.Count -ne 1 -or $image[0].Id -cne $pins.imageId -or $image[0].Os -cne 'windows' -or
            $image[0].Architecture -cne 'amd64' -or $image[0].OsVersion -cne $pins.osVersion -or
            $image[0].RepoDigests -cnotcontains $pins.image) { throw 'image-pin' }
        $receipt.stage = 'archives'
        $curl = (Get-Command curl.exe -CommandType Application | Select-Object -First 1).Source
        foreach ($pin in $pins.archives) {
            $file = Join-Path $root $pin.name
            $url = "https://vscode.download.prss.microsoft.com/dbazure/download/stable/$($pins.commit)/$($pin.name)"
            Invoke-AhpCommand $curl @('--disable','--fail','--silent','--show-error','--proto','=https','--connect-timeout','15','--max-time','90','--max-filesize',[string]$pin.size,'--output',$file,$url) 95
            Assert-AhpFile $file $pin.sha $pin.size
            $receipt.archives += @{name=$pin.name;size=$pin.size;sha256=$pin.sha}
        }
        $receipt.stage = 'container'
        if ($script:HostTimer.Elapsed.TotalSeconds -gt 350) { throw 'insufficient-run-budget' }
        $created = $true
        $id = (Invoke-AhpDocker @('create','--name',$name,'--label',"orkworks.ahp.fixture=$name",
            '--isolation','process','--network','none','--user','ContainerUser','--pull','never',
            '--entrypoint',$ps,$pins.image,'-NoProfile','-NonInteractive','-Command','Start-Sleep -Seconds 600') 25 -Capture).Trim()
        if ($id -cnotmatch '^[a-f0-9]{64}$') { throw 'container-id' }
        Invoke-AhpDocker @('start',$id) 30
        $null = Get-AhpContainer $id $name
        Invoke-AhpDocker @('exec','--user','ContainerUser',$id,$ps,'-NoProfile','-NonInteractive','-Command',
            '$ErrorActionPreference="Stop"; New-Item -ItemType Directory -Path C:\Users\ContainerUser\ahp-fixture | Out-Null') 20
        foreach ($file in @($pins.archives | ForEach-Object { $_.name })) {
            Invoke-AhpDocker @('cp',(Join-Path $root $file),("{0}:{1}\{2}" -f $id,$guestRoot,$file)) 30
        }
        Invoke-AhpDocker @('cp',$PSCommandPath,("{0}:{1}\ahp_hosted_native.ps1" -f $id,$guestRoot)) 15
        $guestHash = (Invoke-AhpDocker @('exec','--user','ContainerUser',$id,$ps,'-NoProfile','-NonInteractive','-Command',
            '(Get-FileHash -LiteralPath C:\Users\ContainerUser\ahp-fixture\ahp_hosted_native.ps1 -Algorithm SHA256).Hash.ToLowerInvariant()') 10 -Capture).Trim()
        if ($guestHash -cne $env:EXPECTED_FIXTURE_SHA256) { throw 'guest-fixture-pin' }
        $null = Get-AhpContainer $id $name
        if ($script:HostTimer.Elapsed.TotalSeconds -gt 400) { throw 'insufficient-guest-budget' }
        $receipt.stage = 'guest'
        $receipt.nativeHostStarted = $null
        $output = Invoke-AhpDocker @('exec','--user','ContainerUser','--workdir',$guestRoot,$id,$ps,
            '-NoProfile','-NonInteractive','-File',"$guestRoot\ahp_hosted_native.ps1",'-Mode','Guest') 90 -Capture
        if ($output -notmatch '^AHP_NATIVE_GUEST=(\{[^\r\n]*\})\s*$') { throw 'guest-receipt-missing' }
        $guest = Assert-AhpGuestReceipt ($Matches[1] | ConvertFrom-Json)
        $receipt.guest = $guest
        $receipt.nativeHostStarted = $guest.nativeHostStarted
        if (-not $guest.pass) { throw 'guest-unqualified' }
        $null = Get-AhpContainer $id $name
        $receipt.stage = 'passed'
    } catch {
        $receipt.failure = Get-AhpFailureCode $_.Exception.Message
        if ($receipt.stage -cin @('docker-engine','image-pull','image-inspect') -and $receipt.failure -ceq 'command-failed') {
            if ($null -ne $script:CommandDiagnostic) {
                $script:CommandDiagnostic.stage = $receipt.stage
                $receipt.commandDiagnostic = $script:CommandDiagnostic
            }
        }
    } finally {
        $script:CleaningUp = $true
        $containerClean = $false
        try {
            if ($created) {
                $owned = @((Invoke-AhpDocker @('ps','-a','--no-trunc','--filter',"label=orkworks.ahp.fixture=$name",'--format','{{.ID}}') 15 -Capture) -split '\r?\n' | Where-Object { $_ })
                $cleanupId = Select-AhpCleanupId $owned $id
                if ($cleanupId) { Invoke-AhpDocker @('rm','-f',$cleanupId) 20 }
                if ((Invoke-AhpDocker @('ps','-a','--filter',"label=orkworks.ahp.fixture=$name",'--format','{{.ID}}') 10 -Capture).Trim()) { throw 'cleanup-container' }
            }
            $containerClean = $true
        } catch { $receipt.stage = 'cleanup'; $receipt.failure = Get-AhpFailureCode $_.Exception.Message }
        try {
            if (Test-Path -LiteralPath $root) {
                if ((Resolve-Path -LiteralPath $root).Path -ine $root -or [IO.Path]::GetDirectoryName($root) -ine $temp -or
                    (Get-Item -LiteralPath $root).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'cleanup-path' }
                Remove-Item -LiteralPath $root -Recurse -Force
            }
            $receipt.cleanupVerified = $containerClean -eq $true
        } catch { $receipt.stage = 'cleanup'; $receipt.failure = Get-AhpFailureCode $_.Exception.Message }
    }
    $receipt.elapsedSeconds = [int]$script:HostTimer.Elapsed.TotalSeconds
    $receipt.pass = $receipt.stage -eq 'passed' -and $receipt.cleanupVerified
    'AHP_NATIVE_TRANSPORT=' + ($receipt | ConvertTo-Json -Depth 6 -Compress)
    if (-not $receipt.pass) { exit 1 }
}

if ($Mode -eq 'Host') { Invoke-AhpHost }
elseif ($Mode -eq 'Guest') { Invoke-AhpGuest }
