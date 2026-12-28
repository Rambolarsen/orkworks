---
type: Validation Evidence
title: Routine diagnostic retention producer qualification
description: Source and isolated synthetic evidence for the unresolved seven-day routine diagnostic retention class under issue 2173.
tags: [orkworks, privacy, diagnostics, retention, validation]
status: stable
---

# Routine diagnostic retention producer qualification

[Issue #2173](https://github.com/Rambolarsen/orkworks/issues/2173) remains open.
This follow-up to the [approved retention direction](../../specs/gdpr-readiness.md#scoped-owner-approved-retention-direction--2026-12-10)
and the [report/diagnostic preview design](../superpowers/specs/2026-12-10-report-diagnostic-retention-preview-design.md)
inspects source at `9e53181e` (2026-12-10), after the read-only Brain report
preview merged in [#3214](https://github.com/Rambolarsen/orkworks/pull/3214).
The original inspection made no product changes. Subsequent logging changes and the 2026-12-28 source audit below used synthetic data. No live user storage was inspected or changed.

**Result: unavailable, not an empty inventory.** The inspected production
writers do not establish a persisted routine diagnostic segment with independently
proven workspace ownership, completion, evidence custody and a read-only capture
contract. The seven-day duration is an accepted design direction, not permission
to expire the nearest file named diagnostic. Do not change the preview to zero or
make any existing trace eligible.

## Current reporter behavior

Both source reporters stopped automatic account-file capture after the audit
below. The POSIX regression now checks an absent trace and an unchanged
backdated fixture across two workspaces. The Windows fixture checks absence
after hook delivery. Older installations can still write the shared file.
No upgrade or workspace operation imports or expires it.

The [temporary session check](../adr/0165-codex-diagnostics.md) uses no
account file. The Rust test `real_reporter_and_desktop_are_separate_and_revoked_on_resume`
uses an authenticated loopback server and the POSIX reporter to exercise
role separation, numbered correlation, absence of a new trace and writer
replacement. This source fixture does not qualify a published installer.

### Legacy account inventory

Follow the [account review procedure](../user/privacy-requests.md#legacy-codex-account-inventory).
The source tool checks only the immediate hook directory. It groups
`report-harness-event-diagnostic.json`, `report-harness-event-diagnostic.lock`
and possible `.report-harness-event-` temporary files by case-insensitive
name. It never opens candidate files. It compares two metadata scans and
rechecks directory identity and modification times. More than 4,096 entries
(including unrelated files), detected changes, redirects, ambiguous candidates
or access failures make the result unavailable. Exit codes are 0 for a
completed observation, 1 for unavailable and 2 for unexpected arguments.

POSIX checks use directory descriptors and require the effective user to own
the home, inspected descendants and candidates. Windows checks paths and
reparse flags without verifying ACLs or ownership. Neither scan is atomic.
A stable count or byte total cannot establish that a writer stopped.
The synthetic tests in `legacy-hook-inventory.test.py` run through the docs
suite and exercise both observed and unavailable results without using
the operator’s account.

## Producer and custody inventory at inspection

| Source family | Observed writer and lifetime | Retention disposition |
| --- | --- | --- |
| Codex hook reporter's `report-harness-event-diagnostic.json` | `crates/orkworksd/scripts/report-harness-event.sh` and `.ps1` write one per-account trace at a fixed `HOME/.orkworks/hook-scripts` path. Top-level state is replaced on each Codex hook, with up to 16 capture events retained in the same record. The trace exists for hook qualification, including capture-only tool events. | Specific persisted candidate inspected below; **not a workspace-owned completed segment**. Preserve the trace and its synchronization/staging artifacts. |
| Sidecar tracing, Electron renderer/sidecar streams and optional health diagnostic | `crates/orkworksd/src/main.rs` initializes tracing's fmt layer, `apps/desktop/electron/main.ts` pipes readiness stdout, discards child stderr and logs sanitized renderer metadata, `sidecarLifecycle.ts` keeps a bounded 64 KiB readiness tail in process memory, and `apps/desktop/src/App.tsx` logs opt-in counts, timestamps and heap metrics. Only the manual health snapshot includes terminal IDs. | A stream or memory tail does not establish a stored artifact, completion or ownership. OS/launcher captures, support log bundles and user redirects are not an app-owned segment catalog. Do not scan log directories or add a log collector merely to satisfy this policy. |
| Input-fence timings, startup failure, Peon diagnostics | `input_fence_metrics.rs` uses process-wide counters and last slow-event state; `http/input_fence_diagnostics_handlers.rs` exposes its authenticated snapshot. Startup failure is part of session metadata (`metadata.rs`, `http/startup_diagnostics_handlers.rs`); Peon diagnostics are runtime/session projection (`session_types.rs`). | Counters have no stored segments; session-owned fields follow the session custody contract, not an independent seven-day diagnostic timer. A startup bug-report draft is a user-directed export, not routine retention authority. |
| Opt-in hook receipts and diagnostic qualification material | The [Antigravity receipt contract](../agents/harness-integration-contracts.md) selects a fresh private trial directory through `ORKWORKS_ANTIGRAVITY_RECEIPT_DIR`; `report-harness-event.sh` creates bounded receipt slots for that trial. Codex session-report/completion relay directories carry transport evidence. | A timestamp or fixed slot in a trial/transport receipt does not make it routine. Keep evidence and in-flight protocol custody intact. Unknown exports, native-provider files and external copies remain outside scope. |
| Independent Brain run history and usage | `taskmaster/brain_analysis_store.rs` writes report/current-run state and the background usage accounting file `brain-analysis-usage.json`; the report preview is separately qualified. | Reports follow their own approved policy; usage accounting controls run admission and is not an interchangeable debug log. No diagnostic sweep of report, accounting, recommendation or backup files. |

The desktop launch path omits executable and workspace paths from console output.
Link, terminal fit, workspace history, navigation, knowledge, Peon selection and
render boundary failures log fixed events. A user can still copy detailed render
errors. This source review does not cover earlier captures or published installers.

The Rust sidecar writes ordinary tracing to stdout alongside readiness markers.
The Claude delegated-work target uses stderr. Discarding child stderr in Electron
therefore leaves ordinary tracing in the bounded stdout buffer. The packaged
privacy recovery script can include stderr in startup failure reports.

The harness configuration warning omits the configuration path and parser
details. Workspace resolution, migration and session file diagnostics identify
the operation and use I/O kinds or JSON categories where available. Quarantine
still reports success or failure. The SQLite legacy-write warning reports
counts and keeps the detailed file list in the existing storage notice.

Treat captures as sensitive. The [workspace removal contract](../agents/runtime-contracts.md)
requires the removed metadata directory and record count. Interrupted deletion
and managed worktree recovery can log a retained worktree path. The JSON and
SQLite retention workers log operations and counts. Where available, failures
indicate the stage, whether the error is temporary or whether a record was
already removed. Review captures before sharing them. These changes add no collector or deletion job.

The Rust provider runner omits provider labels and raw process errors from
automatic warnings. The caller still receives the process outcome. Peon,
terminal and final scan messages retain operation names, bounded reasons,
I/O error kinds, generation numbers or phase where useful. Finalization
records stages, counts and completion flags without formatting nested replay
or metadata results. The audit found no explicit prompt, model response or
credential field in these trace calls. A provider error can contain arbitrary
text, which is why the failure tests inject synthetic private values.

This review covers application tracing in the provider and runtime paths.
It does not cover child tools' own logs, persisted evaluation captures,
returned diagnostics, panic output or extra tracing enabled in dependencies.

Only the first row identified a routinely updated persisted diagnostic record in
these writer paths. This is a source-slice inventory, not an exhaustive proof
that a packaged installer, plugin, native coding tool or OS never writes logs.
Unknown producers remain unavailable.

## Historical reporter predicate

The POSIX source's `clean_capture`, `clean_result` and final `record` construction
and the Windows writer's corresponding capture/result logic establish:

- Account ownership is derived from `HOME`, not a selected workspace or session
  lease. Session and native session IDs/cwd are intentionally excluded from
  the recorded schema; presence flags are not identity. Bounded allowed scalar
  values still include event correlation identifiers such as `turn_id` and
  `tool_use_id`; a content-field allowlist alone is not proof of complete privacy
  custody, and those values are not owner keys.
- The current record contains `event`, four environment/identity presence flags,
  `attentionPost`, `harnessSessionPost`, and `codexPayloadCapture`. Each retained
  capture contains `event`, `payloadKeys`, `payloadScalars` and the two post results.
  Neither level carries a completion timestamp or an independent segment ID.
  `Stop` is a turn-end signal, not a closed diagnostic segment or session-finalized
  receipt. Order and bounded count are not a time-based retention schedule.
- POSIX takes an exclusive `flock` on the persistent `.lock` file, retains the
  known prior capture entries, writes a private temporary file, and replaces the
  target. PowerShell obtains a named local mutex, stages a private file with ACL
  handling, and replaces or moves it. Those mechanisms serialize existing writer
  updates; they do not establish a lease-bound reader/deleter, durable expiry
  receipt, recovery suppression or backup authority. The lock, staging names and
  mutex are not eligible records. Do not infer native Windows sharing/durability
  qualification from reading the script.
- Every accepted hook can rewrite top-level state, even when no capture entry is
  appended. As a result file modification time describes a rewrite, not the age
  or completion of any retained capture. A later event can preserve older
  captured entries while refreshing that timestamp.

## Historical isolated synthetic evidence (macOS development host)

The existing POSIX regression `crates/orkworksd/scripts/report-harness-event.test.sh`
ran with a cleared environment and the fixture's disposable HOME and stub `curl`.
It exited 0, including its ordered capture / 16-row count and redaction assertions
and eight session-metadata helper tests. The PowerShell checks in that shell
fixture are source assertions only, not a Windows execution receipt.

A second one-shot fixture invoked the actual POSIX reporter with two synthetic
workspace directories A and B under one disposable account HOME. The process
environment was a fixed PATH containing a stub `curl`, the temporary HOME and
synthetic session ID/port/report token; it inherited no real session variables.
It used capture-only PreToolUse (A), PostToolUse (B), then a Stop (B), with
synthetic session IDs, cwd and correlation values. Before Stop the fixture set
only the synthetic trace's mtime ten days into the past. Assertions:

| Check | Observed |
| --- | --- |
| Two different workspace/session inputs | Both capture rows retained in one account file, in input order. |
| Exact emitted top-level and capture keys | No workspace identity, owner key, expiry pin or completion timestamp at either level. |
| Stop without an appended capture | Top-level event became Stop; the complete two-row capture vector stayed equal. |
| Synthetic stale mtime after rewrite | New mtime was more than nine days newer, despite unchanged capture rows. |
| File and explicit fixture values | File mode `0600`; synthetic native session IDs and fixture root path absent from JSON. |

All five assertions passed. Temporary fixture data was removed by the test's own
scope. This proves the age and scope mismatch for these source writers on this
host; it does not establish installed hook behavior, general redaction safety,
actual retained user records, full ownership or backup recoverability. No native
Windows, packaged app, or external restore drill was run.

## Expiry and deletion coverage on 2026-12-28

The source review used base `40ebaf85`. The checks below exercise distinct
owners. Passing session expiry tests does not establish reporter expiry.

| Record | Automatic removal and remaining gap |
| --- | --- |
| Account hook diagnostic | New captures displace old rows at the 16-entry limit. Without further captures a row can remain indefinitely. The session deletion paths do not clear this shared account file. The seven-day rule is inactive and the preview reports `unavailable`. |
| Session startup diagnostics | Stored with the session. Archive alone preserves the record. Deletion follows the session owner and its protection and retry rules. Copies in backups need separate recovery checks. |
| Runtime traces and redirected output | No app-owned persisted segment identified for automatic expiry. Launcher, OS and support copies have separate owners. |
| Peon evaluation | The gated [capture fixture](./peon-capture-export-qualification.md) uses in-memory deadlines. A user export remains under the user's control. |

Run `bash crates/orkworksd/scripts/report-harness-event.test.sh` for the
current POSIX check. It uses a disposable account and verifies that two
workspaces, a turn stop, malformed input and delivery failures leave the
backdated file and its timestamp unchanged. It also checks that permission
requests still deliver the expected attention fields.

In `runtime/retention.rs`, the `expiry_logs_the_operation_without_the_session_identifier`
test calls the JSON deletion pass exactly 30 days after a synthetic archive.
The caller receives the removed ID while the logged operation omits it. The
worker still uses the configured threshold in production.

## Retention gate and next decision

For an actual routine diagnostic family to enter the preview, the owner must
first identify an existing completed, independently owned segment (not a shared
rolling trace or live projection) and review the following together:

1. Exact producer, workspace/account authority and a stable, bounded segment ID;
   authenticated completion time emitted by the owner, not filesystem mtime.
2. Complete evidence/pin policy, explicit in-flight and unknown-schema refusal,
   field allowlist and data minimization; no raw prompts, terminal content or
   credentials. The owner must prove a read-only snapshot/capture can be
   current, complete and non-contending with an active writer.
3. A bounded preview with reasoned unavailable/zero distinctions. No additional
   persistence, settings changes or deletion in qualification.
4. A separately reviewed deletion, failure/retry, restart and backup/restore
   suppression contract and native platform/packaged qualification before
   enabling any actual expiry.

No inspected family satisfies this first gate. Keep routine diagnostics
**unavailable** in the existing preview. The
[hook diagnostic expiry proposal](../superpowers/specs/2026-12-28-hook-diagnostic-expiry-design.md)
describes how to limit future qualification runs and protect evidence if
persistence is justified. It grants no authority to change the current writer
or remove the shared file. Independent Brain reports have a
[separate recovery design](../superpowers/specs/2026-12-11-brain-report-expiry-recovery-design.md).
