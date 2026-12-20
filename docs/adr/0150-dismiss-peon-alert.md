---
type: Architecture Decision
title: Dismiss only the displayed Peon alert
description: Clear a single inferred wait while protecting newer prompts and automatic observation.
tags: [orkworks, peon, sessions]
---

# Dismiss only the displayed Peon alert

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-20

## Context

An incorrect Peon wait can persist after a redraw. Setting a manual override
and restoring automatic observation takes two writes. Another prompt can
arrive between them, and a failed second write leaves the override active.

## Decision

For [#3733](https://github.com/Rambolarsen/orkworks/issues/3733), extend the
desktop-authorized attention override request with `dismiss_peon` and the
displayed `attentionUpdatedAt`. Under the existing session and metadata locks,
check that the workspace, live session and stored record still describe the
same Peon wait. Reject a mismatch without writing. Clear the prompt and
return the existing automatic response in one transaction.

## Consequences

A delayed click cannot release a different wait. The desktop refreshes after
a conflict and leaves any new alert for the user to review. Older sidecars
reject the new action. No fallback sends input or sets a manual override.
