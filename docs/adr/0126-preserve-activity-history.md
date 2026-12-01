---
type: Architecture Decision
title: Preserve Activity history during current-summary consolidation
description: Keeps the existing Activity event log and defines the compatibility contract for the current summary.
tags: [orkworks, architecture, sessions, activity]
status: stable
---

# Preserve Activity history during current-summary consolidation

- Status: accepted
- Deciders: user
- Date: 2026-11-30

## Context

[ADR 0042](0042-workflow-observations-replace-summary-checkpoints.md) established
dedicated summary provenance and workflow observations. Its proposed removal of
checkpoint writing and the history route would also remove Activity's
chronological progress and Taskmaster completion links. A single current
summary or a workflow observation cannot reconstruct those rows.

The owner approved the scoped [compatibility design](../superpowers/specs/2026-11-30-current-summary-and-activity-history-design.md)
from [PR #2373](https://github.com/Rambolarsen/orkworks/pull/2373). Runtime
delivery is tracked in [#313](https://github.com/Rambolarsen/orkworks/issues/313).

## Decision

Keep Activity on the existing session event file and
`GET /sessions/:id/summary-log`. Preserve the existing producers, append
order, legacy rows, nullable confidence and recommendation IDs through
this slice. Workspace and session lifecycle owners retain authority over
access, retention and deletion. There is no backfill, record rewrite,
parallel log or SQLite activation.

Treat the four existing fields as one logical current-summary snapshot
under the metadata owner. A replacement or clear publishes all four
fields at the authorized transaction boundary. The live session mirrors
the same committed tuple. Accepted descriptive input and declared resets
clear the previous summary while protecting a newer commit and respecting
the workspace and runtime generation. User-owned titles survive a reset.
Incomplete provenance and historical aliases remain displayable. Only
complete `agent` or `peon` summaries qualify as potential handoff
evidence. Existing attention authority, Peon precedence, and Codex
source/timestamp compatibility follow the accepted design.

## Consequences

Only the history removal clauses of ADR 0042 are superseded. Workflow
observations keep their separate role as Taskmaster improvement evidence.
The current-summary and history files keep their existing formats and
failure boundaries, so a rollback requires no data repair. Retirement of
any history producer or change in future Activity coverage requires
separate parity evidence and approval. This decision adds no Taskmaster
consumer and records no runtime implementation.
