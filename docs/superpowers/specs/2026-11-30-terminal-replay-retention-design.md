---
type: Design Proposal
title: Separate terminal replay retention and storage impact preview
description: Proposed opt-in expiry of raw terminal replay while retaining ordinary session history and protected evidence.
tags: [orkworks, sessions, replay, retention, storage]
status: draft
workflow_status: policy-accepted-technical-design-pending
---

# Separate terminal replay retention and storage impact preview

Tracking: [#1249](https://github.com/Rambolarsen/orkworks/issues/1249), under [#1240](https://github.com/Rambolarsen/orkworks/issues/1240). This is a proposal for owner review. It changes no current retention setting, file, or runtime behavior. The accepted [session storage contract](../../../specs/session-storage.md) and [ADR 0103](../../adr/0103-sqlite-session-storage.md) preserve all external payloads during migration. This policy may be implemented only after the format-2 ordinary store, complete backup/restore in #1250, and a separate owner decision on this proposal are qualified.

## Evidence and selected boundary

The accepted storage investigation counted about 1.04 GiB of event/replay files across 724 records; this is historical evidence, not a current reclaimable-byte estimate. Current source writes raw terminal output to events/{session-id}.terminal, the last recorded grid to events/{session-id}.terminal-size, and accepted activity and summary events to events/{session-id}.ndjson. Session image bundles, workflow observations, recommendations, plan/review evidence, and the coding tool's own native history have separate owners. Full session deletion currently removes the three event files together; it does not provide a replay-only expiry operation. The accepted SQLite design keeps these files external and requires quiescent complete backups.

The narrow first policy expires only the raw .terminal file. It retains the session row, native reference, title, summary, lifecycle outcome, Git facts, event/Activity history, terminal-size sidecar, images, and every separately owned evidence store. The last grid can remain with an expired replay; the existing Resume path clears it before new output, so the old grid is not applied to a later run. A broad events-directory trim would erase Activity and provenance; deleting whole sessions would defeat the requested separation. Neither is part of this policy.

## User choice and eligibility

Add one independent setting, "Delete terminal replay for closed sessions after (days)," with 0 meaning off and a new default of 0; all existing effective settings remain unchanged. A positive choice is an integer from 1 through 3,650 days. Older settings and a missing Electron-to-sidecar settings sync resolve to off; no background expiry starts from a compiled default. Changing ordinary auto-archive or archived-session deletion settings does not enable replay expiry.

A candidate must be an unfavorited Closed session in the selected, leased workspace, with a settled terminal end, no live or finalizing runtime, no pending session operation, and no unreadable organization/retention state. Active and Archived sessions are protected, including previously manual-Archived records promoted to Favorite. A managed worktree or native resume reference is not itself deleted. If any source-owner evidence pins raw replay bytes, or the complete protection inventory cannot be established, that session is excluded. A later policy can review wider eligibility separately.

Age is measured conservatively from the latest valid createdAt, lastActivity, terminal-file modification time, and any applicable organization transition time. This avoids using an old output timestamp to expire a recently closed or restored session. Missing, malformed, future, or unreadable timestamps make the candidate unavailable; the scanner never guesses an age. A newly resumed session is ineligible until its new runtime ends and its new replay ages.

## Read-only impact preview

Settings offers a read-only preview before a positive value is saved and whenever the user requests it. The sidecar reads only the exact selected workspace's authoritative format-2 session and organization state and file metadata; it does not open terminal contents or use renderer-supplied paths. It reports the selected threshold, candidate count, per-session title/ID, age, logical file bytes, an estimated allocated-byte total when the platform can establish it, and counts/reasons for protected or unavailable records. Each candidate explains that expiry removes OrkWorks terminal replay while retaining session facts and the separately gated native resume reference; an older verified backup is the only possible source of deleted replay bytes, and no backup is promised. It never displays terminal text or treats an unreadable directory as zero bytes.

Results are bounded pages of at most 100 sessions with a workspace/store revision cursor. The UI calls a total complete only after all pages are read under the same revision. A changed workspace, setting, store revision, or file identity invalidates the preview and requires refresh. Estimates are advisory: snapshots, compression, hard links, and concurrent changes may make actual freed disk space differ. Files with unknown type, ownership, identity, link status, or size are excluded rather than counted as reclaimable. Preview performs no deletion, session selection, acknowledgement, resume, or approval action.

## Durable expiry and recovery contract

After owner approval and implementation qualification, the sidecar alone may apply the setting under the selected workspace lease. It reserves one exact session operation, rechecks eligibility and the current file identity immediately before effects, and records a durable replay-expiry intent tied to the immutable session identity. It removes only that session's regular .terminal entry through contained, no-follow, handle-relative operations; a symlink, directory, alias, unexpected hard link, changed identity, lost lease, or uncertain metadata stops the operation. Directory durability is confirmed before the intent becomes a completed expiry marker. A missing file without a completed marker is "unavailable" or "never recorded" as evidence permits, never silently "expired."

An interrupted intent is retried only for the same session and verified file identity. If the file was already removed, recovery repeats the required durability check before completion. If identity or ownership has changed, recovery stops visibly and retains the intent for explicit repair; it does not delete a new file. Resume, full Delete, and replay readers serialize with expiry. A reader admitted before removal may finish from its validated handle; a later read sees the completed marker and no replay, never a partial file. On Windows, an open handle that prevents deletion defers expiry instead of forcing closure. A pending partial expiry is resolved before Resume; an explicit later Resume starts a new replay generation and clears the current availability marker without restoring old bytes. Expiry never revokes native resume, rewrites event history, or claims to delete the coding tool's own transcript.

The completed marker is kept with the format-2 session until full session deletion so history can say "Terminal replay expired" rather than showing an unexplained empty terminal. The exact SQL representation and format migration must be reviewed with #1244; no format-1 pruning is proposed. Backup maintenance blocks new expiry, drains or resolves pending intents, and copies the database, markers, and remaining external files as one verified set under #1250. Restore retains an expired marker and does not fabricate deleted replay. A backup with unresolved expiry state is incomplete, not a successful recovery point. Rollback disables future expiry and preserves all remaining data; it cannot restore bytes already deleted without a complete earlier backup.

## Delivery and review sequence

1. Obtain owner acceptance or revision of the policy, eligibility, age rule, marker/recovery behavior, and preview wording. Amend the authoritative session-storage spec and record the accepted architecture decision before dependent code. Keep format-1 behavior and existing defaults unchanged.
2. Create scoped implementation issues for format-2 retention state and contained file cleanup, the read-only preview and Settings control, and #1250 backup/restore integration. Reuse the existing session action, lease, and external-cleanup boundaries; do not invent an unrelated file service.
3. Prove with synthetic copied workspaces: old and recent Closed sessions, live/finalizing/Archived/Favorite protection, malformed state and timestamps, symlink/hard-link/identity races, stale preview cursor, interruption before and after unlink, resume, full Delete, backup and restore. Verify Windows NTFS and supported Unix file ownership/durability separately. Confirm a missing or failed settings sync keeps expiry off.
4. Run scoped Rust/desktop checks, full repository verification, current-code review, and CI before activation. Measure preview latency and bounded response size on the accepted 724/10,000/100,000-history fixtures; no full-workspace scan may block terminal input. Update user guidance and distinguish source behavior from packaged releases.

This proposal contains no destructive operation, migration, native session action, or new runtime authorization. The first production policy remains disabled until the reviewed implementation and backup gates pass.
## Design review and remaining gates

This proposal deliberately defers runtime behavior. Dependencies are high (format-2 activation, #1250 backup, and existing evidence owners); blast radius is moderate (one optional external payload); state change and rollback cost are high once bytes are removed; uncertainty remains high on cross-platform file identity, physical freed-space estimates, and complete evidence protection. The narrower Closed-only, raw-file-only policy, off default, exact preview, and backup gate reduce exposure but do not make deletion reversible. Review disposition: ready for owner policy review, not ready for implementation or native qualification. A reviewer should challenge the age source, Archive protection, reader/Resume serialization, and the completed-marker backup contract before accepting it.

## Scoped owner policy acceptance — 2026-12-10

The owner replied “sounds good” to the proposed opt-in replay retention,
**off by default**, with Favorites, archived and active sessions protected;
only raw terminal output expires, and session summaries, Activity and native
resume references remain; a read-only storage impact preview precedes enabling
deletion. This accepts the policy direction for eligible unfavorited Closed
sessions, not a new expiry threshold for existing data, a retention setting
change, or permission to delete any files. Existing evidence and finalizing
or unknown-state protection remain intact.

The [session storage contract](../../../specs/session-storage.md) and migration
remain preservation-first. The 30-day replay candidate in the broader
#2173 retention discussion is not accepted by this decision; the separate
replay setting remains off by default unless a later explicit policy decision
changes it. No existing session default, archive choice or stored replay is
changed.

Retain the proposed age calculation, bounded preview representation, exact
file-identity and ownership rules, durable marker, reader/Resume serialization
and backup/recovery contract for concrete technical review. The owner has not
separately accepted those implementation and schema details. Format-2 migration
and #1250 complete backup/restore qualification remain prerequisites. Review
the remaining technical choices and update the ADR and scoped implementation
plan before dependent code or any activation.
