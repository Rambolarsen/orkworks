---
type: Implementation Plan
title: Coordinate Windows sidecar shutdown and qualify forced recovery
description: Exercise authenticated settlement and forced recovery through the actual desktop lifecycle.
tags: [orkworks, windows, taskmaster, packaging]
status: draft
---

# Coordinate Windows sidecar shutdown and qualify forced recovery

[Issue #2173](https://github.com/Rambolarsen/orkworks/issues/2173) ·
[Claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7674166774) ·
[Decision](../../adr/0137-windows-sidecar-coordinated-shutdown.md) ·
[Settlement contract](../specs/2026-12-12-brain-worker-settlement-design.md#proposed-settlement-contract)

1. In `sidecarLifecycle.ts`, associate the exact
   `ORKWORKSD_SHUTDOWN=1` line immediately preceding the ordinary port
   line with that child. Keep legacy parsing and cleanup for old peers.
   Test split output, no negotiation, receipt before and after clean exit,
   rejected receipts, nonzero exit and timeout. Connect `workspaceRuntime.ts`
   to the desktop-only `POST /lifecycle/shutdown` route using the credential
   captured for the stopped generation. Require affirmative HTTP status,\n   the settlement marker from the original child and that child's clean exit.
   Retain existing quit and update gates and replacement serialization.
2. Use the existing Windows x64 qualification listener to serve the
   negotiated route and emit the capability immediately before the port.
   Reuse the adoption and Brain registry fence and its bounded drain and
   flush. Test desktop authentication, active and retired owners, adoption
   already in progress and timeout. Keep the advertisement gated until the
   ordinary native launcher can prove Job and stream settlement.
3. In the disposable Windows package, exercise app quit, switch and update
   through real main-process entry points. Stub installation at the
   install boundary. Test delayed settlement and compare report bytes
   when reopening. Add live-supervisor forced recovery with custody before
   resume and a positive exact-sidecar, Worker Job and lease check.
   Exercise missing proof and verify an unrelated child survives. Check
   fixture-only entry points are absent from the distributable.

## Review disposition

Ready for implementation. Dependencies 3 and blast radius 3 because paired
Electron and sidecar changes share a listener used by multiple lifecycle
entry points. State change 1 because policy and workspace formats are
untouched. Reversibility 2 because the established port line supports
both rollback orders. Uncertainty remains pending the package witness.
HTTP receipt, exact child settlement marker and clean exit are independently required, and no
production retry exception is granted by the forced recovery fixture.
