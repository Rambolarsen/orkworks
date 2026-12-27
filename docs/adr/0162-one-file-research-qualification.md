---
type: Architecture Decision
title: Bind the research fixture to one ordinary child
description: Proposed boundary for reading one fresh file in the first Codex research round trip.
tags: [orkworks, taskmaster, orchestration, codex]
status: draft
workflow_status: proposed
---

# Bind the research fixture to one ordinary child

- Status: proposed for owner review
- Decider: repository owner
- Date: 2026-12-27
- Tracking: [#610](https://github.com/Rambolarsen/orkworks/issues/610) and [#738](https://github.com/Rambolarsen/orkworks/issues/738)

## Context

The first milestone in the [orchestration extension](../../specs/taskmaster.md#proposed-ordinary-child-orchestration-extension)
requires a child to discover a fresh value in its assigned worktree. The
[retained-file profile](../superpowers/specs/2026-11-12-research-source-codecs-design.md)
puts every capture in startup data. Supplying the answer there would let
the child pass without reading the file.

## Decision

Propose a [separate qualification profile](../superpowers/specs/2026-12-27-research-challenge-design.md)
for one question, one file and one ordinary Codex child. Bind the file to
the exact approved plan, then hold it and its directory through the first
report. Only the original running child can request the read. Verify the
answer and original file again before accepting that report.

## Consequences

Keep retained plans, approvals, startup bytes and tool lists unchanged.
A general file tool would let the child choose a path and require new
access rules. The fixed operation takes no arguments. Loss of the held
objects ends the trial. A restart cannot reconstruct the read.

The [private Rust plan](../superpowers/plans/2026-12-27-research-challenge.md)
would exercise this boundary on disposable files. It supplies no live
credentials, durable evidence or adapter. The approval and recovery rules
in [ADR 0077](0077-taskmaster-orchestrated-child-sessions.md) still apply.
Publishing this proposal grants no implementation or launch authority.
