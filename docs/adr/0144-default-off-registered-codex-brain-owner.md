---
type: Architecture Decision
title: Wire the native registered Codex Brain owner behind a disabled gate
description: Connect the Windows x64 production launch path to the qualified native owner while keeping release enablement gated.
tags: [orkworks, windows, taskmaster, runtime]
---

# Wire the native registered Codex Brain owner behind a disabled gate

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-14

## Context

[ADR 0138](0138-windows-registered-brain-qualification.md) qualified the
native owner with synthetic registered Codex admission. [ADR 0137](0137-windows-sidecar-coordinated-shutdown.md)
gates the release-wide shutdown advertisement on all permitted Brain routes.

## Decision

Compile the native Brain owner on Windows x64 and route registered Codex
through it only when a source-level gate is enabled. The gate ships
disabled. The disposable qualification build can exercise the same
admission branch through its existing explicit registered fixture mode.
An ordinary build has no argument, settings or environment override.

When the gate is on, latch the registered path across preflight and reviewed
privacy admission. Require the exact registered executable and receipt
before reserving the owner or writing a run. Revalidate the admitted identity
on the original suspended child immediately before resume. A changed
selection, denied launch or unavailable owner ends that attempt without
legacy fallback. The original owner retains process, Job, pipes, run guard
and workspace lease through positive settlement.

Qualify the shared branch using harmless manual and background cases and
a stale selection inserted after suspension. When the reviewed Store
package is installed, check its identity under the existing protected
package anchor and independently observe whether the ordinary registered
resolver can bind that exact executable. Record an unavailable selection
if a different executable wins or the normal pin is rejected. The
read-only checks run no provider process.

## Consequences

Installed identity and disposable run evidence cover separate checks.
An absent or unreviewed package supplies no installed identity evidence.
Release enablement, coordinated shutdown advertisement and other provider
launch routes retain their own gates.
[Implementation plan](../superpowers/plans/2026-12-14-registered-codex-brain-owner.md)
