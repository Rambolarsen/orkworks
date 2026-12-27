---
type: "Architecture Decision"
title: "ADR 0161: Bound overlapping background work"
description: "How local verification, document discovery and verified Peon launches share resources."
tags: ["orkworks", "architecture", "peon"]
---

# ADR 0161: Bound overlapping background work

- Status: accepted
- Deciders: OrkWorks owner
- Date: 2026-12-27

## Context

Concurrent observation, session refresh and local builds saturated a development
Mac. Multiple private copies of the same signed Codex package were open at once.
See [issue 3988](https://github.com/Rambolarsen/orkworks/issues/3988).

## Decision

Queue automatic Peon attempts before provider preparation with two permits per
observation loop. Recheck session currency after waiting and retain the permit
until blocking work ends. Close admission on shutdown. Keep the independent
exit scan deadline.

On Apple silicon, serialize preparation of verified Codex packages. Share only
a still-live private image whose launcher, source, file stamps, release and
digest match. Check the authenticated catalog for each consumer. Bind existing
signature evidence to the unchanged private files. Retain independent policy,
grant, scope, cancellation and publication checks. Reject changed evidence.
Keep only a weak reference between calls so final release cleans the directory.
Preserve [the executable custody contract](../../specs/gdpr-provider-controls.md).

Serialize overlapping document discovery per worktree before reading the
existing cache. Preserve fresh scans, generation invalidation and publication
checks. On macOS and Linux, queue local verification in linked worktrees using a Git common
directory lock. Keep CI and prerequisite checks independent.

## Consequences

Busy sessions may wait before dispatch. No schema, persisted grant or provider
configuration changes. Test capacity, queued cancellation, cache invalidation,
snapshot identity and cleanup, and contention between linked worktrees.
Rolling back restores independent preparation without data migration.
