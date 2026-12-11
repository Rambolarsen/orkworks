$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'ahp_hosted_native.ps1')

function Reject([scriptblock]$Action) {
    $rejected = $false
    try { & $Action | Out-Null } catch { $rejected = $true }
    if (-not $rejected) { throw 'Expected refusal.' }
}
function Clone($Value) { $Value | ConvertTo-Json -Depth 15 | ConvertFrom-Json }

$pins = Get-AhpPins
if ($pins.commit -cne 'fd90a6deb021003d28f232fd2199a70348aa3d28' -or $pins.archives.Count -ne 2) {
    throw 'Candidate changed.'
}
$image = [pscustomobject]@{
    Id = 'a' * 64; Name = '/ahp-test'; Image = $pins.imageId
    Config = @{ User = 'ContainerUser'; Env = @() }
    HostConfig = @{ Isolation = 'process'; NetworkMode = 'none'; Binds = @(); PortBindings = @{}; SecurityOpt = @() }
    Mounts = @()
    NetworkSettings = @{ Networks = @{ none = @{ EndpointID = ''; IPAddress = ''; GlobalIPv6Address = '' } }; Ports = @{} }
}
Assert-AhpContainer (Clone $image) 'ahp-test'
$nullPorts = Clone $image
$nullPorts.HostConfig.PortBindings = $null
$nullPorts.NetworkSettings.Ports = $null
Assert-AhpContainer $nullPorts 'ahp-test'
$missingMounts = Clone $image
$missingMounts.PSObject.Properties.Remove('Mounts')
Reject { Assert-AhpContainer $missingMounts 'ahp-test' }

foreach ($mutation in @(
    { $x.Image = 'other' }, { $x.Config.User = 'ContainerAdministrator' },
    { $x.Config.Env = @('GH_TOKEN=synthetic') }, { $x.HostConfig.NetworkMode = 'nat' },
    { $x.HostConfig.Isolation = 'hyperv' }, { $x.HostConfig.Binds = @('fake') },
    { $x.HostConfig.PortBindings = @{ '80/tcp' = @() } }, { $x.HostConfig.SecurityOpt = @('fake') },
    { $x.Mounts = @(@{ Source = 'fake' }) }, { $x.NetworkSettings.Networks.none.EndpointID = 'attached' },
    { $x.NetworkSettings.Networks | Add-Member NoteProperty nat @{ EndpointID = 'attached' } },
    { $x.Name = '/foreign' }
)) {
    $x = Clone $image
    & $mutation
    Reject { Assert-AhpContainer $x 'ahp-test' }
}
Assert-AhpNetwork @('127.0.0.1', '::1') @(1) @(1,1) $true
Reject { Assert-AhpNetwork @('127.0.0.1','10.0.0.2') @(1) @(1) $true }
Reject { Assert-AhpNetwork @('127.0.0.1') @(1) @(2) $true }
Reject { Assert-AhpNetwork @('127.0.0.1') @() @(1) $true }
Reject { Assert-AhpNetwork @('127.0.0.1') @(1) @(1) $false }
Reject { Assert-AhpNetwork @('127.0.0.1') @(1) @() $true }

$entry = [pscustomobject]@{
    schemaVersion=2; type='standalone'; pid=42; instanceId='de82b690-c0b6-4de0-93ab-b0fb670a8a47'; connectionToken='fixture-token'
    endpoint=[pscustomobject]@{type='tcp';host='127.0.0.1';port=12345}
}
Assert-AhpEndpoint $entry 42 'fixture-token'
foreach ($mutation in @(
    { $x.pid=43 }, { $x.schemaVersion=1 }, { $x.type='editor' },
    { $x.instanceId='invalid' }, { $x.connectionToken='wrong' },
    { $x.endpoint.host='0.0.0.0' }, { $x.endpoint.port=0 }, { $x.endpoint.type='socket' }
)) { $x=Clone $entry; & $mutation; Reject { Assert-AhpEndpoint $x 42 'fixture-token' } }

