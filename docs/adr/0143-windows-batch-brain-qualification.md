---
type: Architecture Decision
title: Qualify fixed Windows Brain batch wrappers
description: Verify interpreter, wrapper and descendant custody in the disposable Windows x64 package.
tags: [orkworks, windows, taskmaster, runtime]
---

# Qualify fixed Windows Brain batch wrappers

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-14

## Context

[ADR 0140](0140-windows-direct-path-brain-qualification.md) qualified direct
executables. Windows runs a batch script through a command interpreter, so
the suspended process image can establish interpreter identity only.

## Decision

Extend the release-excluded Windows x64 qualification with fixed harmless
inherited Codex `.cmd` and Claude Code `.bat` fixtures. Keep the normal PATH
lookup and the ordinary reviewed disclosure identity for each script. Bind
the Windows system interpreter, the exact script, its directory namespace and
a matching harmless worker independently of that disclosure identity.

Keep script and worker handles through settlement. Verify the original
suspended interpreter image and recheck current selection before resume.
The interpreter runs a fixed script name from the pinned fixture directory
with AutoRun and delayed expansion disabled. Supply prepared arguments to
the harmless worker as structured fixture data. The worker receives its
prompt through the existing owned pipe. Check the ordinary manual and
background purposes, a changed script and PATH shadowing after approval,
and publication and adoption before and after native settlement.

## Consequences

Evidence covers the fixed script bodies and package environment. General
command quoting, arbitrary wrappers, real provider execution and release
activation require separate decisions. The fixture is absent from the
ordinary package. [Implementation plan](../superpowers/plans/2026-12-14-windows-batch-brain.md)
