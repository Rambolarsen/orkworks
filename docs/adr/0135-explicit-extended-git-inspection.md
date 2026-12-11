---
type: Architecture Decision
title: Keep extended Git inspection explicit and operation-scoped
description: Preserve normal Git capture and its read authority while admitting a separately requested bounded Windows inspection.
tags: [orkworks, git, windows, architecture, qualification]
status: stable
---

# Keep extended Git inspection explicit and operation-scoped

- Status: accepted; implementation and activation pending
- Deciders: repository owner
- Date: 2026-12-11

## Context

[#2989](https://github.com/Rambolarsen/orkworks/issues/2989) shows that
ordinary Windows captures can exhaust the five-second budget. The
[approved design and Phase A evidence](../superpowers/specs/2026-12-11-explicit-extended-git-inspection-design.md)
reject widening the ordinary budget or bypassing existing reads. All 72
extended direct captures completed under 60 seconds in the native matrix.
The measured simultaneous ancestor-directory custody reached at least
46.616 seconds; a pinned nested-directory rename was rejected until
capture returned. The owner accepted this cost for the explicit operation
and approved Phase B implementation on 2026-12-11. This is not approval to
activate the feature.

## Decision

Extend [ADR 0091](0091-read-only-session-git-changes.md) additively: the
ordinary five-second path, subject resolution, read-only/no-follow
authority, existing Git library validation, input/output limits and
snapshot access remain accepted. Only an eligible typed normal Uncommitted
time stop creates a short-lived opaque one-use receipt for the exact
registered subject. Start consumes that receipt atomically with reservation
of the one stable process-wide blocking capture slot and a 60-second
monotonic admission clock. The admitted worker performs native
validation and fresh capture; no caller-provided duration, path, object
ID, arbitrary revision or general job system.

A narrow authenticated operation start, observe and cancel protocol
uses the existing Electron desktop credential and ready-backend fence.
An observation lease expires after ten seconds without valid observation;
cancellation, owner invalidation and completion share a publication
fence. Valid progress never extends the absolute deadline. Retain the
slot until actual worker cleanup, including across workspace replacement.
Use operation identity, session incarnation, known worktree-binding
changes and workspace generation rather than path equality alone.
Release locks before native I/O; fence final publication against the
current owner after final native subject/ref validation. Retain at most
one active operation, one bounded terminal record and one eligibility
receipt; terminal records reference the ordinary bounded snapshot store.

The initial capability is Windows-only, advertised by the sidecar when
separately activated after end-to-end native qualification. Unsupported
or older backends omit it. Until activation, implementation is dormant
outside qualification tests. No durable change, automatic retry, new
background analysis or mutation authority. See the
[authoritative Changes specification](../../specs/session-git-changes.md#explicit-extended-uncommitted-inspection).

## Consequences

Ordinary capture remains responsive and can truthfully be incomplete.
Extended capture can occupy the single worker or interfere with directory
renames for tens of seconds. Deadline and cancel are cooperative, not
hard interruption of native I/O. A time stop never constitutes clean
success. Source changes, cancellation, lease expiry and snapshot
eviction remain explicit. Older desktop/backend combinations retain
ordinary inspection. Rollback disables the additive capability and
routes; no persisted data requires conversion, and admitted work must
finish cleanup before its slot releases.