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
    if ($sessionId -and $port) {
        try {
            $data = $payload | ConvertFrom-Json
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
$codexPayloadCapture = $null
$safeCodexPayloadKeys = @("hook_event_name", "model", "permission_mode", "turn_id", "tool_name", "tool_use_id", "tool_response")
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
    if ($Event -in @("PreToolUse", "PermissionRequest", "PostToolUse")) {
        # Always append a current event, even when JSON is malformed or is not
        # an object, so an older event cannot masquerade as this invocation.
        $codexPayloadCapture = @{
            event = $Event
            payloadKeys = @()
            payloadScalars = @{}
        }
    }
    try {
        $data = $payload | ConvertFrom-Json
        if ($data -is [System.Management.Automation.PSCustomObject] -and (Test-SafeHookString $data.session_id) -and $data.session_id) {
            $harnessSessionId = ([string]$data.session_id).Trim()
        }
        if ($data -is [System.Management.Automation.PSCustomObject] -and $Event -in @("PreToolUse", "PermissionRequest", "PostToolUse")) {
            $payloadKeys = @(
                $data.PSObject.Properties.Name | Where-Object {
                    $_ -cin $safeCodexPayloadKeys
                } | Sort-Object -Unique | Select-Object -First 64
            )
            $payloadScalars = @{}
            foreach ($key in @("hook_event_name", "permission_mode", "turn_id", "tool_name", "tool_use_id")) {
                $property = Get-ExactJsonPropertyValue $data $key
                $value = $null
                if ($null -ne $property) {
                    $value = $property.Value
                }
                if ($key -eq "tool_use_id") {
                    if ($value -is [string] -and $value.Length -le 128) {
                        $payloadScalars[$key] = $value
                    }
                } elseif ($null -ne $value -and $value -is [string] -and $value.Length -le 128) {
                    $payloadScalars[$key] = $value
                } elseif ($null -ne $value -and $value -is [ValueType]) {
                    $payloadScalars[$key] = $value
                }
            }
            $codexPayloadCapture = @{
                event = $Event
                payloadKeys = $payloadKeys
                payloadScalars = $payloadScalars
            }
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

# Keep the same private redacted local diagnostic as the POSIX reporter. Its
# capture-only exception stores a bounded ordered sequence of at most 16
# PreToolUse/PermissionRequest/PostToolUse records, with allowlisted top-level key names
# and only hook_event_name, permission_mode, turn_id, tool_name, and bounded
# tool_use_id scalar values. Never store tool_input, transcript_path, cwd,
# session IDs, tokens, arbitrary free text, full payloads, or response bodies.
if ($sessionSource -eq "codex_hook" -and $HOME) {
    $diagnosticDirectory = Join-Path $HOME ".orkworks/hook-scripts"
    $diagnosticPath = Join-Path $diagnosticDirectory "report-harness-event-diagnostic.json"
    $diagnosticMutex = $null
    $temporaryDiagnostic = $null
    function Set-PrivateDiagnosticAcl {
        param([string]$Path)
        if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) {
            $identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
            $acl = New-Object System.Security.AccessControl.FileSecurity
            $acl.SetAccessRuleProtection($true, $false)
            $acl.SetOwner($identity.User)
            $rule = [System.Security.AccessControl.FileSystemAccessRule]::new(
                $identity.User,
                [System.Security.AccessControl.FileSystemRights]::FullControl,
                [System.Security.AccessControl.AccessControlType]::Allow
            )
            $acl.SetAccessRule($rule)
            Set-Acl -LiteralPath $Path -AclObject $acl
        }
    }
    function Get-PrivateDiagnosticResult {
        param($Value)
        $result = $Value.result
        if ($result -in @("posted", "failed", "enqueued", "skipped_no_harness_session_id", "skipped_missing_environment", "skipped_capture_only", "not_applicable")) {
            return @{ result = $result }
        }
        return @{ result = "not_applicable" }
    }
    try {
        [System.IO.Directory]::CreateDirectory($diagnosticDirectory) | Out-Null
        # A named mutex serializes the read/merge/replace transaction without
        # leaving a lock file whose ACL or inode lifecycle must be managed.
        $diagnosticMutex = [System.Threading.Mutex]::new($false, "Local\OrkWorks.ReportHarnessEventDiagnostic")
        try {
            $null = $diagnosticMutex.WaitOne()
        } catch [System.Threading.AbandonedMutexException] {
            # WaitOne throws only after granting ownership of an abandoned mutex.
        }
        $captures = [System.Collections.Generic.List[object]]::new()
        if ([System.IO.File]::Exists($diagnosticPath)) {
            try {
                $previous = [System.IO.File]::ReadAllText($diagnosticPath) | ConvertFrom-Json
                $oldCaptures = $previous.codexPayloadCapture
                foreach ($old in @($oldCaptures)) {
                    if ($old.event -notin @("PreToolUse", "PermissionRequest", "PostToolUse")) {
                        continue
                    }
                    $oldKeys = @($old.payloadKeys | Where-Object {
                        $_ -is [string] -and $_ -cin $safeCodexPayloadKeys
                    } | Sort-Object -Unique | Select-Object -First 64)
                    $oldScalars = @{}
                    foreach ($key in @("hook_event_name", "permission_mode", "turn_id", "tool_name", "tool_use_id")) {
                        $property = Get-ExactJsonPropertyValue $old.payloadScalars $key
                        $value = $null
                        if ($null -ne $property) {
                            $value = $property.Value
                        }
                        if ($key -eq "tool_use_id") {
                            if ($value -is [string] -and $value.Length -le 128) {
                                $oldScalars[$key] = $value
                            }
                        } elseif ($null -ne $value -and $value -is [string] -and $value.Length -le 128) {
                            $oldScalars[$key] = $value
                        } elseif ($null -ne $value -and $value -is [ValueType]) {
                            $oldScalars[$key] = $value
                        }
                    }
                    $captures.Add(@{
                        event = $old.event
                        payloadKeys = $oldKeys
                        payloadScalars = $oldScalars
                        attentionPost = Get-PrivateDiagnosticResult $old.attentionPost
                        harnessSessionPost = Get-PrivateDiagnosticResult $old.harnessSessionPost
                    })
                }
            } catch {}
        }
        if ($Event -in @("PreToolUse", "PermissionRequest", "PostToolUse")) {
            $codexPayloadCapture["attentionPost"] = @{ result = $attentionPostKind }
            $codexPayloadCapture["harnessSessionPost"] = @{ result = $harnessSessionPostKind }
            $captures.Add($codexPayloadCapture)
        }
        $captures = @($captures.ToArray() | Select-Object -Last 16)
        $record = @{
            event = $(if ($Event -in @("SessionStart", "UserPromptSubmit", "PreToolUse", "PermissionRequest", "PostToolUse", "Stop")) { $Event } else { "Unknown" })
            harnessSessionIdParsed = [bool]$harnessSessionId
            orkworksSessionIdPresent = [bool]$sessionId
            portPresent = [bool]$port
            reportTokenPresent = [bool]$env:ORKWORKS_REPORT_TOKEN
            attentionPost = @{ result = $attentionPostKind }
            harnessSessionPost = @{ result = $harnessSessionPostKind }
            codexPayloadCapture = @($captures)
        }
        $diagnosticBody = $record | ConvertTo-Json -Compress -Depth 8
        $temporaryDiagnostic = Join-Path $diagnosticDirectory (".report-harness-event-" + [guid]::NewGuid().ToString("N"))
        $stream = [System.IO.File]::Open($temporaryDiagnostic, [System.IO.FileMode]::CreateNew, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
        $stream.Dispose()
        Set-PrivateDiagnosticAcl $temporaryDiagnostic
        [System.IO.File]::WriteAllText($temporaryDiagnostic, $diagnosticBody, [System.Text.UTF8Encoding]::new($false))

        if ([System.IO.File]::Exists($diagnosticPath)) {
            Set-PrivateDiagnosticAcl $diagnosticPath
            [System.IO.File]::Replace($temporaryDiagnostic, $diagnosticPath, $null)
        } else {
            [System.IO.File]::Move($temporaryDiagnostic, $diagnosticPath)
        }
        Set-PrivateDiagnosticAcl $diagnosticPath
        $temporaryDiagnostic = $null
    } catch {
        if ($temporaryDiagnostic -and [System.IO.File]::Exists($temporaryDiagnostic)) {
            try { [System.IO.File]::Delete($temporaryDiagnostic) } catch {}
        }
    } finally {
        if ($diagnosticMutex) {
            $diagnosticMutex.ReleaseMutex()
            $diagnosticMutex.Dispose()
        }
    }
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
