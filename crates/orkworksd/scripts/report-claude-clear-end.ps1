param([string]$Marker, [string]$Event)
# Comparison only. Never send this event through native ID registration.
$ErrorActionPreference = 'Stop'
try {
    if ($Marker -cnotlike '*:claude-code' -or $Event -cne 'SessionEnd' -or
        !$env:ORKWORKS_REPORT_TOKEN -or !$env:ORKWORKS_PROMPT_HOOK_GENERATION -or
        !$env:ORKWORKS_SESSION_ID -or !$env:ORKWORKS_PORT) { exit 0 }
    $raw = [Console]::In.ReadToEnd()
    if (!$raw.TrimStart().StartsWith('{')) { exit 0 }
    $data = ConvertFrom-Json -InputObject $raw
    $keys = @($data.PSObject.Properties.Name)
    if ($keys -contains 'agent_id' -or $keys -contains 'agent_type' -or $keys -contains 'source' -or
        [array]::IndexOf($keys, 'hook_event_name') -lt 0 -or [array]::IndexOf($keys, 'reason') -lt 0 -or
        [array]::IndexOf($keys, 'session_id') -lt 0 -or $data.session_id -isnot [string] -or
        !$data.session_id.Trim() -or $data.session_id -match '\p{C}' -or
        $data.hook_event_name -isnot [string] -or $data.reason -isnot [string] -or
        ![string]::Equals($data.hook_event_name, 'SessionEnd', [StringComparison]::Ordinal) -or
        ![string]::Equals($data.reason, 'clear', [StringComparison]::Ordinal)) { exit 0 }
    $body = @{
        harnessSessionId = $data.session_id.Trim()
        source = 'claude_clear_end'
        confidence = 0.98
        promptHookGeneration = $env:ORKWORKS_PROMPT_HOOK_GENERATION
    } | ConvertTo-Json -Compress
    $uri = "http://127.0.0.1:$env:ORKWORKS_PORT/sessions/$env:ORKWORKS_SESSION_ID/harness-session"
    Invoke-RestMethod -Method Post -Uri $uri -TimeoutSec 1 -ContentType 'application/json' -Body $body `
        -Headers @{ Authorization = "Bearer $env:ORKWORKS_REPORT_TOKEN" } | Out-Null
} catch {}
exit 0