$init = Get-AhpMessage 'initialize' 1 | ConvertFrom-Json
if ($init.method -cne 'initialize' -or $init.params.protocolVersions[0] -cne '1.1.0' -or $init.params.initialSubscriptions[0] -cne 'ahp-root://' -or $init.id -ne 1) { throw 'Bad initialize shape.' }
$list = Get-AhpMessage 'listSessions' 2 | ConvertFrom-Json
if ($list.params.PSObject.Properties.Count -ne 1 -or $list.params.channel -cne 'ahp-root://') { throw 'Bad list.' }
$unsub = Get-AhpMessage 'unsubscribe' 0 | ConvertFrom-Json
if ($unsub.PSObject.Properties.Name -contains 'id' -or $unsub.params.channel -cne 'ahp-root://') { throw 'Bad unsubscribe.' }
Reject { Get-AhpMessage 'dispatch' 1 }
Assert-AhpReply '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"1.1.0"}}' 1 'initialize'
Assert-AhpReply '{"jsonrpc":"2.0","id":2,"result":{"items":[]}}' 2 'listSessions'
foreach ($bad in @(
    '{"jsonrpc":"2.0","id":2,"result":{"items":[{}]}}',
    '{"jsonrpc":"2.0","id":2,"result":{"items":null}}',
    '{"jsonrpc":"2.0","id":2,"result":{"items":{}}}',
    '{"jsonrpc":"2.0","id":2,"result":{"items":[],"nextCursor":null}}',
    '{"jsonrpc":"2.0","id":1,"result":{"items":[]}}',
    '{"jsonrpc":"2.0","id":2,"method":"resource/read","params":{}}',
    '{"jsonrpc":"2.0","id":"2","result":{"items":[]}}',
    '[{"jsonrpc":"2.0","id":2,"result":{"items":[]}}]'
)) { Reject { Assert-AhpReply $bad 2 'listSessions' } }
Reject { Assert-AhpReply '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"1.2.0"}}' 1 'initialize' }
Reject { Assert-AhpReply (' ' * (1MB+1)) 1 'initialize' }
Reject { Assert-AhpReply '{"jsonrpc":["2.0"],"id":1,"result":{"protocolVersion":"1.1.0"}}' 1 'initialize' }
Reject { Assert-AhpReply '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":["1.1.0"]}}' 1 'initialize' }
Reject { Assert-AhpReply '{"JSONRPC":"2.0","id":1,"result":{"protocolVersion":"1.1.0"}}' 1 'initialize' }
Reject { Assert-AhpReply '{"jsonrpc":"2.0","id":1,"result":{"ProtocolVersion":"1.1.0"}}' 1 'initialize' }
Reject { Assert-AhpReply '{"jsonrpc":"2.0","id":2,"result":{"Items":[]}}' 2 'listSessions' }

if ((Get-AhpZipRelativePath 'vscode-server-win32-x64/bin/code-server.cmd' 'vscode-server-win32-x64') -cne 'bin\code-server.cmd') { throw 'Unexpected ZIP path.' }
foreach ($bad in @('other/file','vscode-server-win32-x64/../file','vscode-server-win32-x64/C:/file','vscode-server-win32-x64/x./file','vscode-server-win32-x64/x\file','vscode-server-win32-x64/a//b','vscode-server-win32-x64/CON')) {
    Reject { Get-AhpZipRelativePath $bad 'vscode-server-win32-x64' }
}
if ((Get-AhpZipRelativePath 'code.exe' '') -cne 'code.exe') { throw 'Unexpected CLI ZIP member.' }

