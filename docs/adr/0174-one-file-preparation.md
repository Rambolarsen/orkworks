---
type: Architecture Decision
title: Prove one-file preparation without restoring launch authority
description: Keep the original child and assignment together across interruption while limiting startup to the approved input description.
tags: [orkworks, taskmaster, research, storage, recovery]
status: stable
workflow_status: accepted
---

# Prove one-file preparation without restoring launch authority

- Status: accepted for offline qualification on 2027-01-02
- Tracking: [#4398](https://github.com/Rambolarsen/orkworks/issues/4398) under [#610](https://github.com/Rambolarsen/orkworks/issues/610)
- Decider: Repository owner
- Date: 2027-01-02

## Context

If the sidecar loses its reply after it saves a child, starting again could
create a second child. Treating the saved assignment as permission could
start work after cancellation. [ADR 0162](0162-one-file-research-qualification.md)
also requires the child to discover the answer. The existing
[retained-file startup](../validation/research-startup-components.md#exact-selected-configuration-and-delivery)
includes the contents of each file. Omitting a capture would break that
contract.

## Decision

Use a distinct [one-file preparation](../superpowers/specs/2027-01-02-one-file-preparation-design.md)
for one ordinary Codex child. Review a fixed file description and the exact
instructions. Keep the file contents out of startup. Commit ordinary creation,
lineage and the complete assignment together through the
[linked storage owner](0106-joint-child-preparation.md). An ordinary save
followed by a separate assignment write could leave an orphan after a crash.

Apply the [research preparation ordering](../superpowers/specs/2026-11-13-research-preparation-authorization-design.md#new-scoped-research-persistence-policy)
to this profile. If revocation wins, deny the save. If the
worker already holds the exact permit, it may finish that save after volatile
revocation. A changed durable input or lost lease still prevents acceptance.
Only the uninterrupted original admission can proceed to a separate launch
decision. Recovery may establish what committed. It cannot issue permission,
recreate the file read or start a process.

## Consequences

A cancelled run may retain a prepared, unstarted child and its charges.
An unknown outcome keeps the slot occupied until reconciliation. The user
keeps control of the ordinary session and worktree.

Preserve existing store formats, startup bytes and approval rules. The
[first implementation plan](../superpowers/plans/2027-01-02-one-file-preparation.md)
covers only the private Rust decisions. This record selects no physical format,
migration, runtime activation or native trial.
