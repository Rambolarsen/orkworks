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

## Technical review proposal — 2026-12-11

**Pending owner acceptance.** This section refines the technical choices above,
not the accepted policy. In particular, it narrows what the preview can claim
about concurrently changing files. Neither the present source nor a merged
proposal establishes an enabled scheduler, qualified file operation, accepted
schema, or authorization to expire existing bytes. No live workspace inventory
was taken. Source inspection at `88a2667702c228caee497b6599d625c2ea695917`
identified the following seams and missing guarantees.

### Source ownership and readiness

| Surface | Current source evidence | Required before expiry |
| --- | --- | --- |
| Session and organization | [Private SQL store](../../../crates/orkworksd/src/session_store.rs) validates immutable creation identity and canonical finalization, and separately indexes `retention_at` from `lastActivity`. Its organization table includes choice, revision and `changed_at`, not the full Favorite/restoration contract in [legacy organization](../../../crates/orkworksd/src/session_archive.rs). | Format-2 authority and lossless organization/retention parity, including Favorite protection and restoration/change timestamps. Absent Favorite information is not false; do not consult an old JSON mirror to clear protection. Existing `retention_at` and history recency are not the replay age rule. |
| Raw replay and grid | [Metadata owner](../../../crates/orkworksd/src/metadata.rs) uses a per-session terminal-output lock, writes bounded `.terminal` replay and a separate `.terminal-size`, and clears the old grid on Resume. | One current replay owner and admitted-reader/writer fence across runtime, replay API, retention and Resume. A read returning an empty vector does not prove expiry or even known absence. |
| Activity and summary | `.ndjson` contains events and summary checkpoints; [anchored replay cleanup](../../../crates/orkworksd/src/metadata/replay_cleanup.rs) currently removes all three event files and clears the summary checkpoint cache for **full session deletion**. | Reuse only qualified directory/lease binding and durability primitives; do not call the all-payload removal method for expiry. The raw file is the sole eligible operand; checkpoints, grid, images and all other files remain unchanged. |
| Custody and actions | [Retention owner](../../../crates/orkworksd/src/runtime/retention.rs) has existing protection/revalidation for observations and full-session actions; [SQL deletion recovery](../../../crates/orkworksd/src/session_store/deletion_recovery.rs) ties tombstone jobs to exact creation/workspace/epoch. | Inventory each existing evidence owner, including processing/in-flight captured evidence. A recommendation citation pin is not a complete raw-replay pin inventory. A full-delete job cannot authorize replay-only expiry; a replay intent must not set a session tombstone or advance full-delete progress. |
| Backup and native filesystem | [Complete backup contract](2026-11-07-session-backup-restore-contract.md) already requires an exclusive maintenance claim, complete owner inventory, a consistent point Q, and validated backup/restore. Current anchored replay cleanup refuses non-Unix; a directory handle alone also does not establish identity-stable removal of an individual leaf. | Qualify supported native profiles and writer exclusion, exact leaf identity, synchronization and recovery. Refuse unsupported or uncertain profiles (including Windows until separately proved). Preserve format-1 and every non-replay payload; native tool storage and Git trees remain outside scope. |

The inventory above is a source-bound gap analysis, **not** a claim that format
2, Favorite parity, all replay pins or the complete backup pipeline are ready.

### Choice: conservative eligibility and age

Reuse the sidecar's selected workspace lease and existing per-session operation
owner rather than create a second cleanup service. The scheduler and preview
share a pure candidate classifier; only the scheduler can request a separate
exact effect admission. Verify each of the following, rather than infer Closed
from an indexed state, a PID check, a missing runtime, or a stale renderer row:

- Nondeleted exact creation, canonical finalized lifecycle (`dead` / `ended`,
  terminal status), effective Closed organization and known not-Favorite,
  no pending close, Resume, Delete, migration, ownership or evidence operation;
  replay writers drained, no unresolved recovery, all relevant owners readable
  and no current or admitted raw replay pin. Archive and Favorite remain protected.
