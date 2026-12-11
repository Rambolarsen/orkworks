---
type: Design Proposal
title: Explicit Brain report expiry and recovery
description: Proposed one-shot report expiry transaction, custody fencing, durable recovery and restore admission for the qualified macOS and Linux preview boundary.
tags: [orkworks, privacy, retention, taskmaster, storage, recovery]
status: draft
workflow_status: accepted-prerequisite-only
---

# Explicit Brain report expiry and recovery

Tracking: [#2173](https://github.com/Rambolarsen/orkworks/issues/2173).
This is a design for review, not authorization to erase data. The
[accepted policy](../../../specs/gdpr-readiness.md#scoped-owner-approved-retention-direction--2026-12-10)
and [accepted preview contract](2026-12-10-report-diagnostic-retention-preview-design.md)
permit a read-only preview of obsolete independent reports. They do not
approve the transaction, persistent receipt or restore procedure below.
The first target is the same source-qualified macOS/Linux local JSON owner;
mutation and packaged operation still require native qualification.

## Why preview is not commit authority

Source inspected at `cdb6de7501d52eff3a4fcbe1060bf32b1ac4b0dc`, without
opening installed data. ADR 0133's [read-only Brain analysis](../../adr/0133-simplified-read-only-brain-analysis.md)
uses the following distinct custody boundaries.

| Source seam | Consequence for expiry |
| --- | --- |
| `taskmaster/brain_analysis_store.rs`: `BrainAnalysisFile`, `save_run`, `record_completed_run`, `STORE_WRITE_LOCK` | One format-1 file contains the run and ordered snapshot array, limited to 50 snapshots and 8 MiB. The mutex serializes writers in this process, not recommendation mutations or workspace replacement. `write_json_atomic` syncs the temporary file but ignores Unix directory-sync failures. Neither this helper nor a default-on-absence load establishes durable erasure. |
| `taskmaster/brain_analysis.rs`: `RunRegistry`, `retention_preview_generation`, run admission, publish closure | The generation invalidates a read, not a write. Admission increments it before saving a run and reserves background usage; final publication writes recommendations before recording the report; cancellation and failure also persist runs. The active and in-flight registries both matter. Taking recommendation ownership during a run could turn an otherwise valid publication into a terminal failure. |
| `taskmaster/store/operation.rs`: `Owner`, `try_operation`, `wait_until_available`; `store/retention_preview.rs` | The legacy JSON owner has a busy/SQL flag and epoch. Preview reads an anchored complete inventory, rereads exact content and checks the epoch; regular operations can recover journals, update records or cut over authority. An optimistic final check alone cannot close the check/replace gap. |
| `taskmaster/retention_preview.rs`: `Selected`, `classify` | Lease, instance, identity, strict schema, completion order, both directions of recommendation links and the comparison baseline already define eligibility. Reuse those rules, not an age-only filter or a UI inbox. |
| `runtime/workspace_gc.rs`, `workspace_runtime.rs`, `privacy_authority` | Workspace metadata roots may be garbage-collected; origin/path and native identity prove current ownership, not backup continuity. A receipt inside a replaceable report/workspace directory cannot prevent bringing expired reports back from a copy. Privacy authority remains independent. |

The existing 50-entry count eviction remains a separate historical behavior;
it already can leave dangling references. This proposal does not change that
policy, label those disappearances as expiry, or claim all retention paths
protect evidence. Verify that the new path never attributes count eviction to
its receipt, or adds a second count eviction. A broader cap-policy change
requires a separate decision.

## Decision: explicit batch, not automatic expiry

After future approval and qualification, offer a one-shot **Expire these N
obsolete reports** action for an unchanged explicit preview, with the exact
count, threshold and selected workspace shown. All or none of that preview's
candidates are selected. The preview's 0–999 day transient input stays
unsaved; off/empty/unavailable does not offer expiry. No recurring timer,
background sweep, saved preference, arbitrary path/ID input, or bulk
cross-workspace operation. No backups of removed report content are created.
Only the report array changes; every surviving snapshot (including order and
all fields), current run and unrelated file remains semantically identical.
Keep latest/previous, nearest earlier scored baseline, current-run reference,
all forward and reverse evidence pins and any other accepted custody pin.
An unresolved run, unclassified record, unknown owner, cutover, journal or
ambiguous protection makes the operation unavailable. Historical known dangling
references remain distinguishable from expired reports.

Alternatives rejected: deleting the full file (destroys current/related data),
using age alone (loses evidence), accepting renderer-provided IDs (changes
scope without source proof), reusing the session Delete journal (different
owner and authority), and an unattended retry that repeats the original
selection after a crash (pins and owner may have changed). A single bounded
transaction rather than per-report deletion avoids partial batches.

### Confirm only the exact preview

A sidecar-held, single-use confirmation capability is a random opaque ID
bound to the authenticated desktop session, selected workspace instance,
leased root identity, exact report digest and complete custody inventory
fingerprint, run generation and recommendation epoch, threshold, captured UTC
cutoff, and ordered candidate IDs. Hold at most one outstanding capability per account,
expire after five minutes of monotonic time, invalidate on a newer preview,
workspace change, restart or cancellation. Project only the preview counts,
bounded locally needed report identifiers and neutral status, never the
internal fingerprints, authority paths, report prose or receipt. Confirmation
is a distinct deliberate action, not a consequence of opening Settings or a
preview response. Use an existing authenticated local boundary; no new remote
capability or sidecar route can accept unauthenticated expiry.

On confirm consume the capability even on refusal. Recompute the entire
selection under exclusive custody with a fresh validated UTC clock (reject
clock rollback or changed cutoff eligibility); require the same candidate set,
ordered content and authority observations. A new pin, report, epoch,
privilege/owner change, expired capability, cleared consent or unclassified
reference means **preview stale; nothing expired**, never an opportunistic
subset or newly eligible report. The user must preview and confirm afresh.
A post-effect uncertain state has different wording; it is not stale or a
safe retry. No durable intent is created until all checks pass.

## Custody before effect

Introduce a narrow report-expiry admission at the existing workspace owner,
not a general file editing service. Ensure no Brain run is active or in flight
for either the path or metadata root and atomically fence new run admission
before any background budget reservation, provider launch or `save_run`.
Also fence all recommendation/evidence mutations, journal recovery, privacy
redaction, workspace release/GC, cutover and supported restore/import for the
same custody. Claim the account receipt owner, this workspace admission,
its existing lease, the recommendation owner and existing report write lane
as one nonblocking reservation; on any failure release the partial reservation
without doing I/O. Revalidate selected instance, canonical/leased native
identity, file type, no aliases/hard links and exact strict inventory while
holding custody. Use the anchored handles; qualify handle-relative staging,
replacement and directory sync on local filesystems, not check-then-follow
path replacement. Normal mutators must participate, including status/load
fallbacks, open/recovery, all graph changes and cancellation/finalization.
The preview reader currently rejects a busy owner: split its strict capture
from admission so the reserved owner can use the same bounded reader without
recursive claim or unqualified reads.

The reservation is a fence, not a long-held shared state mutex. Acquire or
try/reserve in one documented order, with no blocking filesystem work or
notification wait under workspace, registry, privacy, session or PTY locks.
Fail busy before admission or defer/retry outside those locks; no newly failed
Brain run, consumed daily usage, discarded recommendation action, or fabricated
terminal recommendation as a side effect of expiry. Do not start while a
publication is settling. Define the authorization linearization explicitly: after the durable prepared
intent and stage verification, recheck owner, confirmation lifetime and all
revocation/cancellation/switch flags. Under shared admission, atomically hand
off the consumed confirmation to effect-authorized state, then durably record
`effect-started` before replacement. Every earlier revoke, cancellation or
workspace change wins and invalidates even a consumed confirmation; retire the
prepared intent only with proof of no effect. A later request cannot undo
that handoff. A required privacy revoke keeps its immediate admission denial
even during expiry; if the handoff has happened, preserve the denial and
report any pending durable custody update truthfully. Do not make privacy revocation contingent on expiry
success. Prove the actual call-site ordering and shared owner/lease across
processes and workspace switches before enabling this fence; current owner
operations alone do not meet this contract. If that proof fails, leave expiry
unavailable rather than lock around ordinary calls and cause `Busy` failures.

Keep the preview's 50/8 MiB report, 1 MiB per recommendation, 32 MiB aggregate,
1,024 entries and five-second read-work limits including rereads. No partial
inventory on timeout. Staging, authority writes and recovery need separately
bounded work and exact native settlement qualification: one account-wide
transaction/worker, no queue, no detaching an uncertain worker on client loss,
no promise of hard filesystem cancellation. Ordinary readers must not report
an empty or successful state while effect or recovery is uncertain; distinguish
unavailability and keep other independent features available.

## Durable transaction and anti-resurrection authority

Use an independent, private, versioned account-local receipt authority, outside
workspace roots, report copies and workspace GC. Account-wide exact canonical
snapshot UUIDs serve as non-content tombstones, even when a supported restore
changes a workspace path; never delete from another workspace on a match. This requires proving the
selected IDs are not already present or pinned in another independently
admitted store. Maintain a complete enrolled account owner/lineage registry
for supported reads, writes, re-adoption and imports. Verify uniqueness under
account receipt admission against a bounded, current complete registry and
strict inventories (or an equivalently qualified serialized owner index).
A pre-existing copy, incomplete/unregistered active custody, ambiguous
lineage, or exhausted budget refuses expiry before intent; no global scan
of arbitrary files or silent blocking of a known unrelated store. Account
admission must fence creation/import of conflicting IDs during the proof and
commit, without terminal failures in independent writers. Proposed additional
account proof ceilings are 128 registered report owners, 1,024 inspected
entries, 64 MiB cumulatively read and five seconds; these are refusal bounds,
not capacity claims. If completeness and bounds cannot both be proved, leave
expiry unavailable.

Bind a pending operation additionally to the enrolled account lineage, exact
workspace and report directory identity, original report identity and old/new
byte digests. The staged replacement has its own recorded native identity;
a successful atomic replace necessarily changes the target file identity. Require
an independently preserved current account authority for supported restores,
not an identity derived solely from the restored path or a copied origin file.
A qualified account owner, private access mode, lease/lock, lineage enrollment
and loss detection must be designed and verified before this store is enabled.
Require an independently preserved enrollment and current-revision/digest
witness; a revision in the ledger alone cannot detect its own rollback.
Qualify marker/ledger transitions, crash splits and their recovery before
first expiry. A missing, rolled-back relative to the witness, malformed,
unknown-version or conflicting authority is unavailable, not a fresh empty
ledger. Do not reuse the privacy grant store's empty-denial recovery for
irrevocable receipts. First-use enrollment needs independent proof of new
custody; neither absent records nor a newly adopted root suffices. Explicit
first-use enrollment cannot repair missing authority for an existing enrolled
store; see restore boundary below. If the current account authority is suspect,
its affected IDs cannot be scoped: block report use/publication and related
pin creation account-wide until validated, not independent session/PTY work.

Proposed bounded schema: one pending operation for the OS account; at most
4,096 committed opaque snapshot IDs (including the pending reservation) and
1 MiB total authority bytes. Store version, random account lineage, monotonically
increasing revision, opaque operation ID, phase, bounded selected IDs and
old/new exact-byte digests, with opaque owner binding needed for recovery. Keep
only the committed ID set and minimal bounded last-operation outcome after
finalization; no summaries, report text, raw paths, full old/new report copies,
recommendation payloads or persistent preview tokens. At capacity refuse before
intent; no dropping IDs, truncating ledger or weakening the protection. These
limits and retained identifiers are proposed new personal-data custody, not an
approved retention period. No automatic compaction: before any pruning, account
reset or ledger retirement, approve a separate evidence-backed policy proving
no supported source can republish those IDs. This is an intentional availability
trade-off; no destructive feature if its custody cost is unacceptable.

Use independently qualified same-directory atomic replace for authority state
and report, file data sync and **checked** directory durability for both. A
success return from the current best-effort helper is insufficient. Under the
reservation, build the next exact bytes by removing only confirmed entries;
validate strict schema, protected set, equivalence of all surviving content
and no count eviction. After durable `prepared` intent, stage only the new
bytes in its reserved
private owner-controlled same-directory name (no preimage), exclusively create,
sync and verify it, and record its identity before effect. A crash before stage
creation is distinguishable from an unowned artifact; a partial stage is
cleanable only with qualified ownership, not name-pattern matching. Clean
only the operation-owned stage and check cleanup durability. Unknown artifacts
fail closed. Stage/intent names must not collide with or be recovered by the
recommendation graph writer; authority-store staging also needs explicit
crash classification and must never overwrite the last valid authority by
falling back to an earlier copy. No raw paths or content in logs.

| Durable phase | Authorized transition / crash disposition |
| --- | --- |
| None | Confirmation and full custody validation only. If cancelled/refused here, no effect. Record and sync an atomic `prepared` intent containing old/next digest, exact IDs, owner binding and reserved unique stage name before creating the report stage. |
| `prepared` | No report replacement is ever permitted in this phase. With the original identity/digest and qualified current authority, recovery may discard its owned stage, retire intent as no effect and require fresh confirmation; never proceed to deletion from recovery. Any inconsistency is unavailable. |
| `effect-started` | Persist and sync this fence with the verified staged file identity **before** invoking replacement. While pending, no ordinary report use, writes, restore, or new pins to the impacted custody. If durability of this transition is uncertain, do not invoke replacement. After durable transition, perform exactly one anchored atomic replacement and checked durability/readback. No repeat of the destructive call from a restart. Cancellation now means wait for outcome, not promise of rollback. |
| `effect-started`, exact next digest | Verify directory/owner, published stage identity, exact authorized new digest/IDs absent, staging disposition and required native durability (including checked file/directory sync on recovery). Finalize receipt by atomically adding the reserved IDs and clearing pending, sync and verify. This only records an already-observed effect, never removes more reports. A reader opens only after durable receipt and no expired IDs. |
| `effect-started`, exact old digest or any other/missing/untrusted observation | **Uncertain; block report availability and publication for this custody.** Old bytes are not proof that replacement never happened (a crash or restore could have reverted it). Do not abort the fence, restore a backup or retry deletion automatically, even if the same IDs are still old. Require separately reviewed owner-controlled reconciliation with fresh complete custody and durable authority proof. If new protection now conflicts, preserve it and stay unavailable. |
| Committed | Report must not contain a committed ID. An exact durable receipt and verified live target allow success to be projected. Duplicate confirmation/status retries return only the matching authenticated session/workspace/operation outcome if still retained and verifiable against current live bytes, otherwise unknown/already consumed; never start another deletion. Later ordinary writes preserve the fence; a missing receipt or conflicting target is unavailable. |

If a write or sync fails, inspect only under the same custody. Before effect,
report no expiry only with proof of no replacement and settled intent; after
effect-started, report pending/uncertain unless the new target and durable
receipt are both verified. Never treat HTTP timeout, process loss, absent
stage, successful rename alone, or best-effort directory sync as success.
A crash after final authority write but before its sync is resolved from the
qualified current authority and report, not from a backup. On restart resolve
pending state **before** any ordinary consumer can open or default the impacted
report store; no resurrection by stale cached UI or writer. Failure of recovery
remains visible, with a non-destructive recheck/status action, not a second
expiry button. If the native execution cannot distinguish uncertain durability
from committed state, the operation remains unavailable.

## Backup, import and user-visible truth

Unlike the report file, the current receipt authority must not roll back in any
supported restore. A restore/import/rehydration admission must validate account
lineage and authority revision, pending state, complete report and evidence
inventory against the live pending reservation and committed ID set. Apply both sets at
all report-consumer and pin-builder admissions account-wide, so moving or
re-adopting a workspace cannot bypass a pending fence. Reject any restored
report or new restored pin for a reserved or committed ID, conflicting owner, unknown authority or
incomplete inventory; do not silently filter, overwrite, restore an older
receipt, publish a pin to an erased report or repair a conflict via deletion.
Ordinary reads (including report status and guardrails) and writes (including
run completion) must apply the same fence, including re-adoption or a change of
workspace path. Invalidate affected report and selection caches at pending/effect entry and on
settlement. Bind projections and expiry outcomes to workspace instance and
monotonic report/authority generation; revalidate at publication and reject
late responses predating the fence or from another workspace. A subsequent
refresh cannot restore a stale cached report. If a selected snapshot expired,
show that explicit outcome and let the user choose latest, not silently
replace their selected report. An already
missing historical ID without a matching receipt is not proof of expiry.

No source-owned report backup/restore catalog or independently preserved
receipt authority is established by the current preview. Qualify actual
packaged backup/default/reset/import behavior and any rollback/downgrade path
before permitting the first expiry. A supported downgrade must not bypass the
fence; if impossible, explicitly block supported downgrade for an enrolled
profile and do not claim older binaries honor it. No external OS backup
rotation is approved here. As with
[provider authority](../../../specs/gdpr-provider-controls.md), an entire
out-of-band profile rollback that replaces both data and all current authority
cannot be reliably detected using only the rolled-back data. It is outside the
supported restore path and requires explicit operator re-review before running
OrkWorks; if no preserved current authority is available, do not claim safe
restore or reinitialize the ledger. Publish the limitation and guide the
operator to preserve authority separately; no guarantee of forensic erasure,
external copies, malicious OS-account-level changes or other accounts. If a
supported restore cannot preserve an independent authority or an ordinary
startup can unknowingly fall back to older state, activation stays blocked.

UI outcome distinguishes confirmed expired count for this live store,
no effect/stale, temporarily busy, unavailable, and pending/uncertain recovery.
Do not claim disk bytes reclaimed or backup cleanup. Expiry success means the
approved exact reports absent with durable local receipt, not forensic erasure.
No receipt for failed or merely previewed candidates. Routine diagnostics,
legacy assessment files, replay, SQL/cutover, Windows (including the
[native negative witness](2026-12-11-windows-brain-retention-preview-design.md)),
provider data, usage budget, session records, attachments, prompts and settings
remain out of scope and unchanged. Never open real user stores to qualify.

## Independent design review

A fresh-context source review found gaps in stage ownership and inode
transition, authorization linearization, duplicate-copy custody, independent
receipt rollback witness, confirmation scope and late UI projections. The
proposal incorporates these corrections; the review is a design check, not a
native durability, implementation or release qualification. Account witness
publication, cross-process admission and uncertain-effect reconciliation are
explicit unresolved prerequisites, not runtime guarantees.

## Qualification and approval gates

1. Owner review this scope, one-shot confirmation, bounded independent receipt
   and conservative recovery/restore refusal. Decide whether retaining exact
   minimal identifiers and blocking at capacity is acceptable. Approval permits
   preparation of non-destructive source seams and synthetic tests only.
2. Map every publisher, reader, recommendation recovery/mutator, privacy
   action, lease release/GC, reset/import and cutover call site; demonstrate
   fenced admission and nonblocking behavior on both source platforms, including
   run admission, cancel/finalize, privacy revoke, evidence pin, competing
   process/workspace, late status/expiry responses and client timeout. No product expiry route in this slice.
   Bound authority enrollment, identity/lock and supported restore/downgrade
   protocol in a written implementation plan with the canonical contracts.
3. After separate review, implement a disabled-by-default, synthetic-only
   transaction/recovery harness. Fault-inject before/after each durable write,
   rename, readback, file/directory sync, receipt update and stage cleanup;
   repeat after restart with exact old, exact next, missing, corrupt, replaced
   root, alias and unknown authority. Assert only exact approved deletion,
   preserved pinned/current/unrelated content and no replay, false success,
   budget spend, terminal publication failure or partial effect attribution.
   Exercise restored preimage and recommendation pins, pre-existing conflicting
   copies, incomplete/capped account inventory, ledger loss/capacity,
   old receipt revision, independent witness/ledger crash splits, move/re-adoption, account isolation and unsupported
   downgrade. Restore with intact independent authority must refuse resurrection;
   whole-profile rollback stays explicitly unsupported. Recovery tests must
   use real writer/recovery seams in synthetic directories, not only a model.
4. Qualify anchored replacement, checked durability, unsettled I/O and
   process-crash behavior on native macOS/Linux local filesystems with synthetic
   stores, then supported packaged upgrade/restart/restore/rollback and truthful
   UI. Record matrix evidence and unresolved failures; do not enable Windows,
   diagnostic expiry or SQL by analogy. No successful source fixture implies
   packaged qualification or power-loss protection beyond the measured claim.
5. Present exact activation scope, reconciliation procedure for uncertain
   effect, receipt retention/backup responsibility, compatibility and evidence
   for **separate owner approval**. Until then no destructive desktop/API action,
   real data deletion, schedule, settings mutation, migration or backup rotation.

Decision requested: accept this conservative transaction and receipt boundary
for the next non-destructive prerequisite slice, or retain preview-only until
another recovery/backup design is agreed. No actual expiry is approved here.

## Scoped owner acceptance — 2026-12-11

The owner responded “Lets keep going” to the request to approve this design
so non-destructive custody prerequisite work could begin. Only prerequisite
source mapping and isolated synthetic safeguards are authorized. No deletion,
receipt/enrollment persistence, activation, settings, backup rotation, or
unsupported-platform expansion is approved. Actual expiry remains under the
separate qualification and activation gates above. Track the
[custody prerequisite plan](../plans/2026-12-11-brain-expiry-custody.md).
