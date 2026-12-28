---
type: Design Proposal
title: Safe expiry for hook diagnostics
description: Proposed ownership, evidence protection, cleanup and restore rules for future Codex hook diagnostics, with the shared account trace excluded.
tags: [orkworks, privacy, diagnostics, retention, recovery]
status: draft
workflow_status: proposed
---

# Safe expiry for hook diagnostics

[Issue #2173](https://github.com/Rambolarsen/orkworks/issues/2173) tracks
the gap. This proposal authorizes no capture, migration, setting change or
deletion. The [approved direction](../../../specs/gdpr-readiness.md#scoped-owner-approved-retention-direction--2026-12-10)
sets a configurable seven days after completion for eligible diagnostics.
The [preview boundary](2026-12-10-report-diagnostic-retention-preview-design.md)
still excludes routine diagnostics.

## Decision for review

Retire automatic account-file writes when the supported reporters can switch
together. Keep normal hook delivery and attention behavior independent of
diagnostic capture. If the [Codex qualification workflow](../../agents/harness-integration-contracts.md)
still needs event correlation across tool calls, permit only an explicitly
started, bounded diagnostic run for one workspace. Prefer a memory-only run
when the owner can review the result before closing it. Require a demonstrated
need for review after restart before building the persistence option below.

| Option | Consequence |
| --- | --- |
| Age the current file or trim it per workspace | Reject. A rewrite can preserve old rows from other workspaces. The file has no reliable completion time or pin inventory. |
| Stop automatic recording and keep qualification in memory | Preferred first step. A restart loses the trial. No new durable capture, background timer or restore record is needed. |
| Save completed opt-in runs | Conditional option for review after restart. Each run needs its own ownership, expiry and restore evidence. |

The [two-workspace fixture](../../validation/routine-diagnostic-retention-qualification.md#expiry-and-deletion-coverage-on-2026-12-28)
shows why file age fails. Treat the current account trace, lock and temporary
files as outside every workspace inventory. Never split, import, backdate,
truncate or remove them on upgrade. Existing rows may remain indefinitely.
Surface that limitation even if a future workspace preview has zero candidates.
A separate account-level removal design would need to stop all old writers,
establish custody and evidence status across workspaces, show impact and
obtain a specific decision. Session deletion cannot grant that authority.

## One run, one owner

Both options use the same admission rules and field limits. For memory-only
qualification, show the result only to the original owner. Drop the buffer on
dismissal, workspace change, owner loss or ten minutes after finish, whichever
comes first. Recheck that deadline before every read, including after sleep.
Disable saving and background export. A run that needs an evidence hold
must use an approved evidence process from the outset.

For the conditional persistence option, show the save decision before
admission. A failed save cannot silently become an export.

1. The owner starts a run for the current account and workspace. Show the
   purpose, allowed fields, duration, size limits and recovery limits before
   starting. Capture starts off. Require a fresh decision after a switch,
   restart or loss of the original authority. A reporter that cannot bind to
   the live authorized run skips capture. Never fall back to the shared file.
2. The sidecar owns the run. Bind its opaque, never-reused ID to the account,
   stable workspace identity, active writer generation and format version.
   Accept only authorized hook events from that generation. A path, payload
   field, process ID or environment flag alone cannot establish ownership.
   Keep capture work off the hook delivery path. No network recipient is added.
3. Collect in memory for at most 15 minutes or 16 events, whichever comes
   first. Cap encoded content at 16 KiB. Allow known event kinds, ordered
   positions, allowlisted key-presence flags, bounded delivery results and
   run-local ordinal labels for equality checks. Discard the mapping at close.
   Never persist original turn or tool IDs, arbitrary scalar strings, session
   IDs, workspace paths, tokens, prompts, tool arguments, output or responses.
   Reject malformed input. If the run loses events or exceeds a bound, show
   incomplete coverage and discard it without publishing a partial record.
4. On explicit finish or a clean limit, stop admission, drain accepted work
   and verify the original owner. A hook `Stop` alone cannot finish a run.
   Abort on cancellation, lost authority or failed validation. Only for an approved save can the owner
   commit an immutable record with an authenticated UTC completion time,
   schema, ID, owner binding, exact content identity and initial pin state.
   Publish the payload and its inventory entry atomically under private
   permissions. Keep interrupted or ambiguous publication unavailable for
   recovery. Never infer completion from modification time or last access.

Proposed capacity is 32 saved runs per workspace and 512 KiB of total payload.
Refuse new saves at either limit until space is available. Never evict a pin,
replace the oldest record or run an unreviewed cleanup to make space.
These limits and the capture workflow need owner approval.

## Preview and automatic cleanup

Capture and automatic expiry are separate controls. Disabling capture stops
admission and cancels unfinished runs. Disabling expiry stops new removal
decisions. A committed suppression must still finish. Neither operation clears saved evidence. Existing session,
report and replay timers stay independent.

- Use the original owner's read-only snapshot. Show scope, policy revision,
  age threshold, count and known bytes by reason, earliest eligible date,
  backup exclusions and recoverability. Distinguish a complete empty set from
  an unavailable inventory. Busy, incomplete or untrusted snapshots cannot
  authorize deletion. Never list another workspace's rows or raw identifiers.
- Require an explicit decision on the preview before enabling a schedule or
  changing it for saved records. Bind consent to account, workspace, policy,
  reviewed inventory revision and whether future completed runs are included.
  A stale preview requires a new decision. Newly discovered historical rows
  and imports always require review. Keep an approved cohort separate from
  the changing inventory so an ordinary new run cannot silently expand scope.
- A completed, approved run becomes eligible at or after completion plus the
  configured number of 24-hour days in UTC. Off has no cutoff. Reject future,
  missing or invalid completion times, rollback and unexplained forward clock
  jumps. On the first pass and after restart require a qualified time source before resuming. An
  uncertain clock delays expiry. Never substitute a filesystem timestamp.
- Protect active writers, readers, exports, evidence holds and unresolved
  references. Pin before exposing a run as evidence. Only the owning authority
  may release a hold. Unknown pin state blocks removal. Releasing a pin does not
  reset age. The next pass rechecks the original completion and consent.
- While the owner is available, check at workspace open and at most hourly
  thereafter. Process at most eight records per pass, oldest eligible first.
  Leave inactive workspaces alone. Report overdue work when the owner returns.
  Show eligible, protected, deferred, removed and recovery-required counts.
  The age threshold is eligibility, with no guarantee of immediate erasure.

## Failure and restore behavior

Use one serialized decision per run. The independent witness commits
suppression. Before that point, disabling expiry must cancel uncommitted
work or report the decision as pending until it can be reconciled. After
that point the record cannot be reopened or pinned. Recheck the current policy, authority,
record identity, pin revision, readers, clock and backup witness immediately
before committing removal. Use an owner-controlled store with qualified
no-follow access. Refuse links, substituted files, unknown formats or broken
custody. Do not scan a log directory or discover targets from filenames.

| Boundary | Required behavior |
| --- | --- |
| Before durable intent | A pin, disabled rule, changed target or stale lease wins. Leave bytes untouched. A busy writer defers the run. |
| Durable intent | Reserve the exact record and revision under the same lock used for pins. Refuse new reads and pins with a visible pending result. Make the suppression decision durable outside the rollback scope of the payload before removing bytes. |
| Interrupted or uncertain intent | Block reads and deletion until the owner reconciles the local decision and independent witness. A confirmed uncommitted decision releases the reservation. Never infer success from absence alone. |
| Committed suppression, payload present | The decision is irreversible. Retry removal of that exact identity only, including after restart or a later settings change. Preserve a mismatched replacement for review. |
| Removal failed or durability uncertain | Keep suppression active. Retry transient failures on a later pass with bounded backoff. Surface repeated failures and access denial for review. Report removal only after durable confirmation. |
| Restore or downgrade | Check before publishing, exporting or accepting writes. Suppress verified stale copies. Quarantine uncertain, unrecognized or conflicting copies. An older build that cannot enforce admission must refuse this store. |

Keep only opaque scope and record identities, revision, decision and progress
in recovery evidence. Exclude content and human-readable paths. Bind evidence
to its owner and protect it against rollback. Retain it while a supported
restore can reintroduce the record. Never discard it on a timer alone.
A missing or rolled-back witness, unverifiable whole-device restore or move to a different
account cannot prove freshness. Keep the restored inventory closed pending
review. Ordinary session access must remain independent. A local deletion
does not erase external backups, support bundles or exports.

## Evidence required before activation

First verify the operational need and approve the producer change. Qualify
the future owner and read-only preview in disposable fixtures before any
mutation work. A separate security and storage review must select the exact
authority, time source, rollback witness, receipt lifetime, compatibility
floor and durable commit protocol. Without those decisions, persistence and
automatic expiry stay disabled.

| Given | When | Then |
| --- | --- | --- |
| A shared trace with two workspaces | One workspace expires sessions or an old hook rewrites the file | No diagnostic deletion occurs and ownership remains unavailable. |
| A complete authorized run | The clock moves from one instant before seven days to the boundary | The run first qualifies at the boundary. Off, skew and unknown completion never qualify. |
| Private strings in free-text and unrecognized fields | A run closes, fails, restarts or is restored | No marker reaches a saved row, receipt, preview or log. Verify allowed labels still correlate within one run. |
| A pin, reader, policy change or replacement races expiry | Either side acquires the reservation first | Only one decision wins. A protected or substituted record is never removed. |
| A forced crash at each durable step | Restart twice with the same record, then a replacement | Pending work reconciles idempotently. Recovery never removes the replacement. |
| A backup from before deletion | Restore with a current, absent or rolled-back witness | Verified stale records stay suppressed. Uncertain records remain quarantined. |
| An old reporter or downgraded app | Upgrade, rollback or mix supported versions | No cross-format cleanup or silent fallback. Ordinary hook reporting continues. |

Require native POSIX and Windows writer tests, permission and sharing failures,
concurrent writers, clock faults, full disks, workspace moves, account isolation,
and signed-package upgrade, rollback and restore drills. Verify the impact
preview with zero, protected, unavailable and over-capacity inventories. Record
build identities and residual risks before requesting separate live activation.