$good = [pscustomobject]@{
    pass=$true; stage='passed'; isolationVerified=$true; nativeHostStarted=$true
    denied=$true; protocolVersion='1.1.0'; emptyCatalogues=2; reconnected=$true
    unsubscribeSent=$true; normalClose=$true; hostExited=$true; elapsedSeconds=20
    unexpected='never-retained'
}
$clean = Assert-AhpGuestReceipt $good
if ($clean.Contains('unexpected')) { throw 'Unexpected receipt field retained.' }
foreach ($field in 'isolationVerified','nativeHostStarted','denied','reconnected','unsubscribeSent','normalClose','hostExited') {
    $x=Clone $good; $x.$field=$false
    Reject { Assert-AhpGuestReceipt $x }
}
$x=Clone $good; $x.emptyCatalogues=1; Reject { Assert-AhpGuestReceipt $x }
$x=Clone $good; $x.stage='unsafe'; Reject { Assert-AhpGuestReceipt $x }
$x=Clone $good; $x.elapsedSeconds=91; Reject { Assert-AhpGuestReceipt $x }
# The non-dispatch guard runs without touching Docker, files or network.
$oldEvent=$env:GITHUB_EVENT_NAME
try {
    $env:GITHUB_EVENT_NAME='pull_request'
    Reject { Invoke-AhpHost }
} finally { $env:GITHUB_EVENT_NAME=$oldEvent }
$synthetic = New-TemporaryFile
try {
    [IO.File]::WriteAllText($synthetic.FullName,'synthetic')
    $sha = (Get-FileHash -LiteralPath $synthetic.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    Assert-AhpFile $synthetic.FullName $sha 9
    Reject { Assert-AhpFile $synthetic.FullName ('0' * 64) }
    Reject { Assert-AhpFile $synthetic.FullName $sha 8 }
} finally { Remove-Item -LiteralPath $synthetic.FullName }
# A cleanup candidate is never selected from a malformed or foreign inventory.
$id = 'a' * 64
if ((Select-AhpCleanupId @($id) $id) -cne $id) { throw 'Owned cleanup ID not selected.' }
if (Select-AhpCleanupId @() $id) { throw 'A nonexistent container was selected.' }
Reject { Select-AhpCleanupId @($id,('b' * 64)) $id }
Reject { Select-AhpCleanupId @('b' * 64) $id }
Reject { Select-AhpCleanupId @('invalid') $null }
$x=Clone $good; $x.protocolVersion=@('1.1.0'); Reject { Assert-AhpGuestReceipt $x }
$x=Clone $good; $x.stage=@('passed'); Reject { Assert-AhpGuestReceipt $x }
$x=Clone $good; $x.nativeHostStarted=$null; Reject { Assert-AhpGuestReceipt $x }
'AHP synthetic gate, protocol, ZIP and receipt tests passed.'


# Receive actual fixture frame handling through an in-memory fake socket, no
# listener, native process or network activity.
function New-SyntheticSocket([object[]]$Frames) {
    $fake = [pscustomobject]@{frames=$Frames; index=0}
    $fake | Add-Member ScriptMethod ReceiveAsync {
        param($segment,$token)
        if ($this.index -ge $this.frames.Count) { throw 'unexpected additional receive' }
        $frame = $this.frames[$this.index]
        $this.index++
        [Array]::Copy($frame.bytes,0,$segment.Array,$segment.Offset,$frame.bytes.Length)
        [Threading.Tasks.Task]::FromResult([Net.WebSockets.WebSocketReceiveResult]::new(
            $frame.bytes.Length,$frame.type,$frame.end))
    }
    $fake
}
$textType = [Net.WebSockets.WebSocketMessageType]::Text
$encoder = [Text.Encoding]::UTF8
$frames = @(
    @{bytes=$encoder.GetBytes('{"jsonrpc":"2.0",');type=$textType;end=$false},
    @{bytes=$encoder.GetBytes('"id":2,"result":{"items":[]}}');type=$textType;end=$true}
)
Receive-AhpReply (New-SyntheticSocket $frames) 2 'listSessions'
Reject { Receive-AhpReply (New-SyntheticSocket @(@{bytes=[byte[]]@(1);type=[Net.WebSockets.WebSocketMessageType]::Binary;end=$true})) 2 'listSessions' }
$oversize = @(1..129 | ForEach-Object { @{bytes=[byte[]]::new(8192);type=$textType;end=($_ -eq 129)} })
Reject { Receive-AhpReply (New-SyntheticSocket $oversize) 2 'listSessions' }
if ((Get-AhpFailureCode 'private-token-bearing-error') -cne 'fixture-error') { throw 'Raw failure leaked.' }
'AHP synthetic frame aggregate and binary refusal checks passed.'
