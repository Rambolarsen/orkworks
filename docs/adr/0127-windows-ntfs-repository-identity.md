---
type: Architecture Decision
title: ADR 0127 - Qualify Windows NTFS repository identity
description: Selected volume GUID locator and retained directory publication candidate for dormant Windows repository identity.
tags: [orkworks, architecture, repository-identity, windows]
status: draft
---

# ADR 0127: Qualify Windows NTFS repository identity

- Status: proposed
- Deciders: owner
- Date: 2026-11-30
- Tracking: [#2376](https://github.com/Rambolarsen/orkworks/issues/2376)

## Context

[ADR 0080](0080-repository-identity-across-worktrees.md) requires both a canonical
native locator and an opened directory identity, plus durable atomic publication.
The [platform evidence](../validation/repository-identity-platforms.md) records
Windows as unsupported. The owner selected the
[#2380 qualification profile](https://github.com/Rambolarsen/orkworks/pull/2380)
for native qualification.

## Decision

Start with fixed local NTFS on native Windows x64. Persist exact normalized
volume GUID paths as UTF-16LE and pair the volume GUID and serial with all 128 bits
of the directory file ID. Walk each path from its verified volume root using
retained handles. Refuse reparse points at each level. Admit a case or drive
alias only when the native locator bytes and object identity agree. Keep the
existing v1 registry schema, epoch, limits, drift checks and retirement policy.

Verify the private registry directory and retained lock under the existing
contention deadline. Stage bounded canonical bytes in that directory and flush
the stage. The publication candidate renames the held staging file relative to
the verified parent and checks the resulting target under the same lock. The
[qualification plan](../superpowers/plans/2026-11-30-windows-repository-identity.md)
owns the exact layout, refusal, recovery and evidence criteria.

## Consequences

A volume GUID avoids binding the locator to the drive letter used to reach it.
Paths through junctions and symlinks are outside the first profile. Process exit
tests can qualify recovery from an interrupted writer. Windows enrollment
requires separate evidence that a successful update survives system interruption.
Capable filesystem, process and publication evidence remains necessary before
changing the Windows unsupported result. Orchestration admission remains under
ADR 0080 and its consumer contracts.