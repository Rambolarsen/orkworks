---
type: Architecture Decision
title: Compare reported workflow outcomes in OrkLore
description: Use invented Taskmaster evidence to compare verification coverage and review findings without executing repository code.
tags: [orkworks, orklore, privacy]
status: stable
---

# Compare reported workflow outcomes in OrkLore

- Status: accepted for offline synthetic development only
- Deciders: Repository owner
- Date: 2026-12-30

## Context

OrkLore asks whether preparing a repository for agentic development changes
what agents and reviewers report. Establishing a first attempt would require
a trusted execution history. The [previous design](0167-orklore-local-authority.md)
required a separate runner, guest isolation and recovery qualification.
Taskmaster already distinguishes reported verification outcomes and review
findings for a particular change. These reports can be absent or selective.

## Decision

[Issue #4303](https://github.com/Rambolarsen/orkworks/issues/4303) supersedes
ADR 0167 as the measurement direction. Use the
[reported outcomes exercise](https://github.com/Rambolarsen/orkworks/blob/main/specs/orklore-research.md#reported-workflow-outcomes)
with invented, minimized summaries of validated Taskmaster evidence. Compare
fixed groups before and after an invented instruction change. Keep the
observer in memory and display counts with their denominators. It cannot
start checks, parse logs, read packets from the app or send results.

Preserve the runner exercises as historical work. Their gates still apply
to any attempt to revive them. Keep ordinary verification independent of
research. The existing workspace preference expresses interest only.

## Consequences

The exercise needs no VM, signing identity or additional installed service.
A reported pass may follow retries. Review findings can disappear without
a code fix. Changes in reporting coverage or task mix can change the rates.
Do not combine these outcomes with first-attempt reports or infer causality.

Discard the exercise on exit. A live source would require a separately
approved design for permission per workspace, withdrawal and deletion,
source validation, retention and privacy review. No live adapter, participant
enrollment or transfer is authorized.