- A regular, contained, uniquely owned raw replay file, with exact native
  root/directory/leaf identity and sufficient timestamp evidence. Orphan
  files without the exact session association are not candidates.
- Proposed effective age anchor is the latest of valid creation, last activity,
  recorded last output (if present), actual file modification time, and applicable
  organization changes (including restore/unfavorite), and owner-proved
  conservative upper bounds on terminal finalization and last content mutation
  of this replay incarnation. Include the bounds in the maximum even when they
  are distinct from activity/output/mtime. A present invalid optional value is
  not absent; missing required fields, future timestamps, impossible chronology, unknown organization
  changes or inability to bound finalization exclude the record. Do not invent
  an end or restore time from the scan clock, file creation, or recency index.
  A migrated record with inadequate evidence stays protected unless a separately
  reviewed conservative backfill can establish a valid bound. File modification
  time alone is not proof of age: the owner must establish a conservative upper
  bound on the last content mutation of this incarnation. Unaccounted external
  writes, timestamp preservation/backdating, or lost continuity keep it protected.
- Use UTC elapsed days (86,400 seconds), checked arithmetic, an inclusive cutoff
  (`anchor <= now - days`), and one captured clock value per preview; recheck
  with fresh time at effect admission. Qualify clock continuity against elapsed
  time, including forward jumps, regressions and restart; a discontinuity or
  unknown time confidence stops admission until authoritative time/age evidence
  is re-established. A wall-clock jump must not make newly closed replay old.
  The proposed 0 or integer 1–3,650 day setting is independent
  of the existing whole-session retention rules; no threshold is selected by this
  document. Missing, invalid, unsupported, or failed settings synchronization
  means no new expiry admission. Disabling or lengthening the policy revokes
  unadmitted work; an already admitted physical effect must settle or become a
  visible recovery condition, not be retroactively reported as canceled.

Using only file modification time is simpler but misses restore and finalization;
using only SQL `retention_at` is fast but misses external writes and organization.
The conservative intersection costs a bounded metadata stat per candidate and
may exclude older sessions, which is preferable to premature irreversible expiry.

### Choice: read-only advisory impact preview

Use a paged, sidecar-owned scan of the exact authority, not a renderer file scan
or a new full-history cache. The request supplies the proposed day value and a
bounded continuation; it supplies no file path, identity claim, pin decision or
delete capability. The response separates:

- eligible observed count, logical raw replay bytes, and allocated-byte estimate
  **only when available for every counted eligible file**; otherwise the allocated
  subtotal and unknown count, not a purported total;
- protected and unavailable counts with fixed reasons; known absent/no replay,
  completed expiry and unresolved recovery are distinct from zero-byte present
  files; no orphan, unknown or protected byte enters reclaimable totals;
- up to 100 rows of bounded session ID/title, age anchor/time, disposition and
  bytes where known, with content-free explanation of what is retained and that
  only an earlier complete backup might contain expired replay. The renderer
  presents logical bytes separately from estimated physical savings; compression,
  snapshots, open handles and other allocations can make actual savings differ.

Page by stable exact session identity, at most 100 rows and 256 KiB serialized
per response, using the accepted history read/response budgets; shrink the page
rather than truncate an identity or silently omit rows. Checked integer totals
and fixed reason codes are computed on the sidecar. Hold a short store read for
each page, do bounded file metadata work outside shared input/SQL guards, then
revalidate the page's owner revisions before returning it. The opaque scope binds
workspace/lease, database epoch/history generation, threshold, fixed scan time,
protection-source revisions and the continuation. A changed or unknown scope,
failed page, replay identity change **observed** during validation, or budget
exhaustion invalidates the result; no partial result is labeled complete. Require
one outstanding scan per settings view/workspace, bounded state (cursor, checked
counts and revisions, not all sessions/handles), cancellation on view or workspace
change and an idle timeout. Advance the scan cursor and aggregate once per
successfully processed page; reject duplicate, out-of-order and concurrent
continuations and restart after a lost response rather than double-counting.
Completion requires delivery and transport acknowledgement (not session
acknowledgement) of the final page against that scan generation before save. Do not keep a long-lived SQL transaction
or pin replay files merely while the user reads the preview.

