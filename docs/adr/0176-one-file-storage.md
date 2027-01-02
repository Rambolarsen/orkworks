---
type: Architecture Decision
title: Save one-file preparation in a fresh linked pair
description: Propose a separate qualification pair and require evidence of the original joint save before reporting a prepared child.
tags: [orkworks, taskmaster, research, storage, recovery]
status: draft
workflow_status: proposed
---

# Save one-file preparation in a fresh linked pair

- Status: proposed for offline qualification only
- Tracking: [#610](https://github.com/Rambolarsen/orkworks/issues/610)
- Decider: Repository owner, pending review
- Date: 2027-01-02

## Context

[ADR 0174](0174-one-file-preparation.md) requires one ordinary creating
session and its assignment to survive together. A lost reply can leave two
intact files that agree about the child but disagree about later work. A
restore of just the ordinary file could discard a later deletion. Comparing
the child's identity alone would miss the loss.

The retained research profile requires the file contents at startup.
Passing those bytes would answer the one-file question for the child.
Changing the existing decoder would also change what earlier users approved.

## Decision

Propose a [fresh disposable pair](../superpowers/specs/2027-01-02-one-file-storage-design.md)
for qualification. Keep the reserved linked ordinary schema 2 and propose
hierarchy format 8 with a distinct one-file catalog, command and digest
domains. Preserve the existing ordinary lineage contract. Leave all current
stores and the format 7 reader unchanged. A second, independent assignment
database would split ownership of the run and its capacity.

Use the [original paired worker](0111-original-pair-native-owner.md) for a
single joint commit. Bind the original inputs, ordinary creation, attachment
and charges to that commit. Require the owner to establish continuity of
**both** files through the current view. Without that evidence return
unavailable, even when the stored proofs match. Report rollback only on
positive evidence. A recovered outcome never grants a start.

## Consequences

A lost reply can leave a charged, unstarted child. Keep the slot and
allocation until proven settlement. Never retry, delete the worktree or
recover a permit from history.

The [next plan](../superpowers/plans/2027-01-02-one-file-storage.md)
covers private checks on supplied bytes only. No platform has qualified
both the reader and the paired owner. This proposal grants no implementation,
migration, store creation, activation or live-run authority.
