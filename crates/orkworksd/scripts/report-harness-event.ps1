[CmdletBinding()]
param(
    [string]$Marker = "",
    [string]$Status = "",
    [string]$HookFingerprint = "",
    [string]$Event = "",
    # Plan-path mode (ADR 0038): set by Claude's installed PostToolUse
    # Write|Edit hook entry. In this mode the reporter forwards the hook
    # payload's `tool_input.file_path` to `/sessions/:id/plan-path` and
    # skips the generic attention + harness-session POSTs entirely;
    # the sidecar canonicalizes/rejects the path.
    [switch]$ReportPlanPath,
    # Rate-limits mode: set by Claude's installed statusLine command.
    # Forwards only `rate_limits.five_hour` / `seven_day` to
    # `/sessions/:id/rate-limits` and exits silently.
    [switch]$ReportRateLimits
)

# Fixed hook receipt, including capture-only events. Reuse for all transports.
$diagnosticObserved = $null
if ($env:ORKWORKS_CODEX_DIAGNOSTIC_PROTOCOL -ceq "1" -and $Marker -clike "*:codex" -and $Event -cin @("PreToolUse", "PermissionRequest", "PostToolUse")) {
    $diagnosticObserved = [long](([DateTime]::UtcNow.Ticks - 621355968000000000) / 10)
}
$nativeObservedAt = ""
if ($env:ORKWORKS_CODEX_NATIVE_APPROVAL -ceq "1") {
    $nativeObservedAt = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ss.ffffffZ")
}
$payload = ""
try {
    $payload = [Console]::In.ReadToEnd()
} catch {}

$sessionId = $env:ORKWORKS_SESSION_ID
$port = $env:ORKWORKS_PORT