**Completeness is coverage, not an atomic filesystem snapshot.** SQL generation
alone cannot witness external writes. Unless all relevant external owners later
qualify a common revision covering replay identity changes, report totals as
"Observed during preview [start–finish]" after covering all pages with unchanged
known authority/protection revisions. Prior page files may have changed since
they were observed; state that limitation and invite refresh. If stable owner
revisions are unavailable, show unavailable/partial instead of offering an
apparently complete preview. Do not promise exact instantaneous free space or
retain an unbounded identity set to simulate a snapshot. A quiescent full-tree
inventory would yield a stronger snapshot but unnecessarily block ordinary use;
the advisory scan is the recommended narrower contract.

Before a positive setting is applied, require a completed, unexpired sidecar
preview for that same proposed threshold and still-current scope; enabling is a
separate explicit settings save, not automatic deletion from rendering a preview.
Proposed validity is five minutes of monotonic elapsed time from successful
coverage. Both validity and idle timeout use a monotonic source; scope change,
cancellation, owner restart or lost age-clock confidence invalidate the scan
and save eligibility earlier. The settings owner consumes the completed
preview once in the same conditional save that checks the current scope and
setting revision; stale, lost, repeated or concurrent saves cannot grant a
second admission. A stale or incomplete preview requires refresh. Persist any
effective positive policy against the exact qualified workspace/database
incarnation. Restore, replaced authority and a different workspace invalidate
that admission; a retained positive preference is only a proposal until a
fresh preview and explicit save for the new authority. A normal restart may
reuse an unchanged, durably verified policy for the same authority only after
its settings synchronization and continuity checks succeed.
A new session or file is never admitted from the preview: the scheduler always
classifies again against current policy, identity, age and protections. Do not
present preview totals as a fixed batch the user has individually approved.

### Choice: one generation-scoped expiry state, separate from full Delete

Prefer a small private relational replay-state record bound to the session's
`(id, created_at)` and the format-2 database/workspace identity over a loose
sidecar marker or a renderer preference. This is a proposed logical contract,
not an accepted DDL or schema version. The store owns a non-reused replay
incarnation for each admitted recording lifetime, optional current intent,
and last completed expiry receipt (generation, completion time, logical bytes
removed). An imported record starts with an unexpired incarnation and no receipt;
absence is not evidence of expiry. Resume of retained replay advances the
incarnation at new recording admission without discarding existing bytes: the
new incarnation owns the retained file and subsequent output. Only a settled
expired incarnation has no old replay to carry forward; starting a new
incarnation never authorizes cleanup of a retained file. Existing metadata, organization and activity
records are not rewritten for this purpose. Marker transitions advance the
relevant view revision so exact reads cannot mistake an old generation for the
current one. Validated migration/header/activation and old-binary refusal must
be reviewed with #1244 before selecting any representation; no in-place silent
schema extension and no second authoritative JSON marker.

An intent is durable before any filesystem effect. It binds the workspace/epoch,
creation and replay incarnation, exact owner/root/directory/file identities,
policy/protection and admitted operation identity, and the known candidate bytes.
It identifies one effect, not a permission to remove whatever later appears at
that name. Reserve the exact session operation using existing action admission;
recheck current eligibility, writer/pin exclusion and object identity at actual
commit admission. No long filesystem I/O under the shared input/projection guard.
The admitted operation retains the lease and exclusion through physical settlement,
even if the initiating caller goes away. Archive, Favorite, new evidence-pin
admission and other protection mutations must serialize with this same effect
fence, including recovery. A conflicting protection request can wait or refuse;
never acknowledge a newly protected state while an admitted expiry could still
unlink its replay. If protection has already won, expiry cannot proceed. All
relevant owners must qualify this ordering; a check-only pin snapshot is not
sufficient. A reader already holding the validated old handle may finish using
it; a later reader gets a pending/unavailable status
until the marker settles. A platform that cannot establish identity-stable
removal and required directory durability under the qualified writer model must
refuse; no path-only fallback or forced handle closure.

