---
type: "Architecture Decision"
title: "Single-writer workspace lease for the sidecar"
description: "Architecture decision record: Single-writer workspace lease for the sidecar."
tags: ["orkworks", "architecture"]
---

# Single-writer workspace lease for the sidecar

- Status: accepted
- Deciders: OrkWorks maintainers
- Date: 2026-09-07

## Context

The sidecar persists workspace and session metadata globally, but a replacement
sidecar previously had no way to distinguish an active owner from a stale
process. It could reconcile sessions written as running by the first sidecar
as orphaned, even while their harness processes were still alive. A later
restore then collided with those surviving harnesses.

## Decision

`orkworksd` acquires an exclusive operating-system advisory lease on
`.sidecar.lock` in the workspace's global metadata directory before loading,
migrating, or reconciling persisted session state. The lease is owned by the
in-memory `WorkspaceState` and is released automatically when that state or
the sidecar exits. The lock file remains on disk; ownership is represented by
the OS lock, not by file existence or a stale PID.

If another sidecar owns the workspace, opening or switching to it returns a
conflict and does not reconcile its persisted sessions.

## Consequences

Only one sidecar may mutate or reconcile a workspace's metadata at a time,
preventing replacement races and making the failure actionable to the caller.
An ungraceful sidecar exit does not strand the workspace because the OS
releases the advisory lock. The lease does not prove that individual harness
processes survived a sidecar crash; process-level reconciliation remains a
separate concern.

## Amendment 2026-12-12 for Brain publication custody

The owner approved the first production slice of the
[Brain settlement design](../superpowers/specs/2026-12-12-brain-worker-settlement-design.md)
under [#2173](https://github.com/Rambolarsen/orkworks/issues/2173).
Brain binds the registered run to the selected workspace instance, metadata
root and advisory lease at admission. A guard created before task submission
retains a reference to that lease. The blocking publisher takes ownership of
the guard through the existing checks and all publication work. On drop, the
guard releases its lease reference before removing run tracking and waking
drain waiters. When the workspace has retired, this can delay re-adoption of
its metadata root until the worker finishes.

The single OS lease still guards each workspace directory. Publication
continues to check selected workspace identity, cancellation and privacy
authorization before protected effects. This amendment covers publication and
the initial task queue. Native spawn and cleanup, same-path adoption,
cancellation persistence and process shutdown retain separate qualification
requirements in the settlement design.
