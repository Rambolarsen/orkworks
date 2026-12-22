---
type: Troubleshooting Guide
title: Claude hook troubleshooting
description: Identifying the effective hook owner and stage behind silent Claude Code hook failures without leaking session context.
tags: [claude, hooks, troubleshooting, diagnostics]
status: stable
---

# Claude hook troubleshooting

Use this runbook when Claude Code reports a generic hook failure without stderr
(for example, repeated `UserPromptSubmit` or `PreToolUse` hook failures). A
bare failure notice does not identify which settings scope or tool owns the
hook, or whether the command failed before startup or during processing.

## Hook ownership boundaries

Claude Code merges hooks from multiple scopes. Confirm which scope owns the
failing event before editing any file:

| Scope | Path | Typical events |
| --- | --- | --- |
| `repo-checked-in` | `.claude/settings.json` | `Stop` only (`scripts/doc-check.sh`, `.claude/hooks/worktree-check.sh --current`) |
| `orkworks-managed` | `.claude/settings.local.json` (marker `orkworks:harness-integration:v2:claude-code`) | `SessionStart`, `SessionEnd` (clear observation only), `Notification`, `UserPromptSubmit`, `PostToolUse` (`Write\|Edit`), plus `statusLine`. Updated macOS integrations also install comparison-only `SubagentStart`, `SubagentStop` and `Stop` hooks. `PreToolUse` is legacy-only (removed on reconcile) |
| `external` | Non-OrkWorks entries in `.claude/settings.local.json`, `~/.claude/settings.json`, `~/.claude/settings.local.json`, or enabled Claude plugins | User-configured or plugin-managed hooks (`UserPromptSubmit`, `PreToolUse`, etc.) |

## First response

Run the repository-local, read-only diagnostic helper for the exact failing
event to identify the effective hook owner without dumping config contents or
environment secrets:

```bash
python3 scripts/claude-hook-diagnostics.py --event UserPromptSubmit
```

Replace `UserPromptSubmit` with the observed event (for example `PreToolUse`).
To capture a bounded synthetic invocation outcome (5-second timeout, clean
environment without OrkWorks tokens or API keys, synthetic JSON payload on
stdin), add `--probe`:

```bash
python3 scripts/claude-hook-diagnostics.py --event UserPromptSubmit --probe
```

The output retains only bounded metadata: `event`, `sourceScope`, `owner`,
`stage`, `exitCode`, and `stderrPresent`. It never prints command paths,
tokens, prompt text, or raw stdout/stderr.

## Triage

| Observed diagnostic | Meaning | Next action |
| --- | --- | --- |
| `matches: []` across all four scopes | No checked-in, local, or user settings hook matched the event | Check enabled Claude plugins (`enabledPlugins` in settings) or confirm the exact event name before changing OrkWorks files. |
| `stage: "pre-startup"`, `exitCode: 127` or `126` | Command failed before the hook script started (missing binary/script, stale path, or non-executable file) | For `orkworks-managed`, reconcile the Claude integration in OrkWorks so the installed reporter path and permissions are refreshed. For `external`, repair or remove that external hook entry. |
| `stage: "processing"`, nonzero `exitCode` | Hook process started and exited nonzero during execution | Attribute the failure to the reported `owner` (`orkworks-managed`, `repo-checked-in`, or `external`). Only if `orkworks-managed` is confirmed responsible should a stage-specific diagnostic be added to `crates/orkworksd/scripts/report-harness-event.sh`. |
| `stage: "timeout"`, `exitCode: null` | Hook exceeded the bounded probe timeout | Check whether the matched hook blocks on network I/O, stdin, or an unresponsive local service. |
| `stage: "ok"`, `exitCode: 0` | Synthetic invocation succeeded in a clean environment | The failure depends on live session environment, payload shape, or a separate plugin hook not present in the four settings scopes. |

Do not edit `~/.orkworks/` files directly, disable unrelated hooks, or paste
hook payloads, tokens, or raw stderr into issues or prompts. Record only
`event`, `owner`, `stage`, `exitCode`, and `stderrPresent` in follow-up reports.
