---
type: Architecture Decision
title: Keep Peon capture bytes off disk until Save commit
description: Retain exact capture bytes in memory until explicit Save commit, with owner-managed custody of any later staging residue.
tags: [orkworks, architecture, peon, privacy, evaluation]
status: stable
---

# Keep Peon capture bytes off disk until Save commit

- Status: accepted with activation gated
- Deciders: repository owner
- Date: 2026-12-12

## Context

For #1077, the [packaged macOS proof](../validation/peon-capture-export-qualification.md#original-package-results)
found a complete plaintext stage when a worker was killed after ready and
before commit. The owner approved delaying the first capture-byte write and
disclosing any remaining postcommit residue to the owner.
[Approved scope and plan](https://github.com/Rambolarsen/orkworks/issues/1077#issuecomment-7649726312)

## Decision

Carry forward the attempt-bound, ephemeral capture, scoped desktop authority,
lease and activation gates from [ADR 0131](0131-ephemeral-peon-evaluation-capture.md).
Replace its precommit disk staging with the following ordering.

1. The private macOS helper creates and verifies an empty stage in the
   owner-selected directory before main consumes the capture. Use the
   existing exact worker argument. The new helper acknowledges preflight
   with `Q`. Each desktop version accepts only its own preflight byte,
   `P` for the older contract and `Q` for this one. Both mixed pairings
   therefore refuse before consumption and packet transfer.
2. After consumption, the helper retains the bounded validated packet in
   memory. `R` acknowledges readiness with an empty verified stage.
   Main rechecks local authority and synchronously dispatches the single
   `C` and EOF. Before this cutoff, cancellation closes the pipe and
   orderly cleanup removes the empty stage when possible.
3. After accepting the complete commit sequence, the helper rechecks the
   empty stage and destination, writes and syncs the exact bytes, verifies
   custody and publishes with atomic no-clobber rename. The success receipt
   still requires a drained acknowledgement and clean exit. An ambiguous
   postcommit result is unknown and gives no retry or packet restoration.
4. Save discloses possible temporary residue. A crash after commit may leave
   partial or complete bytes in the private stage, or a completed export
   without a receipt. The owner controls those files in the selected
   directory. Restart and session deletion do not manage this folder.
   Orderly failure retains best-effort cleanup of the exact open stage.

## Consequences

Precommit forced termination can leave a private empty stage. The worker
writes the capture only after it accepts commit. Memory, OS dumps, swap
and snapshots retain their own lifecycles. Postcommit staging and publication
remain subject to the platform and OS account boundary.

The [capture design](../superpowers/specs/2026-12-04-peon-one-shot-evaluation-capture-design.md)
and the [qualification evidence](../validation/peon-capture-export-qualification.md)
record the processing and verification requirements. Packaged native Save
and lifecycle qualification, provider/privacy prerequisites and explicit
owner approval still gate activation.
