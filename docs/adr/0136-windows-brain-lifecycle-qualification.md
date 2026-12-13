---
type: Architecture Decision
title: Qualify Windows Brain adoption and shutdown before activation
description: A release-excluded qualification build for workspace admission and positive sidecar settlement.
tags: [orkworks, taskmaster, windows, runtime]
---

# Qualify Windows Brain adoption and shutdown before activation

- Status: accepted for qualification
- Date: 2026-12-13

The [Windows launch-isolation qualification](https://github.com/Rambolarsen/orkworks/pull/3392)
established private pipe and Job behavior. Normal sidecar exit still cannot
establish settlement of every Brain owner. The existing packaged privacy
receipt exercised ordinary adoption without a Brain process.

## Decision

Use the Brain registry to reserve matching adoption before workspace preparation.
Matching uses canonical path or metadata root and includes retired in-flight
owners. Closing admission and observing outstanding owners share that registry
boundary. Hold the adoption reservation across preparation, exchange and recovery.

In the private Windows qualification build, Electron main uses the existing
desktop-only authorization mechanism from
[ADR 0117](0117-authenticated-sidecar-listener.md). A stop is successful when
the same sidecar acknowledges completed Brain settlement and exits normally
within one deadline. The sidecar drains all registered owners and outstanding
adoptions. Timeout remains unresolved, with no automatic process replacement.

Run the real adopted-workspace path, native candidate process owner and
compiled Electron lifecycle in the Windows package layout with a harmless
local child. The qualification binary and its private routes are excluded
from ordinary builds. Production activation, real provider execution in the
qualification runner and cross-crash recovery require separate decisions.

[Approved scope and implementation plan](../superpowers/plans/2026-12-13-windows-brain-packaged-lifecycle.md)
