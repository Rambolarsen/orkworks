---
type: Architecture Decision
title: Bind a local workflow trial to one desktop session
description: Keep the Taskmaster integration disabled by default and exercise the local controls with invented activity.
tags: [orkworks, orklore, privacy]
status: stable
---

# Bind a local workflow trial to one desktop session

- Status: accepted for implementation and synthetic tests only
- Deciders: Repository owner
- Date: 2026-12-31

## Context

[ADR 0172](0172-orklore-local-trial.md) clears its sample when Privacy
closes. A user has to leave Settings to work. [Issue #4325](https://github.com/Rambolarsen/orkworks/issues/4325)
needs a separate in-memory trial that can outlive the settings panel. A
successful packet report or retry alone cannot prove a new completion.

## Decision

Keep the existing sample and interest marker independent. Implement the
[session trial](https://github.com/Rambolarsen/orkworks/blob/main/specs/orklore-research.md#disabled-session-trial)
behind disabled development gates. No live activation is approved.

Start only on an explicit action for a personal, single-contributor checkout.
The main frame requests one trial for the current workspace. Electron main
owns a cancellable, desktop-authenticated loopback response scoped to that
ready workspace. One stream owns one run. A new connection cannot resume
an older run. Only aggregate counts cross the response. Stop cancels the
stream, clears the UI and rejects late updates. Workspace replacement,
loss of readiness, window loss and exit must end the run. No automatic retry.

Keep only transient correlations and counts in the sidecar. Bind fresh
Taskmaster evidence and delivery to this run. Count only acknowledged
work after its completion history write succeeds. Preserve missing evidence.
Never start checks or store research data in ordinary records. The observer
must not determine whether an ordinary operation can succeed.

## Consequences

The indicator and stop action remain available while working. No disk
recovery, enrollment migration, historical backfill, hosted service or
transfer is needed. Results describe reported checks on selected Taskmaster
work only. Separate privacy review, disclosure and activation approval are
required before enabling this path with real activity. Verify transport
teardown and withdrawal races on each target before activation.
