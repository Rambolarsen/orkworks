---
type: Architecture Decision
title: Expose only fixed Claude comparisons in development
description: Give the unpackaged desktop a bounded diagnostic channel without forwarding raw sidecar logs.
tags: [orkworks, claude, privacy]
status: stable
---

# Expose only fixed Claude comparisons in development

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-28

## Context

[ADR 0164](0164-claude-foreground-readiness.md) needs a live comparison.
The desktop discards stderr because it can include workspace content.
Restoring log forwarding would disclose more than the observation needs.

## Decision

For [#4091](https://github.com/Rambolarsen/orkworks/issues/4091), request
a development channel only from unpackaged Apple silicon Electron with a
development server. Only a debug Apple silicon sidecar accepts the sole
argument `--dev-claude-status`. Use fixed, newline-delimited
`ORKWORKSD_CLAUDE_V1=` records on the existing stdout pipe. The suffix is
one of `working`, `idle`, `needs_you`, `unknown`, `jobs_active`,
`jobs_active_idle_conflict` or `jobs_inactive`. An inactive job report
cannot establish readiness.

Emit from typed comparison sites through a bounded nonblocking queue.
Electron prints local constants for exact records from the current ready
generation. Keep stderr disconnected. No identifiers, arbitrary log fields,
new files, renderer access or changes to live attention follow.

## Consequences and verification

1. Test the producer vocabulary and reject other launch arguments. Drop
   excess records under load. Never use diagnostic delivery as authority.
2. Exercise split, combined, malformed and oversized frames, startup,
   replacement and shutdown. Preserve port discovery and settlement.
3. Verify desktop and Rust together. An older peer ignores the extension.
   Removing the launch argument disables emission without migration.
