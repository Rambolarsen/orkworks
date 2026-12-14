---
type: Architecture Decision
title: Qualify direct Windows Brain executables on PATH
description: Verify inherited Codex and Claude Code process custody through manual and background admission.
tags: [orkworks, windows, taskmaster, runtime]
---

# Qualify direct Windows Brain executables on PATH

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-13

## Context

[ADR 0138](0138-windows-registered-brain-qualification.md) qualified the
registered Codex route. Inherited Codex and Claude Code still resolve direct
executables through PATH and use the shipping launcher.

## Decision

In a disposable, release-excluded Windows x64 package, put harmless copies of
the qualification executable on the sidecar's inherited PATH as Codex and
Claude Code. Use the real provider lookup and reviewed disclosure capture.
Require the exact absolute fixture executable and identical bytes to the
qualification sidecar before reserving a run. Keep the fixture pin separate
from the ordinary disclosure identity. Recheck selection under the existing
privacy fence and verify the exact suspended image before resume.

Reuse the isolated native owner. Keep the run guard and workspace lease
until the original worker and helper exit, the Job reports zero processes,
and pipe operations complete. Exercise both purposes, including ordinary
background triggering after workspace adoption with an approved disclosure.

## Consequences

This qualifies direct .exe launches in the disposable package. Release
activation and shell wrappers require separate qualification.
[Implementation plan](../superpowers/plans/2026-12-13-windows-direct-path-brain.md)
