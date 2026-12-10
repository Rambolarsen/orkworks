---
type: "Validation Record"
title: "Owner-operated Antigravity live paste comparison"
description: "Pinned Windows trial packet, manual editor confirmations and offline evidence for the remaining #3168 paste comparison."
tags: [validation, terminal, conpty, antigravity]
status: draft
---

# Owner-operated Antigravity live paste comparison

[#3168](https://github.com/Rambolarsen/orkworks/issues/3168) remains open.
The [synthetic transport evidence](synthetic-live-paste-transport.md) does not
qualify an actual editor. The [owner-approved trial boundary](https://github.com/Rambolarsen/orkworks/issues/3168#issuecomment-7585614258)
allows at most four fresh serial Windows starts, four intended harmless
synthetic turns, no retries or alternative executables. The active coding
agent must not start another coding harness.

## Identity and packet

The owner measured PATH-resolved Antigravity CLI 1.5.25 on December 10, 2026:
SHA-256 `c6b97f2ed1745ebca73357ef7299e16f65f03dc36e60a7e1a6c26121e0d6e954`.
Only the WinGet Links candidate with this hash is admitted; the different
WinGet package executable is not a substitution. The runner checks the
canonical path, read-sharing-only file hash and actual root process image.
It does not invoke a version probe itself.

The source-only Cargo example `antigravity_live_paste` has two entry points:
`--plan` prints the fixed packet offline; `--run` is owner-only on Windows x64.
The arms are ordered, not randomized:

| Arm | Draft bytes | Frame bytes | CR in draft |
| --- | ---: | ---: | ---: |
| Legacy short | 45 | 45 | 0 |
| Legacy long | 8192 | 8192 | 0 |
| Bracketed short | 45 | 57 | 0 |
| Bracketed long | 8192 | 8204 | 0 |

The short draft is exactly `Reply only OW_PASTE_OK. Do not use any tools.`.
The long draft adds one LF, repeated ASCII `x` and the final
` OW_TAIL_3168` suffix to reach 8192 bytes. The legacy LF itself may submit
early: lack of CR is not a no-submission guarantee. Any early submission
stops the batch without a separate Enter. The bracketed arms require an
observed enable marker. A change of observed mode, even back to its initial
value, invalidates the draft gate. Mode and OSC status are refusal aids,
not evidence of readiness or permission.

## Owner runbook

First review the packet without starting Antigravity:

```powershell
cargo run --locked --manifest-path crates/orkworksd/Cargo.toml --example antigravity_live_paste -- --plan
```

Do not proceed unless you can establish the **existing effective strict
native permission profile**, including reads and tools, for the pinned CLI
and empty workspace. [Current upstream guidance](https://antigravity.google/docs/cli/reference/)
describes strict permissions, but it does not prove enforcement by 1.5.25.
If strict permissions, saved login, or absence of automatic hooks, plugins,
status scripts or remote agents cannot be established, stop. Do not change
settings, approve tools, enter credentials, accept trust prompts, or copy
private configuration into the issue.

From an independent interactive PowerShell outside your active coding
sessions, at the reviewed checkout root:

```powershell
$agy = (Get-Command agy.exe -CommandType Application).Source
$control = Join-Path $env:TEMP ("orkworks-3168-" + [Guid]::NewGuid())
$control
cargo run --locked --manifest-path crates/orkworksd/Cargo.toml --example antigravity_live_paste -- --run "$agy" "$control"
```

The runner creates the control folder exclusively. Open a second owner
PowerShell, set `$control` to the printed path, and inspect each new request:

```powershell
Get-ChildItem -LiteralPath $control -Filter 'request-*.txt' |
  Sort-Object Name | Select-Object -Last 1 | Get-Content
```

Only when every condition in the newest request is actually true, create
the exact empty confirmation filename shown in it, for example:

```powershell
New-Item -ItemType File -Path (Join-Path $control 'confirm-EXACT_TOKEN')
```

Replace the example filename with the request's actual unique token. Never
type into the displayed TUI. Do not confirm a partially visible long draft,
an ambiguous editor, or any modal, trust, login, tool or permission activity.
If even one condition is uncertain, create the stop file instead:

```powershell
New-Item -ItemType File -Path (Join-Path $control 'STOP')
```

Each arm requires fresh empty-editor, identical intact unsent draft, and
completed-turn confirmations. No terminal response or arbitrary input is
forwarded. There is no automatic retry or fallback. The fixed 120-by-40
view may be insufficient; that is an unverified stop, not reason to assume
the draft is intact. The 90-second arm and 480-second batch budgets include
confirmation and cleanup, with a cleanup reserve. Setup and synchronous
native OS calls are cooperative rather than externally hard bounded. Stop
if the runner is unresponsive; do not kill unrelated processes.

After the runner exits, share only the structured receipts, not the raw
terminal or native conversation:

```powershell
Get-Content -LiteralPath (Join-Path $control 'receipts.jsonl')
```

The runner never automatically forwards approval input. It passes a limited
ordinary Windows environment, not inherited reporting tokens or API keys,
and process-only native OSC/update settings. Saved native login and settings
remain native; no configuration change is requested. Each workspace starts
empty and is removed only if empty. Unexpected files remain for owner review.
It displays native output only in the owner's terminal; the JSONL receipts
contain fixed arm/phase identifiers, lengths, digests, timings and counts,
not raw output, confirmation tokens, native session IDs or paths. Terminal
display and native saved state may still contain private information.

## Interpretation and status

Offline source review and the focused example tests exercise fixed frame
bytes, mode transitions, status refusal, owner confirmation, and synthetic
native OSC transport. The offline plan prints the exact hashes. No real
Antigravity trial has been launched by the coding agent.

The explicit separate CR is gated immediately before enqueue and again
before writer dispatch. These checks are not atomic with future native
editor activity or owner STOP; partial writes and asynchronous output
remain possible. The child starts before the private kill-on-close job can
be attached; pre-attachment descendants are not qualified. Root reap and
PTY worker settlement are not proof of complete process-tree custody.

Write acknowledgment measures host write progress, not editor acceptance.
Owner draft time includes human reaction and cannot isolate editor redraw
cost. A successful receipt is a scoped owner-observed result, not proof of
native effective permission enforcement, exactly-once production admission,
or performance improvement. A partial or stopped batch is still evidence,
but cannot support a four-arm performance comparison. No production input
writer, action authority, or session contract changes here.
