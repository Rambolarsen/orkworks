---
type: Architecture Decision
title: Coordinate Windows sidecar shutdown with Electron main
description: Generation-bound shutdown acknowledgement and a disposable forced-recovery witness.
tags: [orkworks, taskmaster, windows, runtime]
---

# Coordinate Windows sidecar shutdown with Electron main

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-13

## Context

[ADR 0136](0136-windows-brain-lifecycle-qualification.md) proved that
a packaged lifecycle can refuse replacement until Brain custody settles.
The real desktop paths still exit through the legacy process kill. A sidecar
exit releases its advisory lease even if independently owned work survives.

## Decision

The qualified Windows x64 sidecar advertises version 1 of coordinated shutdown on
its own stdout immediately before the existing port announcement. Electron
main binds support, port, credential and clean exit to the same child.
One authenticated loopback stop request closes Brain and adoption admission
under the existing registry, drains selected and retired owners, and allows
the listener to emit the settlement marker on the original child's stdout,\nflush the response and exit. A loopback response alone cannot establish\nwhich process sent it after the original port is released. The desktop deadline
bounds the entire attempt. An error or timeout on an advertised generation
leaves it unresolved across quit, workspace transitions and updates.
The legacy stop path applies to peers that lack the advertisement.

In the release-excluded forced-recovery witness, a surviving native supervisor
must retain the exact sidecar, Job and original worker handles. Job and worker
custody must be confirmed before the worker resumes. A forced stop waits for
the exact sidecar exit, explicitly terminates the retained Job, verifies the
original worker exited and the Job is empty, then requires normal lease
acquisition before reopening. Missing custody or any failed observation blocks
replacement. This is a disposable qualification path with a harmless child.

## Consequences

No renderer authority, persistent schema or retention policy is needed.
The acknowledgement covers Brain custody and outstanding adoptions.
Existing runtime cleanup and updater preconditions still apply. Production
Brain activation and recovery after both owners crash require separate
decisions. [Implementation plan](../superpowers/plans/2026-12-13-windows-sidecar-shutdown-recovery.md)

The release advertisement remains gated. The shipping Windows Brain launcher
can drop its Job after leader exit or abort pipe tasks without proving Job and
stream settlement. Advertising version 1 from that implementation could
report a clean shutdown with live ownership outstanding.
