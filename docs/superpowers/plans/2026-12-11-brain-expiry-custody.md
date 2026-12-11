---
type: Implementation Plan
title: Brain expiry custody prerequisites
description: Source admission map and first synthetic-only reserved-reader proof for the approved prerequisite scope of report expiry.
tags: [orkworks, taskmaster, retention, privacy, storage, recovery]
status: draft
workflow_status: witness-implemented-review-gated
---

# Brain expiry custody prerequisites

Tracking [#2173](https://github.com/Rambolarsen/orkworks/issues/2173),
[scoped claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7613862021).
The owner said “Lets keep going” in response to the explicit request to
approve the [expiry and recovery design](../specs/2026-12-11-brain-report-expiry-recovery-design.md)
for **non-destructive custody prerequisites only**. The accepted
[read-only preview](../specs/2026-12-10-report-diagnostic-retention-preview-design.md)
remains the only product retention action. No new live reservation, deletion,
receipt/enrollment, settings, profile migration, backup rotation or activation.

## Source custody map

Inspected source at `f2128fb03c8896b7a925c5a54a17b3ded80212b6` only. Paths
below are relative to `crates/orkworksd/src` unless otherwise noted. Searches
for `BrainAnalysisStore`, `brain-analysis.json`, recommendation owner entry
points, lease/adoption and recovery show differing admission boundaries;
none individually proves global exclusivity. Future fence work must trace
new call sites and each boundary again against the implementation diff.

| Custody / source owner | Existing admission and effect | Required future proof (not claimed here) |
| --- | --- | --- |
| `taskmaster/brain_analysis.rs`: `admit_run_internal`, `trigger_manual`, `maybe_trigger_background`, `notify_workspace_selected`, `observe_workspace_git_head` | All Brain run admissions converge on registry/workspace checks, `save_run`, background usage reservation and active/in-flight records. Read-only preview generation is invalidated before durable run admission. Ordinary background guardrails also read the report. | Reservation wins atomically before any run/budget/provider admission or refuses while an existing run settles. Do not cancel active work or spend a daily allowance due to expiry. |
| `brain_analysis.rs`: `finalize_completed_brain_analysis`, `cancel`, `cancel_and_drain`, `persist_blocked_run`, `persist_failed_run_locked` | Run control and selected workspace guards precede store use. Completion calls `taskmaster/mod.rs::publish_brain_analysis_recommendations` then `record_completed_run`; recommendation busy/error becomes failed publication. Cancel/block/failure write `current_run`. `brain_analysis_store.rs::{save_run,record_completed_run}` use a global process-local mutex and replace format-1 file, ignoring directory-sync failure. | Drain active and in-flight before reserving; keep publication sequence; prove no terminal failure, no independent report writer outside gate, no filesystem waits under new shared guard. Existing report write lock/ordinary replace helper is not expiry durability. |
| `brain_analysis.rs::status`, guardrails and `http/brain_analysis_handlers.rs::{get_status,trigger,cancel,retention_preview}` | Status captures workspace under mutex then reads with `unwrap_or_default`; admission loads and checks persisted attempts; preview instead owns an anchored read and validates generation. | Distinguish unavailable/pending from empty, fence consumers before opening, revalidate responses at publication; no new route here. |
| `taskmaster/store.rs`: `open`, `list`, `list_with_hashes`, `get`, `put`, `apply_recommendation_graph_transaction`, `dismiss`, `begin_execution[_checked]`, `complete_execution`, `complete_indirect`, `complete_accepted[_checked]`, `cancel_execution`, `replace_completion_packet`, `recover_orphaned_executions`, `delete_referencing_session`, `scrub_orphans` | Shared `operation::Owner` per canonical root in process, `try_operation` fail-fast BUSY/SQL, advance epoch at release. Even open/list/get can recover journals, migrate names or validate graph. `store/retention_preview.rs` is the one strict no-recovery reader, checking idle epoch before and after exact rereads. | Separate capture from admission without making a general bypass. Every write or recovery that can add/change/drop a pin must share the future fence. Never claim this owner across an active Brain publisher. SQL claim/cutover (`store/deletion_journal.rs::BoundCleanup::{claim_sql_cleanup,claim_sql_open}`, `SqlCleanup`/`protocol::recover_sql` settlement, and the test-only `recover_removals` witness and `session_application/sql_writes/{opening,deletion}.rs`) is not legacy report authority. |
| `session_application.rs`: `refresh_workflow_recommendations_matching`, `accept_cleanup_recommendation`, `list_recommendations_with_workspace`, `get_recommendation`, `dismiss_recommendation`, `report_completion_packet`, `accept_recommendation_with_packet`, `deliver_recommendation_input`, `complete_indirect_recommendation`, `complete_recommendation_with_packet`, `record_recommendation_completion`; `http/taskmaster_handlers.rs::verify_record_view` | Workspace guard held for graph list/put/transaction and status/verification. Evaluator refresh returns silently on list error; completion may mutate graph, append history and perform rollback `put`. Delivery can straddle async PTY work. `session_application/recommendation_delivery.rs::settle_recommendation_delivery` already retries **only** Busy outside workspace lock and holds delivery protection; other consumers lack that behavior. | Prove retry/defer before terminal results and preserve delivery/evidence protection, action identity and event atomicity. Do not indiscriminately wrap all store calls in waits; distinguish retryable busy from filesystem/SQL errors. |
| `taskmaster/assessment_access.rs::{with_recommendations,reconcile_metadata,reconcile_settings,reconcile_known_workspaces}` and `taskmaster/runtime.rs::{replace_settings_with_durable_reconcile,with_workspace_settings,persistence_file_lock}` | Read path may hide retired evidence; mutating path persists redaction. Reconcile settings enumerates other metadata roots and opens/lists/puts without explicitly acquiring their workspace lease; the active root is also reconciled under the workspace guard and persistence guard. Reconciliation failure can block settings update. Thus an advisory selected-root lease plus in-process graph mutex is insufficient for cross-process/account ownership. | Route reconciliation through qualified account/lease admission for active and inactive owners (and report pending durability truthfully). Preserve immediate privacy denial, do not block revocation behind effect, retry outside state locks. This is a real unresolved cross-owner mutation path, not a reason to scan user data or enable deletion. |
| `privacy_authority.rs::{with_admission,with_current,revoke*,locally_denied}`, `privacy_authority/taskmaster_route.rs::revoke_taskmaster_for_settings_change`, `privacy_authority/catalog_revocation.rs` | Privacy gate validates current grants, owner and revocation intent; settings changes and trust/catalog revocation have separate authority; durable pending recovery denies dispatch independently of preferences. | Integrate explicit authorization handoff/revoke ordering, not inference grant as deletion consent. Preserve privacy denial before any I/O, no waits on expiry. |
| `session_application.rs::{acquire_workspace_lease,prepare_workspace_metadata_store,preflight_workspace_stores,reconcile_adopted_workspace_orphans,recover_workspace_taskmaster}`; `main.rs::run_sidecar` and workspace-retirement drop; `runtime/workspace_gc.rs::gc_stale_workspaces_once`, `runtime/retention.rs::delete_session_evidence`, `session_application.rs::forget_session` | Workspace lease binds root/lock identity; preflight/open/scrub and post-adoption recovery mutate graph, workspace switches drain prior Brain work, GC takes lease through full directory removal; ordinary retention/Forget removes session-owned evidence and the session record before final recommendation cleanup; a failed graph cleanup may leave `record_removed=true` after two attempts. GC's protection is session organization, not independent receipt custody. | Need one currentness/fence with adoption, switch, release, shutdown, GC and cleanup, complete evidence registry and qualified root/lease across process boundaries. Fence/defer before the first cleanup effect, not only at the final graph call, to avoid causing partial session removal through Busy. Receipt stays outside workspace root/GC; unrelated sessions remain available. |
| `apps/desktop/electron/taskmasterSettings.ts`, `preload.ts`; `apps/desktop/src/brainAnalysisApi.ts`, `components/{RecommendationsPanel,SettingsModal}.tsx` | Desktop routes Brain status and preview through selected workspace/sidecar authority; renderer polls and tracks selected report. This is not binding to a durable receipt revision. | Later gate generation-tagged projection, stale response suppression, explicit selection expiry outcome. No renderer work in this slice. |
| `workspace_runtime.rs::{orkworks_workspaces_root,orkworks_global_dir}`, `taskmaster/runtime.rs::taskmaster_global_dir`, desktop `backendRestoration.ts`, settings-memory recovery, `specs/session-storage.md` and `specs/release-pipeline.md` | Path-based workspace metadata and separate account Taskmaster preferences; startup restoration reopens selected workspace, not a report import protocol. Settings backup/default recovery serves preferences; SQL store's maintenance backup/downgrade policy is a separate format. No source-owned report backup/import catalog or anti-rollback marker for Brain reports was located by the source search. | Before activation prove complete enrolled account inventory, independent marker/receipt and owner/restore admission on each supported platform. Do not treat external whole-profile rollback as detectable; no supported downgrade can bypass fence. No backup handling in this slice. |

## Account receipt prerequisites — unresolved, not runtime guarantees

Use [the accepted design's limits and refusal semantics](../specs/2026-12-11-brain-report-expiry-recovery-design.md#durable-transaction-and-anti-resurrection-authority).
Keep an account-level private receipt/lineage authority outside workspace
GC, with one pending operation and a separately preserved current revision
and digest witness. Reuse filesystem owner/checked durability primitives only
after qualification. `privacy_authority.rs::{marker,decode,read}` uses a
pending UUID/clear marker and accepts missing marker plus missing document as
no grants; that is fail-closed for inference but **not** adequate for
irrevocable receipt history. A fresh empty receipt on missing state would
resurrect a report. No enrollment based on path, file absence or new root.
Need a separately reviewed marker/ledger state transition protocol for all
crash splits, native account lock, stable enrollment/copy identity, bounded
complete account registry, supported restore/downgrade and uncertain-effect
reconciliation before transaction harness work. No claim that an existing
storage path or a content-free marker alone establishes independent custody.
If independent preservation/absence evidence is unavailable, activation is
blocked; do not create placeholder receipt or write settings in preparation.

## First delivery unit: reserved-reader witness only

**Pass condition:** a synthetic macOS/Linux test exercises the actual strict
report/recommendation reader with a real legacy recommendation operation held;
it captures exact complete report and reverse pins without mutation/recovery,
rejects the same invalid custody as the strict store capture (not the separate `taskmaster/retention_preview.rs::classify` eligibility step), and releases admission on return.
A competing real `put` under the held operation gets Busy, bytes unchanged,
then succeeds after release. This is proof of one reader seam and evidence
of contention, **not** a working expiry reservation, cross-process fence or
safe way to block ordinary publication. Normal product preview must continue
refusing a busy owner and using its optimistic idle epoch.

- [x] Use TDD in `taskmaster/store/retention_preview.rs`. Add a test-only
  witness adapter that first claims the real store operation then calls the
  strict capture; initial red test must fail because current capture requires
  idle owner, after ordinary idle capture succeeds. Use a private temp workspace/lease, a nonempty typed report and existing fixture
  recommendation writer. Compare full typed report, not only count. Check currentness callback actually executes under
  held owner, competing put refuses, report and record bytes exact, original
  preview blocked while owner held; a changed put works afterwards and affects actual captured pins. Check pending
  graph journal, wrong lease or stale currentness refuse without recover/write
  or admission leak; preserve bytes and unexpected-file absence.
- [x] Extract one private strict bounded reader in existing Unix capture module
  with caller-specific final validation. Existing `capture` keeps the idle
  epoch acquisition and its exact end check in conjunction with `current`;
  the test-only adapter claims `try_operation` and calls the same private
  reader directly under RAII scope. Keep all strict schema, no-cutover,
  alias/hardlink, record graph, identity/reread, time/entry/byte limits and
  currentness checks. No second reader, no new production bypass/claim, no
  exposed confirmation/digest/report contents, no `Operation` API changes.
  Preserve non-Unix unavailable behavior including Windows negative witness.
- [x] Run focused synthetic retention capture and route tests, full repository
  verifier, diff check, doc checks and independent exact-diff review. Verify source-only
  receipt/expiry remains absent and normal preview calls the optimistic wrapper.
  Record native platform actually tested; Linux CI and Windows no-op path do
  not qualify destructive runtime or packaged storage. Update scoped design
  approval and this plan's outcome; no product activation.
- [ ] Verify hosted CI, exact head and the applicable owner-authorized
  `/code-review low` merge gate.

## Focused native source evidence

On macOS arm64, the red witness executed one test and failed at the held
reader result (`Err(())`); ordinary idle inventory capture had already passed.
After the minimal refactor, all 15 retention-preview capture, classifier,
route and worker-settlement tests passed, including reserved-reader contention
and release/refusal tests. The real competing `put` returned `Busy`, the full
typed synthetic report and pin inventory matched, both files were byte-identical
until after the operation released, and a changed pin was then persisted and
observed. Wrong lease, false currentness, already-busy owner and unsettled
journal refused without recovery or creating a report; owner re-admission
succeeded. The normal optimistic epoch-change writer test still passes. Native
Linux CI and full local verification are separate gates. Independent source
code review (low-scope, base `f2128fb03c8896b7a925c5a54a17b3ded80212b6`,
exact Rust diff SHA-256
`248e296053093658b1105a73d0fa7d7eb4fbc8aceee97f58dee943477378ca0f`)
found no actionable findings; no tests executed by reviewer. This evidence
is not by itself a completed `/code-review low` gate.

Full local `scripts/verify-repo.sh` passed with Node 22, four Cargo jobs and
four Rust test threads: 3,914 Rust unit tests passed (36 ignored) plus
integration tests, 59 OpenCode reporter tests, desktop type-check and native
ABI test, 2,077 desktop tests (five skipped), desktop build, 2,365 docs tests
and VitePress build, diff/documentation/worktree checks. Generic user-doc
drift suggestion needs no user guide change: the runtime preview/API and
user-visible behavior are unchanged. Foreign worktree warnings are not
owned by this task. No installed profile accessed for this witness.

## Review and next gates

Independent source-plan review: **Ready** for this isolated witness after
clarifying partial session-removal ordering and SQL cleanup boundaries, raw
strict capture versus eligibility classification, and red/green fixture
assertions. These are incorporated above; broader fence remains unproved.

Risk for the full proposal: dependencies 5/5 (independent account/cross-process
owners and packaged restore), blast radius 5/5 (shared writers, privacy,
adoption and consumer authority), state change 5/5 (future deletion),
reversibility Unknown (uncertain effects/rollback witness unqualified),
uncertainty 5/5 (no complete registry or restore proof). Full design score
incomplete. Reduce risk by isolating the first witness: dependencies 2/5,
blast radius 2/5 (one existing bounded reader), state change 1/5 (no runtime
state or file mutations by capture), reversibility 1/5 (local source revert),
uncertainty 2/5 (test and CI evidence needed). No new persisted format or
production reservation.

Next after witness: plan/review a real admission protocol for run and graph
writer callers, including inactive-workspace settings reconciliation and
workspace/GC lifecycle. Must prove no `Busy`-driven terminal results, lost
updates, privilege changes, stale projection or hold-and-wait under app
locks; only then design independent receipt witness/enrollment/restore and
separately reviewed synthetic durability transaction. Owner approval of the
prerequisites is not approval to implement a live destructive path or apply
expiry to any real store. Keep #2173 open.

## Follow-up

[Brain report run-admission coordination prerequisite](2026-12-11-brain-run-admission.md)
continues the accepted non-destructive work with a bounded real run admission
witness. The complete account fence and expiry activation remain gated.
