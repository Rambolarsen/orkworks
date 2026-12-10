---
type: Design
title: Defer plain accepted-input directory sync outside shared locks
description: Accepted narrow Unix-only separation of the post-rename directory sync for metadata-only input bookkeeping, retaining delivery and publication authority.
tags: [orkworks, terminal, performance, concurrency, durability]
status: stable
---

# Defer plain accepted-input directory sync outside shared locks

Follow-up to [#1222](https://github.com/Rambolarsen/orkworks/issues/1222),
[ADR 0075](../../adr/0075-responsive-pty-input-delivery.md) and
[ADR 0102](../../adr/0102-terminal-projection-input-fence.md). **Accepted design; source implementation and synthetic proof delivered, live qualification pending.**
On 2026-12-10 the owner replied “keep going” to the concrete design at
`97f2bcc4` and the disclosed visible-before-sync
tradeoff ([acceptance receipt](https://github.com/Rambolarsen/orkworks/issues/1222#issuecomment-7594312252)).
The existing contracts remain authoritative except for the narrowly accepted
exception recorded in the ADR amendments. The [source implementation evidence](../../validation/terminal-input-bookkeeping-timing.md#plain-input-directory-sync-implementation--2026-12-10) records the deterministic and comparative proof; full verification/review and live qualification are separate.

## Outcome and evidence

After session A has fully delivered a plain submitted line and its unchanged
metadata transaction has published the new last-input field, a slow parent
directory sync should not hold the global projection, workspace, label-epoch,
sessions or per-record writer lock. Session B must reach and settle its own
input before A's parent sync is released. Session A's existing per-runtime
input owner must not settle or admit a later input to that same runtime
generation until its sync finishes; replacement retains its own gate.

The [synthetic phase study](../../validation/terminal-input-bookkeeping-timing.md#durable-write-phase-breakdown--2026-12-10)
measured a 4624 μs median bookkeeping hold for ordinary submitted lines,
including 1646 μs median staging and 2648 μs median parent-directory sync.
The earlier isolated real-PTY workload observed no slow (≥50 ms) warm
input wait; cold projection snapshot reached about 120 ms. These data
support testing the specific sync boundary, not a promise of meaningful
live improvement or authorization to optimize other transactions.

## Alternatives

- Keep existing ordering. No risk or additional complexity; the slow
  filesystem operation remains inside all shared guards. This is the
  default if the proposed boundary cannot be proved or measured useful.
- Pre-stage a complete input record outside the fence and revalidate it
  with exact bytes, workspace/store/runtime and label/summary ownership.
  This is more complex: the real accepted-input effect must still run once,
  fallback must handle stale bytes and same-path reopen, and speculative
  staging creates sensitive temporary bytes in potentially retired storage.
  It targets the smaller measured stage. Do not implement this approach.
- **Accepted choice:** retain the original fenced input mutation, file staging,
  file sync and atomic replacement. Defer only parent-directory sync for the
  narrow plain-last-input publication with no attention/summary/topic
  authority effects. Reuse the prior output-recency split as a precedent,
  not its best-effort error handling or pathname-based deferred sync.

## Exact accepted boundary

The first supported profile is an adopted, leased Unix workspace with
ordinary JSON metadata and one existing accepted-input owner. Windows,
non-Unix, unleased or unqualified directories and all other callers retain
the existing path. No new model, runtime, metadata schema, retention,
capability, user-facing setting or automatic retry.

1. Preserve the writer's accepted/rejected outcome, original runtime
   identity, captured sensitivity, input/commit generation and queue/owner
   slots. Only the already-accepted, non-sensitive, completed, non-reset
   line path in `terminal_runtime` can request the deferred-sync variant.
   Before publication, keep the existing projection gate and all original
   ownership/authority checks, line parsing, status effects, label epoch and
   per-record writer serialization. Any actual attention mutation remains
   on the synchronous path. For the first slice, do not opt in if a prompt
   reset was prepared, a summary position was captured, the live session
   was not already Working at pre-effect validation with the exact existing
   process-owned committed-status predicate, or label seeding/refinement
   would occur. Reuse the existing decision rather than reimplementing its
   predicate or inferring no transition from the post-effect status. Evaluate
   these constraints on current authoritative data; if uncertain, take the
   ordinary path. The original title/summary/attention/reset/sensitive
   behavior must not depend on the optimization.
2. In `SessionApplication::record_user_input_topic` and the typed metadata
   transaction, make the same one revisioned mutation against the latest
   session record in the existing write lane. The eligible mutation changes
   only `last_user_input` and `metadataRevision`, with `WriteScope::NONE`,
   no mirror, notification or queued label work and no attention/summary
   owner change. Keep the exact existing 100-character input truncation
   and all in-memory accepted-input/capacity/idle-baseline effects.
   `WriteScope::NONE` alone is insufficient eligibility: a seeded label or other caller can also use it. Preserve exact metadata
   normalization, refusal/error, serialization, staging and file sync.
3. For eligible publication, obtain an owned Unix sessions-directory
   descriptor under the original current-workspace and writer guards.
   Verify the captured metadata root against its exact workspace lease
   using the existing descriptor validation and fixed `sessions` child;
   require a non-symlink ordinary directory. Use the exact validated
   descriptor for exclusive staging entry creation, same-directory replacement
   and deferred sync; do not split descriptor validation from a pathname
   replacement that could reach another directory. Preserve the existing
   stage permissions/umask, unique-name cleanup, file sync and record format.
   Revalidate current directory/lease ownership before replacement. Do not
   follow a redirection, reopen a pathname after guard release, or pin a
   strong lease for the deferred duration. Reuse existing anchored primitives;
   if the profile cannot be established before an optimized write attempt,
   retain the ordinary synchronous path. Errors after staging starts must
   follow the existing pre-publication failure result and owned cleanup,
   not start a second write. Never perform both writes.
4. Keep the atomic rename as the sole visible publication cutoff; do not
   change file-sync-before-rename or advance the revision twice. Return a
   private, one-shot owned-directory sync receipt only after successful
   replacement on this eligible plain path. The receipt has no session
   mutation capability, no fresh store/path lookup and no strong lease. The
   enclosing blocking input-owner job releases every shared guard (including
   the label epoch and writer lane) before invoking `sync_all` on the owned
   directory. It consumes the receipt on the same job while the per-runtime
   input gate/slot is still held. No detached background sync or additional
   completion waiter. Every successful receipt must be consumed once; it
   cannot be dropped in an ordinary success or error branch. An unconsumed
   receipt is a bug, not a success outcome. No new writes or
   mirrors occur after shared guards are released.
5. **Accepted visibility exception:** readers and cooperating writers (including
   automatic title restoration or Peon reading the published last input)
   may now observe the revision after rename but before its parent sync
   returns. A same-session title/reset/deletion or workspace switch may
   proceed during that interval; none can be overwritten, recreated or
   modified by the descriptor-only sync completion. This is visible
   publication, not confirmed durability. Existing `atomic_write` already
   defines rename as the visibility cutoff; this proposal expands the
   interval visible to lock-taking readers. The input owner still awaits
   the sync. If sync fails, treat the already-delivered input as delivered
   and the publication as visible with uncertain durability (no rollback,
   no retry or claim of a failed PTY delivery). The existing plain topic
   call returns no label/summary effect even on success; do not add an
   effect or suppress one for ineligible paths. Log a fixed diagnostic
   without input bytes. Pre-rename errors use the unchanged error/absence
   behavior. No receipt or sync for a missing or rejected write.

## Concise implementation and qualification plan (gated)

- [x] Owner accepted the precise deferred visibility/durability exception
  and first-slice profile above. ADR 0075/0102 record the scoped exception;
  other mutation contracts remain unchanged.
- [x] TDD a deterministic real accepted-input owner regression using the
  existing `atomic_write` fault/pause fixture: block A's exact directory
  sync after visible publication; B's real synthetic writer receives and
  settles while A remains blocked. A's second input does not reach the
  writer until the first settles. No claim based on elapsed sleeps;
  explicitly coordinate stages and assert exact revisions, payload-free
  timing diagnostics, no auth/attention/summary/label/queue changes, and
  no duplicate sends. Use an external bounded test watchdog for red.
- [x] Deliver the minimal typed publication/owned-directory sync receipt
  in `metadata/session_transactions.rs` and `metadata/atomic_write.rs`
  (or the existing anchored directory primitive), with the narrow topic
  decision in `session_application.rs` and receipt consumption in
  `runtime/terminal_runtime.rs`. Keep the existing general transactions
  and synchronous caller contract intact; no new public mutation primitive
  or change to `session_runtime` ownership. Prove exact same-directory
  descriptor and old-root identity before replacement; if the available
  helpers cannot safely provide that binding, stop and review rather than
  falling back to a deferred pathname.
- [x] Deterministic controls for: stable plain write versus label seeding,
  captured summary, attention transition, sensitive input, reset, nonlocal
  or unsupported store, missing/retired runtime and rejected writer ACK;
  competing record/epoch writes preserve current ordering at publication;
  ineligible fallback must execute exactly once, and no failure retry may
  recreate the published record;
  title restore/reset, deletion, same-path reopen, workspace replacement
  and directory rename/replacement while sync is blocked; post-rename
  failure leaves visible bytes and correct owner/ACK, pre-rename failures
  leave revision/record unchanged. Never touch the replacement root with
  an old receipt. Ensure no shared lock is held on entry to sync and no
  strong lease is retained. Confirm normal Windows/other callers and
  attention/summary ownership clocks stay byte-compatible.
- [ ] Repeat the 80-sample classification across comparable baseline and
  candidate runs; report actual lock hold and total delivery/settlement
  tradeoff, including exact fallback frequency. Do not merge if the
  candidate does not improve observed unrelated-input progression with
  preserved controls. Verify full repo/CI and mandatory current-code
  review. No rollout or live-sidecar restart; live testing remains
  owner-controlled and the cold projection work stays independent.

## Review disposition

Dependencies 3 (existing accepted-input owner, metadata transaction and
anchored storage interface); blast radius 3 (shared fence, but opt-in only
for plain writes); state changes 2 (same bytes/revision, new post-rename
visibility interval); reversibility 1 (code revert and owner-controlled
restart, no data conversion); uncertainty 3 (descriptor binding and
benefit need concrete TDD/prototype). Total 12/25, judgment not an approval
threshold. **Accepted design; synthetic source qualification obtained:**
The scope and visibility exception are owner-approved; the source candidate passed the directed descriptor and owner tests.
The fresh-context reviewer could not start because its Codex host executable was absent; no independent
local review verdict is claimed. The source-based pass identified exact
parent binding, the post-rename visibility window and same-owner
settlement as the material risks and explicitly gates them above. Hosted artifact review of the design did not substitute for the runtime tests. Live activation or performance qualification is not established. Keep #1222 open.
