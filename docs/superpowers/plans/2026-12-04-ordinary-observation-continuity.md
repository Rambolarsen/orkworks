---
type: Implementation Plan
title: Qualify ordinary JSON observation continuity
description: Restricted owner, physical file operation and adoption qualification before recommendation follow-up receipts.
tags: [orkworks, taskmaster, observations, implementation, storage]
status: draft
workflow_status: accepted
---

# Qualify ordinary JSON observation continuity

**Outcome:** qualify the owner-approved storage prerequisite for
[#2763](https://github.com/Rambolarsen/orkworks/issues/2763) without activating
receipt capture, feedback projection or SQL. The acceptance contract is
[Taskmaster](../../../specs/taskmaster.md#conditional-post-completion-follow-up-pilot-2763);
[ADR 0130](../../adr/0130-ordinary-observation-continuity.md) records why.
[Existing evidence](../../validation/completion-watermark-continuity.md)
is baseline, not qualification. Base audited: `06e16f70` (four intervening
commits since #2890, no observation-store/application diff).
Integration base `92b65564` adds independent Windows compatibility evidence
and a Windows-gated test (#2907, #2913); its publication/ACL constraints and
retained tests must remain unchanged.

## Source evidence and boundaries

- `workflow_observations/operation.rs` has a weak canonical-root owner
  with legacy operation count, SQL busy and monotonic SQL exclusion,
  not an exclusive sequence authority. `WorkflowObservationStore::open`
  performs directory creation, tolerant reads and crash-tail truncation,
  and reconstructs its own inner state. A clone shares that mutex; independent
  opens do not. `captured.rs` admits a batch before entering the inner lock.
- `session_application.rs::open_workspace_inner` preflights under workspace
  lock and releases that lock before evaluation close, then opens again under
  workspace lock before adoption. The projection lock spans the open
  procedure. The preflight cannot simply be reused as the final cache: a
  report can be accepted between those phases. Neither original SQL capture
  nor raw independent open proves a reachable ordinary app duplicate.
- `deletion::Anchor::checked_directory` checks retained root against
  `WorkspaceLease::validate_directory` and observation child identity.
  The latter compares the exact held lock inode with the entry, not the
  current canonical root path; both checks are necessary. Existing durable
  deletion unlinks by descriptor, while ordinary writes, reads and trim use
  paths. The SQL native persistence helpers show a descriptor-relative
  pattern but their origin codec, inventory and admission cannot be reused
  as ordinary ownership or relaxed to activate SQL.
- `durable_write` syncs temp contents then atomically replaces; `append_line`
  appends and syncs; `truncate_to` truncates and syncs. Counter reservation
  precedes append. The tolerant loader silently uses retained max on read
  error and max(counter, retained); malformed counter degrades writes.
  Those are recovery semantics, not continuity proof. A preflight that
  repairs a tail can invalidate the current cache, even if adoption fails.

## Deliverables and acceptance gates (test first)

### 1. Physically anchored ordinary I/O and starting proof

Own the adapter in `workflow_observations` (reuse the existing anchor and
small checked descriptor helpers; do not share a SQL writer grant). Extend
the application lease-bearing open path to retain exact root and observation
directory descriptors and the original lease; explicitly validate the current
canonical root and exact lock entry against them. Bind existing plain JSON
codec/recovery to the adapter rather than introducing another format.

Enumerate/open/inspect segment and sequence entries relative to the retained
directory; reject unsupported, linked or ill-typed operands for qualification.
Use validated single-component names, exclusive same-directory temporary files,
descriptor-relative replace and cleanup, append and truncate with checked
regular file identity, and original-directory unlink for deletion. Check
durability outcomes and keep cache publication after definitive persistence.
Ensure legitimate counter atomic replacement updates expected current counter
rather than treating its original inode as immutable. Preserve append/rewrite
bytes, order, tombstones, limits, retry, ordinary fallback and diagnostic
semantics; sync requirements and failure windows must be explicit and tested
on both target platforms. Never route a stale qualified effect through the
replacement path on error. No SQL format or marker changes.

Starting qualification requires a successful trustworthy counter and coherent
retained-state reconstruction with no ambiguous recovery, duplicate IDs or
slots (including collision with tombstone identity), skipped parse/read or
counter regression. Missing counter on existing storage, malformed counter,
recovery via maximum, unexpected observed value, overflow, uncertain
counter/segment write or physical identity loss permanently poisons feedback
under the inner synchronization; ordinary historical recovery still operates
where valid. Only an exclusively created empty store with proven initial
counter state may establish zero; no assumed empty state from missing files.

Tests: real temp directories and leases; unchanged bytes/normal repair,
append/rewrite/recovery/trim and deletion; root/child/lease change before
operation and while held; old effects cannot reach replacement; checked
counter replacement succeeds, missing/malformed/regressed/unexpected counter
and injected failures poison feedback without resetting it, including after
rename and before cache publication. Verify no new persistent format.

### 2. Single active authority, retirement and adoption

Own admissions in `workflow_observations/operation.rs` and cache/instance
binding in `WorkflowObservationStore`. Add a non-reusable in-process domain
identity and active/retiring/retired state to the existing owner; every
ordinary read/write/trim/delete/capture permit is domain-bound. A low-level
unqualified open cannot admit over an active qualified owner, including aliases
to a renamed root that resolve to a different canonical pathname. Check
candidate physical root/child identities from live retained descriptors before
registry admission, and maintain a physical-owner lookup alongside the existing
canonical-root SQL exclusion key. Neither identity key alone certifies
continuity; retained descriptors and exact lease prevent reuse while admitted.
Collect descriptor identities outside the registry mutex, then use a short
memory-only match/reservation; conflict on either held root or held
observation directory (not only the pair), or the existing path key. This
also refuses adopting a moved child under a different metadata root until
its original admissions settle. Refuse conflicting ownership rather than
creating an alternate cache. Do not weaken existing SQL exclusion. Old clones share authority,
not a new cache; delayed old admission refuses. Track outstanding admitted
operations through their definitive settlement; a retirement gate prevents
new ones before replacement. Never acquire an application guard from an
admitted file operation. No registry/state mutex held while taking inner lock,
doing physical I/O or waiting; drop inner guard before permit release.

In `session_application.rs::open_workspace_inner`, split inert observation
preflight from recovery/adoption; retain the current authority if preflight
fails. Preserve the application's existing projection serialization (the
Level-0 configuration mutation token does not serialize competing opens).
The lock order is projection -> workspace -> short observation owner-state
admission/retirement check; obtain the registry owner independently of the
owner-state mutex. Drop owner-state lock before inner/file work. Use a
nonblocking Busy return before retirement if any old admission is outstanding:
release both app guards, let admitted operations settle outside them, and
retry through a new explicit open with a fresh snapshot. Only an idle owner
can atomically retire its generation and close its admission in this path.
Then open/recover the replacement from current durable state in the existing
guarded final-refresh phase, with exclusive admission and exact workspace,
lease and domain revalidation before publication. This preserves existing
open/recovery serialization; it adds no lock-spanning drain or feedback
reader I/O under app guards. New feedback snapshot operations run outside
both app guards and release their permit before reacquiring them. No recursive
admission for composite trim. A preflight failure does not poison old owner
unless a real discontinuity was detected; a failure after retirement never
reactivates its feedback token. If ordinary adoption fails after possible
recovery effects, rebuild an unqualified compatible current cache under
exclusive admission or refuse; do not resurrect stale state. Apply the same
retirement/invalidation on workspace switch, close and SQL ownership change.
Keep detached captured evidence semantics separate from current publication.

Tests: independent open/alias (including alias to a renamed root and a moved
child under a different root) versus current domain; cloned direct and
captured ordering, unique slots/IDs, preflight failure, app same-root reopen
with before/preflight-gap/after controls, admitted captured writer versus
retirement, delayed writer versus new authority, workspace switch/close,
source-only SQL refusal (no SQL artifacts removed), unsupported-platform
feedback refusal. Assert precise old/new owner and counters and no stale
file or publication effect. Explicitly test failed final adoption and retry;
all existing detachment and deletion controls remain green.

### 3. Coherent bounded owner snapshot qualification (internal only)

Under the same inner synchronization as allocation and an original owner
permit, validate physical/current counter identity and snapshot H plus at
most 256 relevant issued slots, using checked arithmetic. No durable
receipt, renderer/API, or completion changes here. Reuse existing accepted
record cache/retention and bounds, not SQL opening or raw history fetch;
qualify a bounded traversal/work budget (including duplicate detection),
refuse/mark partial when budget prevents full coverage. Do not equate a
tombstone or failed append with an eligible accepted row. Conserve memory:
only bounded candidate identities and eligible necessary fields, no
persistent evidence copy. A continuity invalidation or lost lease defeats
both positive and zero claims. An ordinary intentional gap, trim or retention
cap can leave partial coverage with valid continuity; deletion/privacy
changes invalidate affected future receipts. Recheck owner identity and
revision after guard transition without holding the permit across it.

Tests: synthetic windows H-W=0/1/255/256/>256, u64 boundaries/regression,
valid gaps, cap/trim, deletion, duplicate ID across slots and duplicate slot,
coherent concurrent allocation and snapshot with barriers, identity
replacement between capture and publication. No zero assertion for partial,
open or unavailable window; compare eligible canonical family only in later
reviewed projection. Preserve original retention and completion tests.

### 4. Qualification and release boundary

Record exact source SHA, platform/architecture, fixture matrix, command,
exit and disposition in the canonical validation concept. Run focused
`workflow_observations::` and application/SQL refusal/detached controls,
complete Rust validation and `bash scripts/verify-repo.sh`; obtain required
current-diff review and hosted checks. Run Linux and macOS fixtures, not
Windows claims inferred from compilation. A failed or absent arm remains
unqualified. No tests against live workspace records. A later independently
reviewed capture/publication step must test first successful completion,
metadata failure and retry, before implementation of receipts/projection.
The separate owner expiry decision is still required. Keep the pilot inactive
and #2763 open.

## Plan review — 2026-12-04

Checked inline against the owner comment, current source, spec and prior
qualification evidence (reviewing-plans). Scope: no SQL activation, receipt
implementation, new read or inference. Simplicity: one owner, one cache,
existing JSON codec; nonwaiting Busy vs lock-spanning drainage. Coverage:
each mandatory storage matrix arm maps to tasks 1–3; cross-platform evidence,
regression and guard/currentness checks map to task 4. Acceptance remains
conditional on executed evidence.

Blind-spot checkpoint: preflight can repair a tail, lease validation alone
does not verify canonical root, SQL strict reader is not inert legacy access,
and a cached snapshot bound does not bound scanning all segments. The plan
requires inert preflight, anchored effects and full currentness, preserves SQL
refusal and requires an explicit bounded traversal before qualification.
Post-retirement failure cannot restore a prior feedback token. Unverified
native rename/sync and retirement interleavings are test gates, not
assumed behavior.

| Dimension | Rating | Evidence / mitigation |
| --- | --- | --- |
| Dependencies | 3 | Existing store, app projection/lease, captured writer and SQL admission; no new release dependency. |
| Blast radius | 4 | Shared observation paths and adoption; preserve independent runtime/deletion/SQL fences. |
| State changes | 3 | Same on-disk format and retention; additional memory authority and anchored persistence. |
| Reversibility | 3 | Source rollback has no schema migration, but I/O failure may require original recovery; never restore a poisoned receipt. |
| Uncertainty | 4 | Native persistence and app interleavings unqualified until fixtures pass. |

Total 17/25. Review disposition: **Ready for storage implementation and
qualification**, not activation. Material review corrections incorporated:
preflight cannot use the existing mutating open, independent unqualified
opens must also be fenced (including aliases whose canonical pathname changed),
fail-after-retirement cannot resume the old cache,
and duplicate/overflow traversal must be bounded. Investigation of
`main.rs::AppState` and `ConfigurationCaptureOwner::begin_mutation` also
confirmed that the existing projection fence serializes harness publication;
retain it through existing final refresh instead of introducing an unproved
cross-guard adoption reservation. The nonblocking retirement gate needs no
drain under it, and the feedback reader remains outside app guards. No new design approval
is needed within the already approved scope; receipt expiry and separate
projection/capture review remain gates.