| Durable state / interruption | Required behavior |
| --- | --- |
| No intent committed | No removal admitted. Missing raw file is unavailable or never recorded only as established by its owner. |
| Intent exists, exact original file still present | Only a new exact owner admission with current eligibility and identity may try the original effect. If now protected or disabled and no effect occurred, settle canceled without changing replay. If uncertain, retain unresolved state. |
| Original entry absent after interruption | Confirm the exact intended namespace and exclusion history. Only if the qualified owner protocol establishes the original effect/absence for this incarnation, repeat required directory durability and record completion. Intent plus unexplained absence alone is insufficient; mark unresolved when continuity/evidence is not established. |
| Changed file, directory, generation, lost lease, inaccessible entry or sync failure | No deletion of a replacement; retain recoverable intent and diagnostic reason. A sync failure may leave bytes absent but never earns completed expiry. Revalidate/recover only through the qualified owner; no blind retries. |
| Durably settled absence; expiry marker committed | Exact history says "Terminal replay expired" with time; no raw file is reported as available; event/Activity, images, grid, summaries, recorded Git and native resume reference remain. On lost response/restart read marker, do not re-delete or double-count. |
| Resume after completed expiry | Existing explicit native resume gates still apply. Only new recording admission advances the incarnation; old receipt remains historical, not current availability. A failed Resume before new admission leaves the old receipt unchanged; new recording is initially not recorded until data exists. An unresolved intent blocks conflicting Resume until the owner resolves it. The prior grid clear remains independent. |
| Full Delete or backup maintenance | Serialize with/settle pending expiry under original owner, then use the existing exact full-delete or maintenance contract. Full session deletion eventually removes the replay state with the session; no new authority for this policy to delete other payloads. |

Prefer this SQL state plus qualified leaf operation over moving replay to a new
trash directory: a rename-based design would add retained payloads and another
namespace, recovery and backup owner, but would still need the same exact
identity guarantees. If native qualification cannot prove interruption recovery
with the direct contained operation, narrow support or revise this design; do
not weaken the proof. The precise native durability/identity protocol and schema
are follow-up **gates**, not implementation assumptions.

### Backup, verification and delivery gates

Use [the accepted complete backup contract](2026-11-07-session-backup-restore-contract.md)
and #1250, not a separate replay backup or a promise to recover old bytes. The
maintenance owner stops new expiry admissions, drains admitted effects and
requires settled exact replay state before point Q. At Q the complete bundle
includes logical replay incarnation/receipt state in the closed SQL image and
all existing external evidence. Validate intentional absence for the current
expired incarnation, normal retained replay or qualified optional absence; a
pending/contradictory/unreadable marker makes recovery incomplete. Restore the
chosen consistent historical state; do not merge current replay into a restored
expired generation, create a marker from mere absence or restore a past approval
capability. Restore always invalidates effective expiry admission, even if a
positive setting or its old authority identifiers appear in the bundle or in the
Electron preferences; the restored authority needs a fresh preview and explicit
positive save before expiry can run. A verified earlier bundle may have replay
bytes, but restoring it has the existing point-in-time implications and separate owner confirmation.
After expiry, turning the setting off cannot recover removed bytes; no automatic
rollback or restoration is claimed.

Proposed delivery slices (each gets its own issue or linked existing prerequisite,
review, and tests **after** the relevant design acceptance):

1. **Authority and evidence qualification.** With #1244 and #1250 confirm
   format-2 owner/organization parity, closed-time and replay-generation sources,
   complete raw-pin/admitted-writer registry and platform identity/durability
   profiles. In synthetic workspaces compare all protected/unknown/eligible age
   boundary cases including invalid/future dates, restored/unfavorited sessions,
   missing organization, new output, finalization/mutation bounds later than
   activity/mtime, forward/backward clock jumps and restart,
   timestamp-preserving unknown changes, and pin acquired between scan/admission.
   Unsupported or unknown evidence admits nothing; format-1 remains unchanged.
