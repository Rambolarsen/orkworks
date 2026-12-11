---
type: Design Proposal
title: Independent report and diagnostic retention preview
description: Source-owned eligibility and a non-mutating first preview for the accepted report and diagnostic retention direction; deletion remains gated.
tags: [orkworks, privacy, retention, taskmaster, diagnostics, storage]
status: draft
workflow_status: accepted-preview-only
---

# Independent report and diagnostic retention preview

Tracking: [#2173](https://github.com/Rambolarsen/orkworks/issues/2173).
[The accepted retention direction](../../../specs/gdpr-readiness.md#scoped-owner-approved-retention-direction--2026-12-10)
sets configurable 30-day obsolete unprotected assessment-report and seven-day
routine owned diagnostic defaults. Replay remains independently opt-in/off
under #1249. This is the first proposed technical slice: a read-only preview
of the current report owner, with unsupported diagnostics reported honestly.
No expiry, setting mutation, backup rotation, store migration, or additional
legal/compliance claim is part of it. Review this concrete boundary before
any dependent product code.

## Source inventory and constraints

Source inspected at `cf59e345f41740901c4474275d18ba197ec673f5` (the merged
retention direction); no installed profile, live workspace data, credentials,
provider, or native harness was accessed. Paths below identify code-owned
names, not discovered user files. Current source and actual shipped stores
must be verified separately.

| Owner / data class | Source evidence and disposition |
| --- | --- |
| Active Brain reports | [ADR 0133](../../adr/0133-simplified-read-only-brain-analysis.md) supersedes legacy Brain flows. `crates/orkworksd/src/taskmaster/brain_analysis_store.rs`: `BrainAnalysisFile` format 1 stores `current_run` plus up to 50 appended `BrainAnalysisSnapshot`s in workspace-local `brain-analysis.json`; 8 MiB file cap; `completed_at`, `recommendation_ids`, and `current_run.snapshot_id`. `push_bounded_snapshot` count-evicts oldest entries, `record_completed_run` writes the run and appended snapshot atomically under the store write lock. Latest and previous are the last and penultimate entries. No time-based expiry exists. The pre-existing count cap is separate; the new policy must not claim that it already protects pinned reports. |
| Report consumers | `brain_analysis.rs` `status` returns history/latest/previous and current run; `evaluate_workspace_background_guardrails` and `latest_attempt_timestamp` use the latest snapshot. `apps/desktop/src/components/RecommendationsPanel.tsx` orders snapshots by completion time, compares the nearest earlier scored snapshot, and falls back to latest if a selected ID disappears. `taskmaster/mod.rs` `BrainAnalysisRecommendationMeta.snapshot_id` binds Brain cards, and `publish_brain_analysis_recommendations_with_hook` updates Proposed cards but preserves Accepted/Executing and terminal history behavior. `brain_analysis.rs` publishes recommendations before saving the report; a failed or unsettled publication can leave a reference without a report. Neither direction of linkage alone proves absence of pins. |
| Recommendation custody | `taskmaster/store.rs` `RecommendationStore::open`, `list`, `list_with_hashes`, `get` and internal recovery are not read-only operations: opening can create directories/migrate names and reads can recover journals, validate graphs and update caches. The list also enumerates all JSON files. `taskmaster/assessment_access.rs` `with_recommendations` can hide legacy records and, in its mutating path, supersede/redact them. A visible inbox, ordinary status endpoint, or successful best-effort list is not a complete protected-reference inventory. |
| Retired legacy reports | [Taskmaster spec](../../../specs/taskmaster.md) records removal of legacy routes in #3045 Track C; [simplified design](2026-12-06-simplified-brain-analysis-design.md) explicitly excludes migration of old assessment/readiness/improvement history. `specs/repository-agent-readiness.md` names `readiness-history.json` and `readiness-run.json`; old `assessment.json`, readiness and improvement files may exist. Their former producers' retirement does not establish deletion authority or complete historical reference inventory. Exclude every legacy or unknown store from the first preview; report unsupported, not zero bytes or no retained data. |
| Routine diagnostics | `crates/orkworksd/src/main.rs` `run_sidecar` initializes tracing's fmt layer; `apps/desktop/electron/main.ts` spawns the sidecar with piped stdio and forwards stderr to console, and `sidecarLifecycle.ts` retains only a 64 KiB readiness tail in memory. These paths do not establish completed, app-owned, independently expirable on-disk log segments. Startup and Peon diagnostics are session/runtime projections, not free-standing routine logs ([startup contract](2026-11-07-startup-diagnostics-design.md), [Peon contract](2026-08-27-peon-diagnostics-design.md)). |
| Reporter and qualification evidence | `crates/orkworksd/scripts/report-harness-event.sh` and `.ps1` maintain one account-level redacted `hook-scripts/report-harness-event-diagnostic.json`, with at most 16 recent capture events, lock/mutex and atomic replacement; the record has no authoritative completion time. It spans sessions and is used for hook qualification; file mtime is not evidence of completed retention ownership. Separate opt-in [reporter receipt capture](../../agents/harness-integration-contracts.md) is owned trial evidence. Exclude both, locks/staging, hook fingerprints, transport evidence, debug traces, and exported artifacts. No reviewed persisted routine diagnostic segment family was identified in these inspected writers. Retain the seven-day policy as pending owner-specific inventory; do not sweep OS/Electron logs or arbitrary directories. |

The key constraint is that a report shares a JSON container with latest run,
other reports and guardrail state. Removing the file would destroy unrelated
records. A candidate is an individual snapshot, not a path. An exact-byte
capture is needed for a truly read-only preview; current `BrainAnalysisStore::load`
uses a bounded file read but is not itself a complete no-follow identity or
strict duplicate/closure proof. Reuse qualified workspace owner and anchored
reader seams, not filename patterns, new general-purpose file APIs or direct
renderer filesystem access.

## Proposed first preview contract

1. **Scope and authority.** A user explicitly requests a preview of the selected
   leased workspace through the existing authorized Desktop-to-sidecar read
   boundary. Use an independent explicit Preview action and local integer day
   input 0–999 (0 = off, initial proposed value 30); reject other values. Do
   not bind it to the existing auto-save-on-blur session retention control.
   Off is a distinct state, not “zero eligible.” It saves no settings. Reject
   unavailable or replaced workspace owners, unknown formats, unfinished
   Brain runs and unsettled publication/recovery. The first slice supports
   only qualified legacy JSON recommendation authority: `format.json`,
   `session-store` or SQL/cutover evidence makes it unavailable; never fall
   back to retired JSON alongside an SQL owner. An absent report file is
   zero only with confirmed anchored no-follow absence and complete owner
   and reference evidence; unreadable/unowned/redirection is unavailable.
   The current load defaults on NotFound and status defaults on load errors;
   neither is an absence oracle. Use a source-owned immutable
   snapshot of the report store and complete recommendation/evidence custody
   joins. Do not call any API that replays recovery or applies redaction writes;
   the source owner must expose a qualified non-mutating capture, or return
   unavailable. Privacy redaction/authority remains independently enforced.
2. **Eligibility.** Obsolete means neither latest nor penultimate retained
   snapshot, not the current run's snapshot, not the nearest earlier scored
   baseline used by latest comparison, and not evidence protected by any
   retained recommendation or other accepted custody owner. In this conservative
   first slice protect all non-empty snapshot `recommendation_ids` (even if a
   card changed or disappeared) and every reverse `brain_analysis.snapshot_id`
   from the complete recommendation inventory, regardless of card status.
   Do not infer absence of a pin from an empty UI or truncated scan. A known
   dangling historical reverse reference to a report proven absent from a
   complete inventory is reported separately (reason unknown); the existing
   count eviction and card retargeting can produce ordinary dangling links.
   It is not a pin to any other extant report, nor proof of expiry. Preserve
   any existing forward-linked snapshot, and block classification if an
   inconsistent current-run reference, unclassified record or incomplete or
   contradictory custody could affect eligibility. Keep current/previous
   report behavior and all other retention
   rules unchanged. The existing 50-snapshot cap is not modified by preview;
   its interaction with pins must be reviewed before any future expiry work.
3. **Age.** One captured UTC `now` for the preview, parsed RFC3339 completion
   time, at least threshold × 24 hours since successful completion. Require
   valid start/completion, no future or backwards/ambiguous completion order,
   unique `brain-snapshot-<canonical UUID v4>` IDs (the actual producer
   grammar), bounded normalized timestamps and known closed record schema.
   No arbitrary stored string or filename is an opaque ID. Unknown, conflicting,
   invalid or unordered records leave the class unavailable rather than
   guessing age or whether the UI's time ordering matches append ordering.
   Never use mtime, a missing record, acceptance time or UI sort fallback as
   completion evidence. A newly obsolete old report may qualify only after
   these guards, not by changing the completion date.
4. **Bounds and no side effects.** Reuse 50 snapshots / 8 MiB report-file cap.
   Proposed complete-custody preview budget: at most 1,024 enumerated entries
   across recommendation namespace inspection, including non-record siblings,
   staging and journal entries; 1 MiB per recommendation record; 32 MiB
   aggregate inspected bytes (including report, custody and every re-read);
   5 seconds monotonic elapsed time; one in-flight preview per owner.
   These are candidate read-work ceilings, not new storage limits or measured
   capacity; stop at the first refusal, never silently truncate a protected
   inventory or change producer caps. At the deadline, refuse output and
   request cancellation; an unsettled native read retains its one work slot
   until it exits, with no queue or new worker. This is not a claim of hard
   native I/O cancellation. Capture against exact owner generation
   and stable file identities with qualified anchored, non-follow, regular-file
   reads. Prove the same read scope and exact currentness across both owners;
   if this cannot be done without runtime contention or recovery, report
   unavailable. Do not hold input admission or session/PTY locks across IO.
   No writes, cache repair, journal recovery, filename migration, lockfile
   creation, settings sync, inference, session mutation or background sweep.
   Detect changed inputs, source generation, threshold, or deadline; discard
   a stale result rather than reuse it for destructive authorization.
5. **Projection.** Use existing Settings retention UI, one explicit read-only
   workspace preview, no new background polling. Return only bounded counts
   for eligible/protected/too-young/unavailable and fixed reasons, plus opaque
   report IDs and completion dates for at most 50 typed rows. No report prose,
   model/tool content, paths or credential values. Show report snapshot's
   encoded logical bytes as an estimate only if the owner can compute it from
   the exact validated representation; the JSON container cannot be reclaimed
   per file and old/new serialization and allocation differ. Show unknown
   reclaimed bytes instead of promising physical space. Report recoverability
   as unverified (no approved deletion or restore), not as recoverable merely
   because a source or backup may exist. Unsupported diagnostics
   and legacy stores display unavailable, not zero or deletion eligibility.
   A report becoming unavailable does not change the user's selected report or
   trigger a run. Preview status is not an expiry receipt or permission grant.

## Recovery and implementation boundary

A future deletion design must review an exact store-owned read/modify/replace
of only approved candidates, serialize with Brain publication, recommendation
and privacy custody, preserve the current run/latest/previous and unrelated
bytes semantically, and revalidate ownership, currentness and protections
before an effect. Reuse existing storage lease/publication and durability
primitives only after compatibility qualification; do not reuse a session
Delete journal as report authority. Define durable outcome/expiry evidence,
stale-selection UI, retry/crash windows, Windows sharing failures and backup
restore suppression without claiming forensic erasure. Old backups must not
silently re-publish erased records; unknown custody and post-replacement
uncertainty stay visible. No implementation or deletion is authorized by
this design. Diagnostics require identification of a specific independently
completed, owner-proven routine segment and a reviewed completion/age, pin,
writer and recovery contract before expanding the preview; do not add a log
collector merely to satisfy the seven-day policy.
The [follow-up producer qualification](../../validation/routine-diagnostic-retention-qualification.md)
found no eligible persisted segment: synthetic cross-workspace reporter events
shared one account trace and a later hook rewrote its mtime while preserving
the capture rows. Routine diagnostics remain unavailable; this is evidence, not
new producer or cleanup authorization.

## Qualification handoff and decision

A pure synthetic classification check on six made-up rows (completion ages
63,62,61,40,39,4 days; latest F and penultimate E; D is the nearest earlier
scored predecessor; A reverse-pinned; C has a published recommendation ID)
returned only B eligible. Eight assertions passed: baseline, newly pinned B,
running, incomplete custody, off, future timestamp, order reversal and duplicate
identity. This is a data-only check of the proposed rule, not native/store
qualification; no file or actual report was read or altered by the oracle.

The first separately reviewed implementation plan should be preview-only:
- deterministic classification at threshold minus/equal/plus one unit, no
  scores, mixed current/latest/baseline, historical forward and reverse pins,
  active and interrupted run, known dangling historical target versus
  unresolved current-run link, invalid/duplicate IDs, impossible ages, malformed or
  over-cap input, legacy/unknown data, budget and deadline refusal;
- actual copied synthetic format-1 stores with complete owned recommendation
  graph, pending/recoverable journal (byte-identical before/after preview),
  confirmed absent store versus unknown owner, unreadable/redirection or
  SQL/cutover marker with no legacy fallback, identical names in another workspace,
  stale owner generation and concurrent publication/root replacement;
- UI test for unavailable vs zero/eligible, scope switch while preview pending,
  stable selections, off vs zero, no settings write on blur or deletion/inference
  from rendering, bytes estimate and recoverability caveats and no report text;
- isolated macOS/Windows native containment and read-only receipt checks, full
  affected verification/CI and current-diff review before claiming the preview
  is available. No real user storage needed. New storage format or backup
  policy requires separate review, not a test-fixture shortcut.

**Owner review requested:** approve or revise (a) the current Brain snapshot
first scope and explicit diagnostic/legacy unavailability, (b) conservative
latest/previous/baseline and all recommendation-link/evidence protections,
(c) completion-age rule, finite read-work budget and preview-only projection.
The further exact recovery/deletion schema, user settings activation, legacy
and diagnostics producers, backup/restore and release qualification remain
gated. This is not a request to delete data or launch a native coding tool.

**Review disposition:** ready for owner review, not for implementation or
native qualification. A separate read-only reviewer challenged normal
dangling references under the existing count cap, recoverability, report ID
grammar, absence-vs-error, input bounds and auto-save coupling, enumeration
and deadline accounting, and the separate SQL authority boundary. These
clarifications are incorporated above; no implementation claim follows.

## Scoped implementation approval — 2026-12-10

The owner replied “i approve” to the concrete preview-only scope and
choices after #3207 merged. Implement the read-only capture, classification
and explicit Settings preview; observe the finite input/budget/custody
constraints. This does not approve expiry, deletion, settings writes, backup
rotation, legacy or diagnostic ownership expansion, or storage activation.
See the [preview-only implementation plan](../plans/2026-12-10-brain-retention-preview.md).

The [proposed Windows qualification design](2026-12-11-windows-brain-retention-preview-design.md)
records the native read-sharing/lease boundary. The actual Windows x64 graph
writer witness returned native access denied while the all-share preview reader
was held; ordinary recovery succeeded after release. Keep Windows unavailable:
no full reader or writer/recovery change is authorized by this negative evidence.

## Follow-up design

[Explicit Brain report expiry and recovery](2026-12-11-brain-report-expiry-recovery-design.md)
proposes a separate owner-reviewed transaction and restore boundary. The
accepted preview-only scope remains unchanged; expiry is not enabled.
