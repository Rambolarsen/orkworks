---
type: Architecture Decision
title: Bind temporary Codex diagnostics to a live session
description: Separate desktop control and short-lived reporter admission for memory-only Codex hook inspection.
tags: [orkworks, privacy, codex]
status: stable
---

# Bind temporary Codex diagnostics to a live session

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-28

## Context

The [shared trace](../validation/routine-diagnostic-retention-qualification.md)
cannot attribute records to one workspace. [Issue #2173](https://github.com/Rambolarsen/orkworks/issues/2173)
needs a way to compare hook fields without saving another copy.

## Decision

Use the [memory-only option](../superpowers/specs/2026-12-28-hook-diagnostic-expiry-design.md).
One sidecar router holds one slot. Electron main checks the selected workspace,
trusted frame and live Codex session, then asks for native confirmation.
Only the desktop credential can control the slot. Bind the confirmed writer
generation to a fresh desktop nonce. Recheck the loaded workspace instance,
session creation time and live report capability on each operation. Cancel
on lost authority. A six-second lease bounds cleanup if dismissal cannot reach
the sidecar. Reads also check elapsed and wall time after sleep.

Only the session bearer can reserve a single-use ticket. After normal delivery
the helper asks the local sidecar for admission with the observed time.
Without a ticket it sends no sample. Reject stale or overlapping admissions.
Order by strictly increasing observation time, allocate positions before
submission and withhold the preview until all reservations have settled.
Lost tickets, invalid samples or ambiguous ordering invalidate the run.
A reporter that cannot reach the sidecar at all is invisible. The preview
cannot certify that every hook fired or prove an attention transition.

## Consequences

The helper adds local work on eligible hooks even when capture is off.
Permission and attention reporting stay independent. A restart loses the
run. The preview exposes presence flags, bounded delivery outcomes and
ordinal labels only. The correlation map is discarded at finish. No trace,
export, new external recipient, deletion or restore path is introduced.
Older reporters can still write the legacy file.