# Plan-path mode: extract `tool_input.file_path`, apply a cheap lexical
# whitelist (Markdown; one of the recognized plan/spec roots), POST once to
# /sessions/:id/plan-path, and exit. The cheap filter is never the authority
# — `report_session_plan_path` canonicalizes and rejects non-Markdown,
# workspace-escaping, symlink-pivoting, and missing files. The filter exists
# only to keep unrelated Write/Edit calls from spamming the route.
if ($ReportPlanPath) {
    if ($sessionId -and $port) {
        try {
            $data = $payload | ConvertFrom-Json
            if ($data -is [System.Management.Automation.PSCustomObject]) {
                $file = ""
                if ($data.tool_input -and $data.tool_input.file_path) {
                    $file = ([string]$data.tool_input.file_path).Trim()
                }
                if ($file) {
                    $isMarkdown = $file -like "*.md"
                    $inSpecsDir = $file -like "*\specs\*" -or $file -like "*/specs/*"
                    $inPlansDir = $file -like "*\docs\superpowers\plans\*" -or $file -like "*/docs/superpowers/plans/*"
                    $inSuperpowerSpecs = $file -like "*\docs\superpowers\specs\*" -or $file -like "*/docs/superpowers/specs/*"
                    if ($isMarkdown -and ($inSpecsDir -or $inPlansDir -or $inSuperpowerSpecs)) {
                        $body = @{ planPath = $file } | ConvertTo-Json -Compress
                        Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$port/sessions/$sessionId/plan-path" `
                            -Headers @{ Authorization = "Bearer $($env:ORKWORKS_REPORT_TOKEN)" } `
                            -ContentType "application/json" -Body $body -TimeoutSec 5 | Out-Null
                    }
                }
            }
        } catch {}
    }
    exit
}

if ($ReportRateLimits) {
    $data = $null
    try {
        $data = $payload | ConvertFrom-Json
    } catch {}
    if ($sessionId -and $port) {
        try {
            if ($data -is [System.Management.Automation.PSCustomObject] -and $data.rate_limits -is [System.Management.Automation.PSCustomObject]) {
                $out = @{}
                foreach ($pair in @(@("five_hour", "fiveHour"), @("seven_day", "sevenDay"))) {
                    $entry = $data.rate_limits.($pair[0])
                    if ($entry -is [System.Management.Automation.PSCustomObject] -and $null -ne $entry.used_percentage -and ($entry.used_percentage -is [int] -or $entry.used_percentage -is [long] -or $entry.used_percentage -is [double] -or $entry.used_percentage -is [decimal])) {
                        $item = @{ usedPercentage = [double]$entry.used_percentage }
                        if ($null -ne $entry.resets_at -and ($entry.resets_at -is [int] -or $entry.resets_at -is [long] -or $entry.resets_at -is [double] -or $entry.resets_at -is [string])) {
                            $item.resetsAt = $entry.resets_at
                        }
                        $out[$pair[1]] = $item
                    }
                }
                if ($out.Count -gt 0) {
                    $body = $out | ConvertTo-Json -Compress
                    Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$port/sessions/$sessionId/rate-limits" `
                        -Headers @{ Authorization = "Bearer $($env:ORKWORKS_REPORT_TOKEN)" } `
                        -ContentType "application/json" -Body $body -TimeoutSec 5 | Out-Null
                }
            }
        } catch {}
    }

    if ($env:ORKWORKS_STATUSLINE_CHAINING -cne "1") {
        $upstreamCommand = ""
        try {
            $projectDir = $env:CLAUDE_PROJECT_DIR
            if (-not $projectDir -and $data -is [System.Management.Automation.PSCustomObject]) {
                if ($data.workspace -is [System.Management.Automation.PSCustomObject] -and $data.workspace.project_dir -is [string] -and $data.workspace.project_dir) {
                    $projectDir = $data.workspace.project_dir
                } elseif ($data.cwd -is [string] -and $data.cwd) {
                    $projectDir = $data.cwd
                }
            }
            if (-not $projectDir) {
                $projectDir = (Get-Location).Path
            }

            $candidates = New-Object System.Collections.Generic.List[string]
            if ($projectDir) {
                $candidates.Add((Join-Path $projectDir ".claude\settings.json"))
            }
            if ($env:CLAUDE_CONFIG_DIR) {
                $candidates.Add((Join-Path $env:CLAUDE_CONFIG_DIR "settings.json"))
            } elseif ($env:USERPROFILE) {
                $candidates.Add((Join-Path $env:USERPROFILE ".claude\settings.json"))
            } elseif ($env:HOME) {
                $candidates.Add((Join-Path $env:HOME ".claude\settings.json"))
            }

            foreach ($candidate in $candidates) {
                if (-not [System.IO.File]::Exists($candidate)) { continue }
                try {
                    $info = [System.IO.FileInfo]::new($candidate)
                    if ($info.Length -gt 262144) { continue }
                    $doc = [System.IO.File]::ReadAllText($candidate, [System.Text.Encoding]::UTF8) | ConvertFrom-Json
                } catch { continue }
                if ($doc -isnot [System.Management.Automation.PSCustomObject]) { continue }
                $slProp = $null
                foreach ($prop in $doc.PSObject.Properties) {
                    if ($prop.Name -ceq "statusLine") { $slProp = $prop; break }
                }
                if ($null -eq $slProp) { continue }
                $sl = $slProp.Value
                if ($null -eq $sl) { break }
                if ($sl -isnot [System.Management.Automation.PSCustomObject]) { continue }
                $cmd = if ($sl.command -is [string]) { $sl.command } else { "" }
                if ($cmd -and ($cmd.Contains("orkworks:harness-integration:") -or $cmd.Contains("--report-rate-limits") -or $cmd.Contains("-ReportRateLimits"))) {
                    continue
                }
                if ($sl.type -ceq "command" -and $cmd.Trim()) {
                    $upstreamCommand = $cmd
                    break
                }
            }
        } catch {}

        if ($upstreamCommand) {
            try {
                function Format-Win32Arg {
                    param([string]$Arg)
                    $escaped = [regex]::Replace($Arg, '(\\*)"', '$1$1\"')
                    $escaped = [regex]::Replace($escaped, '(\\+)$', '$1$1')
                    return '"' + $escaped + '"'
                }
                function Resolve-ClaudeWindowsBash {
                    if ($env:CLAUDE_CODE_GIT_BASH_PATH -and [System.IO.File]::Exists($env:CLAUDE_CODE_GIT_BASH_PATH)) {
                        return $env:CLAUDE_CODE_GIT_BASH_PATH
                    }
                    $git = Get-Command git.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
                    if ($git -and $git.Source) {
                        $gitRoot = Split-Path -Parent (Split-Path -Parent $git.Source)
                        if ($gitRoot) {
                            foreach ($rel in @("bin\bash.exe", "usr\bin\bash.exe")) {
                                $candidate = Join-Path $gitRoot $rel
                                if ([System.IO.File]::Exists($candidate)) { return $candidate }
                            }
                        }
                    }
                    $roots = @($env:ProgramFiles, ${env:ProgramFiles(x86)})
                    if ($env:LOCALAPPDATA) { $roots += (Join-Path $env:LOCALAPPDATA "Programs") }
                    foreach ($root in $roots) {
                        if (-not $root) { continue }
                        foreach ($rel in @("Git\bin\bash.exe", "Git\usr\bin\bash.exe")) {
                            $candidate = Join-Path $root $rel
                            if ([System.IO.File]::Exists($candidate)) { return $candidate }
                        }
                    }
                    $sysRoot = if ($env:SystemRoot) { $env:SystemRoot.TrimEnd('\') } else { "" }
                    $bash = Get-Command bash.exe -CommandType Application -All -ErrorAction SilentlyContinue |
                        Where-Object {
                            $src = $_.Source
                            if (-not $src -or -not [System.IO.File]::Exists($src)) { return $false }
                            $item = Get-Item -LiteralPath $src -ErrorAction SilentlyContinue
                            if (-not $item -or $item.Length -le 0) { return $false }
                            if ($sysRoot -and (
                                $src.StartsWith("$sysRoot\System32\", [StringComparison]::OrdinalIgnoreCase) -or
                                $src.StartsWith("$sysRoot\SysWOW64\", [StringComparison]::OrdinalIgnoreCase)
                            )) {
                                return $false
                            }
                            return $true
                        } |
                        Select-Object -First 1
                    if ($bash -and $bash.Source) { return $bash.Source }
                    return $null
                }

                $psi = [System.Diagnostics.ProcessStartInfo]::new()
                $gitBash = Resolve-ClaudeWindowsBash
                if ($gitBash) {
                    $psi.FileName = $gitBash
                    $psi.Arguments = "-c " + (Format-Win32Arg $upstreamCommand)
                } else {
                    $psPath = if ($env:SystemRoot) {
                        Join-Path $env:SystemRoot "System32\WindowsPowerShell\v1.0\powershell.exe"
                    } else { "" }
                    $psi.FileName = if ($psPath -and [System.IO.File]::Exists($psPath)) { $psPath } else { "powershell.exe" }
                    $encoded = [Convert]::ToBase64String([System.Text.Encoding]::Unicode.GetBytes($upstreamCommand))
                    $psi.Arguments = "-NoProfile -NonInteractive -EncodedCommand $encoded"
                }
                $psi.UseShellExecute = $false
                $psi.RedirectStandardInput = $true
                $psi.RedirectStandardOutput = $true
                $psi.RedirectStandardError = $false
                [void]$psi.Environment.Remove("ORKWORKS_REPORT_TOKEN")
                [void]$psi.Environment.Remove("ORKWORKS_PROMPT_HOOK_GENERATION")
                $psi.Environment["ORKWORKS_STATUSLINE_CHAINING"] = "1"
                $proc = [System.Diagnostics.Process]::Start($psi)
                $outStream = [Console]::OpenStandardOutput()
                $stdoutTask = $proc.StandardOutput.BaseStream.CopyToAsync($outStream)
                $payloadBytes = [System.Text.UTF8Encoding]::new($false).GetBytes($payload)
                try {
                    $proc.StandardInput.BaseStream.Write($payloadBytes, 0, $payloadBytes.Length)
                    $proc.StandardInput.BaseStream.Flush()
                } catch [System.IO.IOException] {}
                try {
                    $proc.StandardInput.Close()
                } catch [System.IO.IOException] {}
                $stdoutTask.Wait()
                $outStream.Flush()
                $proc.WaitForExit()
                exit $proc.ExitCode
            } catch {}
        }
    }
    exit
}

# Claude Code's hook JSON includes a "cwd" field (its own current working
# directory) on every event, alongside "session_id" below. Forwarding it
# lets the sidecar track where the agent is actually working, not just
# where its process was launched (issue #241). Codex's SessionStart payload
# carries other fields too (cwd, hook_event_name, source, ...). The native ID
# may be recovered from any owned Codex hook; SessionStart alone supplies
# lifecycle metadata used by the replacement guard. Copilot's notification payload uses camelCase
# "sessionId" (not "session_id") per
# https://docs.github.com/en/copilot/reference/hooks-reference, alongside its
# own "cwd". $sessionSource doubles as the harness-session
# "source" field below and as the marker for "this event isn't a needs-input
# signal" further down — one extraction point instead of matching $Marker a
# second and third time.
$reportedCwd = ""
$harnessSessionId = ""
$sessionStartSource = ""
$sessionStartEvent = ""
$sessionStartObservedAt = ""
$sessionSource = ""
$promptNotificationType = ""
$claudePromptEventValid = $false
$promptObservedAt = ""
$codexAttention = $false
$codexCaptureOnly = $false
function Get-ExactJsonPropertyValue {
    param($Object, [string]$Name)
    if ($Object -isnot [System.Management.Automation.PSCustomObject]) {
        return $null
    }
    foreach ($property in $Object.PSObject.Properties) {
        if ($property.Name -ceq $Name) {
            # Return the property object so PowerShell's function pipeline
            # cannot enumerate a one-element array value into a scalar.
            return $property;
        }
    }
    return $null
}
function Test-SafeHookString {
    param($Value)
    if ($Value -isnot [string]) { return $false }
    foreach ($character in $Value.ToCharArray()) {
        if ([char]::IsControl($character)) { return $false }
    }
    return $true
}
$attentionPostKind = "not_applicable"
$harnessSessionPostKind = "skipped_no_harness_session_id"
$nativeRegistrationAccepted = $false

if ($Marker -clike "*:claude-code") {
    try {
        $data = $payload | ConvertFrom-Json
        # $data must be a single object, not an array: PowerShell's
        # member-enumeration-over-collections would otherwise return a
        # per-element array of $nulls for `.session_id`/`.cwd` on an array
        # payload, which is truthy for 2+ elements and stringifies to a
        # non-empty, space-joined garbage value instead of failing safely.
        if ($data -is [System.Management.Automation.PSCustomObject]) {
            if (Test-SafeHookString $data.session_id) {
                $harnessSessionId = $data.session_id.Trim()
            }
            if ((Test-SafeHookString $data.cwd) -and $data.cwd) {
                $reportedCwd = ([string]$data.cwd).Trim()
            }
            # Check presence even for null values. Only a matching root
            # SessionStart may add reset evidence to ordinary registration.
            $keys = [string[]]$data.PSObject.Properties.Name
            if ([string]::Equals($Event, "SessionStart", [StringComparison]::Ordinal) -and
                $data.hook_event_name -is [string] -and $data.source -is [string] -and
                [string]::Equals($data.hook_event_name, "SessionStart", [StringComparison]::Ordinal) -and
                [string]::Equals($data.source, "clear", [StringComparison]::Ordinal) -and
                [array]::IndexOf($keys, "hook_event_name") -ge 0 -and
                [array]::IndexOf($keys, "source") -ge 0 -and
                $keys -notcontains "agent_id" -and $keys -notcontains "agent_type" -and
                $keys -notcontains "reason") {
                $sessionStartSource = "clear"
                $sessionStartEvent = "SessionStart"
            }
            $claudePromptEventValid = ($data.hook_event_name -is [string] -and
                $data.hook_event_name -ceq $Event -and $Event -cin @("Notification", "UserPromptSubmit"))
            if ($claudePromptEventValid -and $Event -ceq "Notification" -and $data.notification_type -is [string]) {
                $promptNotificationType = [string]$data.notification_type
            }
        }
    } catch {}
    $sessionSource = "claude_hook"
} elseif ($Marker -clike "*:codex") {
    try {
        $data = $payload | ConvertFrom-Json
        if ($data -is [System.Management.Automation.PSCustomObject] -and (Test-SafeHookString $data.session_id) -and $data.session_id) {
            $harnessSessionId = ([string]$data.session_id).Trim()
        }
        if ($Event -eq "SessionStart" -and $data -is [System.Management.Automation.PSCustomObject] -and $data.source -in @("startup", "resume", "clear", "compact")) {
            $sessionStartSource = [string]$data.source
            $sessionStartEvent = "SessionStart"
        }
    } catch {}
    $sessionSource = "codex_hook"
    if ($Event -in @("PreToolUse", "PostToolUse")) {
        $codexCaptureOnly = $true
        $attentionPostKind = "skipped_capture_only"
        $harnessSessionPostKind = "skipped_capture_only"
    }
    switch ($Event) {
        "UserPromptSubmit" {
            $Status = "working"
            $codexAttention = $true
        }
        "PermissionRequest" {
            $Status = "waiting_for_input"
            $codexAttention = $true
        }
        "Stop" {
            $Status = "idle"
            $codexAttention = $true
        }
    }
} elseif ($Marker -clike "*:copilot") {
    try {
        $data = $payload | ConvertFrom-Json
        if ($data -is [System.Management.Automation.PSCustomObject]) {
            if (Test-SafeHookString $data.sessionId) {
                $harnessSessionId = $data.sessionId.Trim()
            }
            if ((Test-SafeHookString $data.cwd) -and $data.cwd) {
                $reportedCwd = ([string]$data.cwd).Trim()
            }
            if ($Event -eq "sessionStart" -and (Test-SafeHookString $data.source) -and $data.source -ceq "new") {
                $sessionStartSource = "new"
                $sessionStartEvent = "sessionStart"
                if ($data.timestamp -is [ValueType] -and $data.timestamp -isnot [bool] -and $data.timestamp -isnot [DateTime]) {
                    try { $sessionStartObservedAt = [DateTimeOffset]::FromUnixTimeMilliseconds([long]$data.timestamp).UtcDateTime.ToString("yyyy-MM-ddTHH:mm:ss.ffffffZ") } catch {}
                }
            }
            if ($Event -eq "notification" -and $data.notification_type -is [string]) {
                $promptNotificationType = [string]$data.notification_type
            }
            if ($Event -in @("notification", "userPromptSubmitted")) {
                if ($data.timestamp -is [ValueType] -and $data.timestamp -isnot [bool] -and $data.timestamp -isnot [DateTime]) {
                    try { $promptObservedAt = [DateTimeOffset]::FromUnixTimeMilliseconds([long]$data.timestamp).UtcDateTime.ToString("yyyy-MM-ddTHH:mm:ss.ffffffZ") } catch {}
                }
            }
        }
    } catch {}
    $sessionSource = "copilot_hook"
} elseif ($Marker -clike "*:antigravity") {
    # Antigravity hook payloads are camelCase: `conversationId` and `cwd` on
    # every event, `invocationNum` on PreInvocation and `fullyIdle` on Stop
    # (https://antigravity.google/docs/hooks.md).
    $antigravityFirstInvocation = $false
    $antigravityFullyIdle = $false
    try {
        $data = $payload | ConvertFrom-Json
        if ($data -is [System.Management.Automation.PSCustomObject]) {
            if (Test-SafeHookString $data.conversationId) {
                $harnessSessionId = $data.conversationId.Trim()
            }
            if ((Test-SafeHookString $data.cwd) -and $data.cwd) {
                $reportedCwd = ([string]$data.cwd).Trim()
            }
            if ($Event -ceq "PreInvocation" -and $data.invocationNum -is [ValueType] -and $data.invocationNum -isnot [bool] -and $data.invocationNum -eq 0) {
                $antigravityFirstInvocation = $true
            }
            if ($Event -ceq "Stop" -and $data.fullyIdle -is [bool] -and $data.fullyIdle) {
                $antigravityFullyIdle = $true
            }
        }
    } catch {}
    $sessionSource = "antigravity_hook"
}

# Antigravity reports identity once per conversation (SessionStart, or the
# first PreInvocation if that report was lost) and attention from PreInvocation
# (working, every model call) and a fully idle Stop. Its hooks may print JSON
# that steers the agent, so the reporter prints nothing. Needs-You is not a
# hook signal, so no waiting status is ever reported here.
if ($sessionSource -eq "antigravity_hook") {
    if ($sessionId -and $port) {
        $antigravityHeaders = @{}
        if ($env:ORKWORKS_REPORT_TOKEN) {
            $antigravityHeaders["Authorization"] = "Bearer $($env:ORKWORKS_REPORT_TOKEN)"
        }
        if ($harnessSessionId -and ($Event -ceq "SessionStart" -or $antigravityFirstInvocation)) {
            try {
                $sessionReport = [ordered]@{ harnessSessionId = $harnessSessionId; source = "antigravity_hook"; confidence = 0.98 }
                if ($reportedCwd) {
                    $sessionReport["cwd"] = $reportedCwd
                }
                Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$port/sessions/$sessionId/harness-session" `
                    -Headers $antigravityHeaders -ContentType "application/json" `
                    -Body ($sessionReport | ConvertTo-Json -Compress) -TimeoutSec 5 | Out-Null
            } catch {}
        }
        $antigravityStatus = ""
        if ($Event -ceq "PreInvocation") {
            $antigravityStatus = "working"
        } elseif ($Event -ceq "Stop" -and $antigravityFullyIdle) {
            $antigravityStatus = "idle"
        }
        if ($antigravityStatus -and $env:ORKWORKS_REPORT_TOKEN) {
            try {
                $attention = [ordered]@{
                    status = $antigravityStatus
                    source = "antigravity_hook"
                    event = $Event
                    observedAt = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ss.ffffffZ")
                }
                if ($reportedCwd) {
                    $attention["cwd"] = $reportedCwd
                }
                Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$port/sessions/$sessionId/attention" `
                    -Headers $antigravityHeaders -ContentType "application/json" `
                    -Body ($attention | ConvertTo-Json -Compress) -TimeoutSec 5 | Out-Null
            } catch {}
        }
    }
    exit 0
}

# Native envelopes contain only closed bounded scalar evidence. Required
# proof/publish failure preserves the ordinary immediate permission HTTP path.
$nativePermissionSpooled = $false
if ($sessionSource -eq "codex_hook" -and $env:ORKWORKS_CODEX_NATIVE_APPROVAL -ceq "1" -and
    $env:ORKWORKS_CODEX_SESSION_REPORT_DIR -and $env:ORKWORKS_REPORT_TOKEN -and $sessionId -and
    $Event -cin @("PreToolUse", "PermissionRequest", "PostToolUse", "Stop", "UserPromptSubmit")) {
    $temporaryApproval = $null
    try {
        $nativeData = $payload | ConvertFrom-Json
        $rootProperty = Get-ExactJsonPropertyValue $nativeData "session_id"
        $rootId = if ($null -ne $rootProperty) { $rootProperty.Value } else { $null }
        if ($rootId -isnot [string] -or $rootId -cnotmatch "\A[A-Za-z0-9_-]{1,128}\z" -or
            $HookFingerprint -cnotmatch "\A[a-f0-9]{64}\z") { throw "invalid scalar proof" }
        $approval = @{ rootId = $rootId; event = $Event; observedAt = $nativeObservedAt; hookFingerprint = $HookFingerprint; turnId = $null; toolUseId = $null }
        foreach ($pair in @(@("turn_id", "turnId"), @("tool_use_id", "toolUseId"))) {
            $property = Get-ExactJsonPropertyValue $nativeData $pair[0]
            if ($null -ne $property -and $property.Value -is [string] -and
                $property.Value -cmatch "\A[A-Za-z0-9_-]{1,128}\z") {
                $approval[$pair[1]] = $property.Value
            }
        }
        $bytes = [System.Text.Encoding]::UTF8.GetBytes((@{ approval = $approval } | ConvertTo-Json -Compress -Depth 4))
        if ($bytes.Length -gt 4096) { throw "oversized envelope" }
        $temporaryApproval = Join-Path $env:ORKWORKS_CODEX_SESSION_REPORT_DIR (".pending-" + [guid]::NewGuid().ToString("N"))
        $stream = [System.IO.File]::Open($temporaryApproval, [System.IO.FileMode]::CreateNew, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
        try {
            $stream.Write($bytes, 0, $bytes.Length)
            $stream.Flush($true)
        } finally { $stream.Dispose() }
        $publishedApproval = $null
        for ($slot = 0; $slot -lt 64; $slot++) {
            $candidate = Join-Path $env:ORKWORKS_CODEX_SESSION_REPORT_DIR ("approval-{0:D2}.json" -f $slot)
            try {
                [System.IO.File]::Move($temporaryApproval, $candidate)
                $publishedApproval = $candidate
                break
            } catch [System.IO.IOException] {
                if (-not [System.IO.File]::Exists($candidate)) { throw }
            }
        }
        if (-not $publishedApproval) { throw "native approval mailbox is full" }
        $temporaryApproval = $null
        if ($Event -ceq "PermissionRequest") {
            $nativePermissionSpooled = $true
            $attentionPostKind = "enqueued"
        }
    } catch {
        if ($temporaryApproval -and [System.IO.File]::Exists($temporaryApproval)) {
            try { [System.IO.File]::Delete($temporaryApproval) } catch {}
        }
    }
}

# The timeout below bounds the whole request; Invoke-RestMethod has no
# separate fast-fail connect-phase timeout the way curl's --connect-timeout
# does, so a hung connect (not just a slow response) still costs the full
# 5 seconds here.
#
# Codex's SessionStart event captures identity only. Turn events carry their
# explicit normalized status and provenance so the sidecar can validate the
# deterministic signal without trusting mutable payload text.
if (-not $nativePermissionSpooled -and -not $codexCaptureOnly -and $sessionId -and $port -and $sessionSource -eq "codex_hook" -and $codexAttention) {
    try {
        $observedAt = $nativeObservedAt
        if (-not $observedAt) { $observedAt = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ss.ffffffZ") }
        $attention = @{ status = $Status; observedAt = $observedAt }
        if ($reportedCwd) {
            $attention["cwd"] = $reportedCwd
        }
        if ($sessionSource -eq "codex_hook") {
            $attention["source"] = $sessionSource
            $attention["event"] = $Event
            if ($HookFingerprint) {
                $attention["hookFingerprint"] = $HookFingerprint
            }
        }
        $attentionBody = $attention | ConvertTo-Json -Compress
        Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$port/sessions/$sessionId/attention" `
            -Headers @{ Authorization = "Bearer $($env:ORKWORKS_REPORT_TOKEN)" } `
            -ContentType "application/json" -Body $attentionBody -TimeoutSec 5 | Out-Null
        $attentionPostKind = "posted"
    } catch {
        $attentionPostKind = "failed"
    }
} elseif (-not $nativePermissionSpooled -and $sessionSource -eq "codex_hook" -and $codexAttention) {
    $attentionPostKind = "skipped_missing_environment"
}

if (-not $codexCaptureOnly -and $sessionId -and $port -and $harnessSessionId -and $sessionSource -and `
    ($sessionSource -eq "codex_hook" -or ($env:ORKWORKS_REPORT_TOKEN -and $env:ORKWORKS_PROMPT_HOOK_GENERATION))) {
    try {
        $sessionReport = @{ harnessSessionId = $harnessSessionId; source = $sessionSource; confidence = 0.98 }
        if ($sessionSource -eq "codex_hook" -and $HookFingerprint) {
            $sessionReport["hookFingerprint"] = $HookFingerprint
        }
        if ($sessionSource -in @("claude_hook", "copilot_hook")) {
            $sessionReport["promptHookGeneration"] = $env:ORKWORKS_PROMPT_HOOK_GENERATION
            if ($reportedCwd) {
                $sessionReport["cwd"] = $reportedCwd
            }
        }
        if ($sessionStartSource) {
            $sessionReport["sessionStartSource"] = $sessionStartSource
            $sessionReport["sessionStartEvent"] = $sessionStartEvent
            if ($sessionSource -eq "copilot_hook") {
                $sessionReport["sessionStartObservedAt"] = $sessionStartObservedAt
            }
        }
        $sessionBody = $sessionReport | ConvertTo-Json -Compress
        $reportSpooled = $false
        if ($sessionSource -eq "codex_hook" -and $env:ORKWORKS_CODEX_SESSION_REPORT_DIR) {
            $temporaryReport = $null
            try {
                $envelopeBody = @{ report = $sessionReport } | ConvertTo-Json -Compress -Depth 8
                $bytes = [System.Text.Encoding]::UTF8.GetBytes($envelopeBody)
                if ($bytes.Length -le 4096) {
                    $directory = $env:ORKWORKS_CODEX_SESSION_REPORT_DIR
                    $temporaryReport = Join-Path $directory (".pending-" + [guid]::NewGuid().ToString("N"))
                    $publishedReport = Join-Path $directory ([guid]::NewGuid().ToString("N") + ".json")
                    [System.IO.File]::WriteAllBytes($temporaryReport, $bytes)
                    [System.IO.File]::Move($temporaryReport, $publishedReport)
                    $reportSpooled = $true
                }
            } catch {
                if ($temporaryReport -and [System.IO.File]::Exists($temporaryReport)) {
                    try { [System.IO.File]::Delete($temporaryReport) } catch {}
                }
            }
        }
        if (-not $reportSpooled) {
            $sessionHeaders = @{}
            if ($env:ORKWORKS_REPORT_TOKEN) {
                $sessionHeaders["Authorization"] = "Bearer $($env:ORKWORKS_REPORT_TOKEN)"
            }
            $startupRetry = $sessionSource -eq "claude_hook" -and $Event -eq "SessionStart"
            $attempts = if ($startupRetry) { 3 } else { 1 }
            $requestTimeout = if ($startupRetry) { 2 } else { 5 }
            for ($attempt = 1; $attempt -le $attempts; $attempt++) {
                try {
                    Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$port/sessions/$sessionId/harness-session" `
                        -Headers $sessionHeaders -ContentType "application/json" -Body $sessionBody -TimeoutSec $requestTimeout | Out-Null
                    break
                } catch {
                    $responseStatus = if ($_.Exception.Response) { [int]$_.Exception.Response.StatusCode } else { 0 }
                    if ($attempt -ge $attempts -or $responseStatus -notin @(0, 503)) { throw }
                    Start-Sleep -Milliseconds 200
                }
            }
        }
        if ($sessionSource -in @("claude_hook", "copilot_hook")) {
            $nativeRegistrationAccepted = $true
        }
        $harnessSessionPostKind = if ($reportSpooled) { "enqueued" } else { "posted" }
    } catch {
        $harnessSessionPostKind = "failed"
    }
} elseif ($sessionSource -eq "codex_hook" -and -not $codexCaptureOnly) {
    if (-not $harnessSessionId) {
        $harnessSessionPostKind = "skipped_no_harness_session_id"
    } else {
        $harnessSessionPostKind = "skipped_missing_environment"
    }
} elseif ($sessionSource -in @("claude_hook", "copilot_hook") -and -not $codexCaptureOnly) {
    $harnessSessionPostKind = if (-not $harnessSessionId) { "skipped_no_harness_session_id" } else { "skipped_missing_authority_environment" }
}

# Registration must succeed before prompt or Copilot submission reports.
# The sidecar keeps submissions inert until prompt authority has activated.
$promptNotificationAllowed = $false
$promptStatus = "waiting_for_input"
if ($sessionSource -eq "claude_hook" -and $claudePromptEventValid -and $Event -ceq "Notification") {
    if ($promptNotificationType -cin @("permission_prompt", "elicitation_dialog", "elicitation_url_dialog")) {
        $promptNotificationAllowed = $true
    } elseif ($promptNotificationType -ceq "idle_prompt") {
        $promptNotificationAllowed = $true
        $promptStatus = "idle"
    } elseif ($promptNotificationType -cin @("elicitation_response", "elicitation_complete")) {
        $promptNotificationAllowed = $true
        $promptStatus = "working"
    }
} elseif ($sessionSource -eq "claude_hook" -and $claudePromptEventValid -and $Event -ceq "UserPromptSubmit") {
    $promptNotificationAllowed = $true
    $promptStatus = "working"
} elseif ($sessionSource -eq "copilot_hook" -and $Event -eq "notification" -and $promptNotificationType -in @("permission_prompt", "elicitation_dialog")) {
    $promptNotificationAllowed = $true
} elseif ($sessionSource -eq "copilot_hook" -and $Event -eq "userPromptSubmitted" -and $promptObservedAt) {
    $promptNotificationAllowed = $true
    $promptStatus = "working"
}
if ($nativeRegistrationAccepted -and $promptNotificationAllowed -and $sessionId -and $port) {
    try {
        $attention = @{
            status = $promptStatus
            source = $sessionSource
            event = $Event
            harnessSessionId = $harnessSessionId
            promptHookGeneration = $env:ORKWORKS_PROMPT_HOOK_GENERATION
        }
        if ($promptNotificationType) {
            $attention["notificationType"] = $promptNotificationType
        }
        if ($sessionSource -eq "copilot_hook" -and $promptObservedAt) {
            $attention["observedAt"] = $promptObservedAt
        }
        if ($reportedCwd) {
            $attention["cwd"] = $reportedCwd
        }
        $attentionBody = $attention | ConvertTo-Json -Compress
        Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$port/sessions/$sessionId/attention" `
            -Headers @{ Authorization = "Bearer $($env:ORKWORKS_REPORT_TOKEN)" } `
            -ContentType "application/json" -Body $attentionBody -TimeoutSec 5 | Out-Null
        $attentionPostKind = "posted"
    } catch {
        $attentionPostKind = "failed"
    }
}

if ($diagnosticObserved -and $sessionSource -eq "codex_hook") {
    $previousEncoding = $OutputEncoding
    try {
        $python = Get-Command python.exe -CommandType Application -All -ErrorAction SilentlyContinue |
            Where-Object { (Get-Item -LiteralPath $_.Source -ErrorAction SilentlyContinue).Length -gt 0 } |
            Select-Object -First 1
        if ($python) {
            $OutputEncoding = [System.Text.UTF8Encoding]::new($false)
            $payload | & $python.Source -I -B (Join-Path $PSScriptRoot "session-metadata.py") hook-diagnostic $Event $attentionPostKind $diagnosticObserved *> $null
        }
    } catch {} finally { $OutputEncoding = $previousEncoding }
}

# The host hook delivers context; worktree reporting runs in the agent tool context.
# Native Windows installs expose python.exe; a zero-length WindowsApps alias
# is not an interpreter and can trigger an interactive app picker.
if (($sessionSource -in @("codex_hook", "claude_hook") -and $Event -eq "SessionStart") -or
    ($sessionSource -eq "copilot_hook" -and $Event -eq "sessionStart")) {
    $python = Get-Command python.exe -CommandType Application -All -ErrorAction SilentlyContinue |
        Where-Object { (Get-Item -LiteralPath $_.Source -ErrorAction SilentlyContinue).Length -gt 0 } |
        Select-Object -First 1
    if (-not $python) { return }
}
if ($sessionSource -eq "codex_hook" -and $Event -eq "SessionStart") {
    $instructionMode = if ($env:ORKWORKS_SESSION_METADATA_API_VERSION -ceq "1" -or (Test-Path Env:ORKWORKS_SESSION_STORAGE_PROTOCOL)) { "instructions" } else { "worktree-instructions" }
    & $python.Source (Join-Path $PSScriptRoot "session-metadata.py") $instructionMode
} elseif ($sessionSource -eq "claude_hook" -and $Event -eq "SessionStart") {
    & $python.Source (Join-Path $PSScriptRoot "session-metadata.py") "worktree-instructions"
} elseif ($sessionSource -eq "copilot_hook" -and $Event -eq "sessionStart") {
    # Copilot consumes additionalContext at the root; do not grant general metadata instructions.
    $worktreeContext = & $python.Source (Join-Path $PSScriptRoot "session-metadata.py") "worktree-instructions"
    if ($worktreeContext) {
        $context = $worktreeContext | ConvertFrom-Json
        @{ additionalContext = $context.hookSpecificOutput.additionalContext } | ConvertTo-Json -Compress
    }
}
