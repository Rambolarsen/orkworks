---
type: Architecture Decision
title: Check current provider permissions in disclosure previews
description: Keep exact workspace and executable comparisons inside the sidecar.
tags: [orkworks, architecture, privacy]
---

# Check current provider permissions in disclosure previews

- Status: accepted
- Deciders: OrkWorks maintainer
- Date: 2026-12-14

## Context

Two installations can display the same provider and model even though the
resolved CLI path changed. Distinct directories can share a path over time.

## Decision

For [#3454](https://github.com/Rambolarsen/orkworks/issues/3454), compare the
complete current binding against the stored grant for each workspace and
purpose in the existing private disclosure previews. Report only authorized,
changed, missing or unavailable. Keep fingerprints private and keep actual
admission independent. A disabled background route has no status.

## Consequences

Settings can guide a fresh review after an upgrade. A preview is a snapshot
and cannot start a send. Refresh after mutations and show unknown for older
responses or failed reads. Preserve existing recovery and explicit confirmation.
Verify changed transports, independent purposes and denial in the store, then
exercise preview validation and Settings through desktop tests.
