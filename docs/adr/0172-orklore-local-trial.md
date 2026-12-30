---
type: Architecture Decision
title: Exercise a workspace trial in development Privacy settings
description: Limit the local trial to explicit sample completions and in-memory counts. Keep live Taskmaster observation disabled.
tags: [orkworks, orklore, privacy]
status: stable
---

# Exercise a workspace trial in development Privacy settings

- Status: accepted for development and synthetic testing only
- Deciders: Repository owner
- Date: 2026-12-30

## Context

The [reported outcomes comparison](0171-orklore-reported-outcomes.md)
shows two fixed groups. We also need to test starting and stopping an
empty trial. Taskmaster accepts explicit completion packets but ordinary
work does not guarantee a verification report. Counting only reports
would hide completions without evidence.

## Decision

[Issue #4313](https://github.com/Rambolarsen/orkworks/issues/4313) adds
a development exercise under Privacy for the current workspace. Keep the
[local trial](https://github.com/Rambolarsen/orkworks/blob/main/specs/orklore-research.md#local-development-trial)
inside one mounted Privacy view. An explicit start creates a new in-memory
run. Only user-triggered synthetic completions can advance it. A completion
counts once even with multiple report revisions. Show verification gaps
and independent review coverage alongside the outcomes.

Keep the saved interest preference separate. Never infer permission from
that preference, the sharing demo or a prior run. Discard the trial on stop,
loss of workspace scope or leaving Privacy. Use the existing development
build gate. No app data subscription, new IPC, persistent storage, worker,
logs of outcomes or transmission.

## Consequences

There is no state to recover after a restart and no background activity.
The user must start again after leaving Privacy. Stopping clears only the
trial. It leaves recommendations, sessions and the interest preference alone.

A future live source would need a separate activation decision and privacy
review. Require post-consent admission and successful completion in the
same workspace and grant, deduplication across retries, and revocation
before processing queued work. An accepted packet alone cannot count as a
completion. Verify withdrawal races, disconnection and deletion with invented
work before considering activation. The development button grants no live
permission.