2. **Private replay state and recovery.** Review exact schema/header compatibility
   and native operation evidence; use synthetic crash injection before intent,
   after intent, before/after removal and sync, after completion/lost response.
   Interleave read, Resume, full Delete, repeated recovery, owner/workspace switch,
   Archive/Favorite/new pin after the final check before removal, changed
   leaf/directory, links and open-handle refusal. No false expiry,
   replacement removal, double accounting, orphan claim or non-raw mutation.
   Compare all other data byte-for-byte. Remain private, disabled and independent
   of existing whole-session retention.
3. **Read-only preview and setting presentation.** Prove exact scope/paging,
   complete versus partial, stale scope and observed external drift, literal
   logical/allocated/unknown accounting, repeated/out-of-order/lost pages,
   concurrent saves, max page and byte bounds, absent and expired views;
   positive save requires fresh one-use preview, missing sync or invalid
   setting fails off, read alone has no effects. Use the existing Electron/renderer
   boundary and selected workspace. On 724/10k/100k histories record scan time,
   native metadata latency, budget failures and memory; preserve the accepted
   history/input responsiveness budgets, no terminal text or full-history cache.
4. **Complete backup/restore and controlled activation.** Qualify consistent
   present/expired/absent and unresolved-state negative bundles, restore with
   a previously positive preference (new expiry remains off), old-binary refusal,
   exact supported OS/file profiles and owner-approved rollout.
   Require full repository verification/current-diff review/CI and accurate
   source-versus-install documentation. No format-1 pruning, migration shortcut,
   setting enablement, live restart or deletion until separately authorized.

Technical review checkpoint (dependency 5: unqualified format-2/backup/evidence
owners; blast radius 3: shared replay/action/read paths; state changes 5:
intentional irreversible removal; reversibility 5: no local inverse after
removal; uncertainty 5: exact native and schema evidence not qualified). This is
**ready only for proposal review**, not for implementation: no acceptance or
runtime qualification is implied. Review especially the stricter age bound,
advisory scan completeness, marker generation/absence proof, and maintenance
serialization. The gates intentionally leave platform and serialized schema
choices unaccepted until their evidence is available.

Adversarial design review disposition: the initial proposal left protection
mutation ordering through physical settlement, forward clock discontinuity,
page retry/one-use save, and restored-policy admission underspecified. A second
review found that the age bounds needed to participate in the actual maximum
and the preview lease needed monotonic validity. Those cases are now explicit
and assigned to the qualification slices above. Source references and the
existing policy/backup boundary were corroborated. This review is not owner
acceptance or proof of a qualified implementation.

## Scoped qualification continuation — 2026-12-11

The owner replied "keep going" to the recommendation to approve the PR #3279
technical direction **for qualification against synthetic workspaces, not live
deletion**. [#3285](https://github.com/Rambolarsen/orkworks/issues/3285) tracks
only the first, pure eligibility/age qualification slice. Keep the distinction
between synthetic input claims and facts established by real owners. The test
fixture uses a three-way qualified/protected/unavailable disposition for each
required owner fact, a supplied (not discovered) qualified UTC clock, the
proposed day bound, and conservative bounds from the technical proposal. A
valid age maximum is inclusive at the exact elapsed-day cutoff and must include
all supplied upper bounds. Absent optional last output or an empty known
organization-transition list are distinct from missing/invalid required facts.
An unavailable clock or owner fact cannot become eligible. The fixture emits
observed candidate classifications only; no path, file effect, permission,
settings persistence, SQL, runtime wiring, or callable production API.

Qualification plan: first assert each positive/negative owner fact and policy
boundary, then prove invalid/future/impossible timestamps, later finalization
and mutation bounds, restored/unfavorited age, UTC offset/subsecond cutoff and
unknown clock cases on deterministic inputs. Run the exact Rust integration
fixture, formatting, docs checks and required hosted Rust/Docs CI; review the
scope for accidental effect admission. Source mapping and actual owner/native
clock/file/backup qualifications are deferred; the test does not supply those
proofs. This scope records no accepted schema, implementation authority for
pruning, new setting value or activation. #1249, #1244 and #1250 remain open.
