---
type: "Architecture Decision"
title: "Harness-declared session-label reset commands"
description: "Architecture decision record: Harness-declared session-label reset commands."
tags: ["orkworks", "architecture"]
---

# Harness-declared session-label reset commands

- Status: accepted
- Deciders: Rambolarsen
- Date: 2026-08-13

## Context

ADR 0029 defines `label` as a stable, one-shot topic. A long-lived terminal
session can nevertheless contain multiple independent conversations when the
coding tool accepts a command such as `/clear` or `/new`. Without an explicit
reset, the title stays tied to the first conversation.

The tools do not share a universal reset command, and matching arbitrary slash
commands would make the title lifecycle depend on guessed semantics.

## Decision

Resolved harness definitions may declare `labelResetCommands`. The terminal
runtime treats only an exact, trimmed, successfully delivered non-sensitive
match for the active session's persisted harness ID as a topic reset. It
atomically replaces both live and persisted labels with the ADR 0029 placeholder
and clears queued label work, so the placeholder is visible until the next
descriptive input seeds a new topic.

Each queued or in-flight `InputLabel` refinement carries a per-session label
epoch. A reset increments that epoch; the refinement must still match it before
writing either live or persisted state. Thus an old conversation's late Peon
result cannot restore its title after a reset.

At this ADR's original decision, the initial built-ins declared only documented
fresh-conversation commands: Claude Code used `/clear`, `/reset`, and `/new`;
OpenCode used `/clear` and `/new`; Copilot, Codex, Antigravity CLI, and Aider
were undeclared. Built-in declarations have since been expanded as each tool's
exact commands were verified:

- Copilot declares `/clear` and `/new`, sourced from the
  [GitHub Copilot CLI command reference](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference).
  `/reset` is intentionally deferred because the existing `minVersion` gate
  controls integration-status probing only, not terminal label-reset matching,
  so it cannot safely protect a `/reset` declaration.
- Codex declares `/clear` and `/new` (#413).
- Antigravity CLI declares `/clear` and `/new` (#433), verified on 2026-11-29
  against the [Antigravity CLI reference](https://antigravity.google/docs/cli/reference.md),
  the [Antigravity CLI usage guide](https://antigravity.google/docs/cli/using.md),
  and the installed `agy 1.5.20` binary (`/clear`, alias `/new`: clear
  conversation and start a new one; no `/reset` command).
- Aider declares `/clear` and `/reset` (#433), verified on 2026-11-29 against
  the [Aider in-chat commands reference](https://aider.chat/docs/usage/commands.html)
  and upstream [`aider/commands.py`](https://github.com/Aider-AI/aider/blob/253f0368b873ba30d8ee26e463718f0c03614ddf/aider/commands.py)
  at `v0.86.0`/`v0.86.2` (`cmd_clear` clears chat history; `cmd_reset` drops
  all files and clears chat history; no `/new` command; Aider CLI not locally
  installed during verification).

Harnesses without verified reset semantics (such as Generic shell) declare none.
Only the bare command forms are declared; optional prompt-bearing or
argument-bearing forms are not exact matches and remain outside this decision.
Declaring `labelResetCommands` resets the OrkWorks session label lifecycle only
and remains separate from native session identity replacement, attention
authority, resume capability, and orchestration state. The definition field
defaults for existing custom documents; custom definitions and sparse built-in
overrides may replace it or clear it with `null`.

## Consequences

- Titles follow deliberate in-session conversation resets without resuming the
  old per-keystroke churn.
- Reset semantics stay auditable in the harness registry and are naturally
  scoped to the tool that owns the command.
- New documented commands require a small registry update and a regression
  test rather than a terminal-text heuristic.
- Label inference has an explicit generation check, avoiding a stale async
  write at the cost of carrying one small per-session counter.

## Amendment 2026-12-20 for Aider retirement

The Aider command list above describes earlier builds. The retired registry
entry declares no label resets. Other tools keep their declared commands.
See the [current MVP scope](../../specs/orkworks-mvp.md) and
[#3789](https://github.com/Rambolarsen/orkworks/issues/3789).
