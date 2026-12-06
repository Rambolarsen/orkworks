---
type: Architecture Decision
title: One physically anchored ordinary observation continuity domain
description: Accepted restricted Linux/macOS sequence and cache ownership prerequisite for recommendation follow-up.
tags: [orkworks, architecture, taskmaster, observations, storage]
status: stable
---

# One physically anchored ordinary observation continuity domain

- Status: accepted; implementation and qualification pending
- Deciders: project owner
- Date: 2026-12-04

## Context

[#2763](https://github.com/Rambolarsen/orkworks/issues/2763) needs reliable
acceptance-order evidence without interpreting completion as effectiveness.
The [qualification packet](../validation/completion-watermark-continuity.md)
shows that cloned JSON stores order their writes, whereas low-level independent
opens can share an admission registry yet retain independent counters. The
ordinary app adoption control did not reproduce sequence duplication; it
does not prove continuity. The existing SQL reader has different ownership,
formats and activation gates. A completion timestamp is not a sequence fence.

## Decision

Adopt the [owner-approved restricted design](https://github.com/Rambolarsen/orkworks/issues/2763#issuecomment-7403663668)
in the [Taskmaster spec](../../specs/taskmaster.md#conditional-post-completion-follow-up-pilot-2763).
Use one ordinary JSON owner lifetime on Linux/macOS with the exact workspace
lease and retained metadata/observation directory descriptors, one admitted
sequence/cache state, generation-bound operations, and explicit retirement.
Currentness checks are necessary but do not substitute for physically anchored
effects. A legitimate counter rename must not reset continuity. An uncertain
counter, state, authority, identity or file effect irrevocably invalidates
feedback for the lifetime; ordinary recovery is not a feedback certificate.

A same-root preflight is not a second writer. Use memory-only admission
and retirement decisions; no blocking drain or filesystem work under the
owner registry/state mutex. Do not wait on an admitted file operation while
holding application guards. Revalidate before publication. Old admissions
may settle only on their original physical domain, never a replacement;
delayed old admissions cannot obtain a new authority. Preserve the existing
legacy/SQL exclusion and private SQL activation boundary.

The eventual feedback start is after first successful completion and metadata
event, not atomic with completion. The 256-slot / 128-memory-receipt contract
does not create a durable receipt, alter retention, or approve expiry, new
read access or activation. Fail closed if qualification or currentness is
unavailable; existing documentary retained-date evidence is independent.

## Consequences

This requires anchoring every ordinary file effect, not only durable
deletion, and splitting preflight from final owner adoption. Recovery behavior
and wire/disk formats stay compatible; a recovered store may be operational
yet unqualified for this lifetime. Independent owners cannot bypass an active
qualified domain through an unqualified constructor or a physical alias with
a changed canonical path. The physical admission check complements rather
than replaces the existing SQL exclusion key. SQL and Windows remain
unqualified; unchanged ordinary functionality is not evidence for the pilot.
Rollback is a source revert with no receipt migration, not a promise that
uncertain filesystem writes are reversible.

Rejected alternatives: a shared in-memory high counter alone cannot certify
the accepted cache or retirement; a pathname, process instance or inode
stamp alone cannot fence later path-based effects. A new durable epoch or
SQL activation/migration exceeds scope. The [reviewed plan](../superpowers/plans/2026-12-04-ordinary-observation-continuity.md)
defines the qualification gates; no production availability is implied.
