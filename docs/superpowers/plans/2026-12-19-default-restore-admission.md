---
type: Implementation Plan
title: Check local restores before opening session data
description: Proposed default restore decisions, boundaries for automatic expiry and Forget, and tests for keeping uncertain copies isolated.
tags: [orkworks, privacy, storage, recovery]
status: draft
workflow_status: proposed
---

# Check local restores before opening session data

For [#2173](https://github.com/Rambolarsen/orkworks/issues/2173). The owner
[confirmed the direction](../../../privacy/erasure-recovery.md#default-installation-decision)
after [the JSON drill](https://github.com/Rambolarsen/orkworks/pull/3690).
Keep existing preferences, seven-day archive and thirty-day archived deletion
defaults. Reject proven stale restores and quarantine uncertain copies.
Today isolation is an operator responsibility. This proposal changes no live
behavior and does not approve enrollment or a storage change.

## Which data stays available?

Treat an isolated candidate and the installed workspace as separate objects.
A rejected backup must never disable a healthy destination. If the suspect
files are already in the live workspace, block that workspace before access.
If the scope of a missing or corrupt profile authority cannot be established,
hold every dependent workspace. Leave unrelated profiles alone.

| Evidence from trusted owners | Decision | User action |
| --- | --- | --- |
| Authenticated matching lineage with an older erasure sequence, retired epoch, or an exact erased generation in any owner | Reject the complete candidate, even if only replay or a recommendation refers to that generation | Choose a newer complete copy. No selective import or override. |
| Uncertain provenance, missing owner, identity conflict, invalid binding, fork, unfamiliar newer decision, unavailable authority or pending operation | Keep isolated. Report the reason without exposing content | Reconnect the original authority or supply independently verified evidence, then run a fresh check. |
| Same authorized account, installation, version, lineage, epoch, sequence and decision digest, complete verified owners and no suppressed references | Continue to the separate [complete-set checks](../specs/2026-11-07-session-backup-restore-contract.md) | Review the destination and recovery point before any replacement. |

For a candidate that passes, never display a general “safe to restore” result.
First establish the authority and scope needed to prove a rejection. An
untrusted sequence field by itself is inconclusive. A proven rejection
takes precedence over other candidate defects. A pending maintenance fence
always wins over opening or installing anything. Use the workspace decision,
not the profile commit number, when comparing two backups. A clean backup
for B remains eligible for validation after a deletion in A.

Quarantine means withholding access in place. Do not move, delete, repair,
mount as live, evaluate or upload the suspect files. Do not create a
content-bearing support copy. Show only a bounded reason and the available
actions in the affected account. A recheck starts from scratch. Dismissing
the message grants no access. Never interpret an error as empty history.

## Make the decision before the first side effect

Source baseline [c3f59927](https://github.com/Rambolarsen/orkworks/tree/c3f59927).
Use one sidecar policy with separate side-effect-free evidence collection
and decision logic. Only a trusted caller can supply the operation purpose.
Caller paths, cached results and renderer flags cannot authorize access.

1. **Startup and background work.** Discover independent enrollment and
   maintenance state before spawning the workspace garbage collector in
   `main.rs`. The collector can run without an open workspace. Require the
   same admission for each scan, background cleanup and independent reader.
   A held root cannot be treated as abandoned. Include alternate launches,
   CLI and direct desktop readers in the inventory before activation.
2. **Normal open.** Resolve identity without modifying storage. Check the
   independent guard before `SessionApplication::open_workspace_inner`
   reserves owners or acquires a workspace lease. Even
   `WorkspaceLease::acquire` can create a directory. Keep the guard through
   identity revalidation, metadata preparation, migrations, recommendation
   cleanup and publication. Cover reused leases and same-path reopen.
   Validate live owners against their current bindings before allowing
   ordinary initialization. Coordinate with the separate format guard in
   [#3678](https://github.com/Rambolarsen/orkworks/pull/3678). Neither
   approval substitutes for the other.
3. **While open.** Bind access to the current lineage, generation and
   admission lifetime. Revalidate under exclusion at read, write and
   publication, including direct replay by ID, recommendation refresh,
   subscriptions, late callbacks, caches and exports. On revocation, drain
   outstanding work, invalidate projections and withhold stale responses.
   A startup pass cannot protect a later loose-file substitution.
4. **Proposed restore.** Inspect a sealed candidate through bounded inert
   readers outside live roots. Never invoke normal open to validate it.
   Reject aliases to the destination and unsupported links. Bind review to
   the exact candidate, destination, purpose and independent decision.
   After confirmation, quiesce owners, preserve the destination separately
   and repeat all checks under exclusive ownership. Any change cancels
   admission. No persisted check result is a reusable permission.

## Make both deletion paths produce the same evidence

Use [ADR 0145](../../adr/0145-session-erasure-custody.md#commit-and-recovery)
for custody, lock order, space reservation, key lifecycle and retirement.
Integrate above the first destructive action in both `forget_session` and
`runtime/retention.rs`. The shared `delete_session_evidence` already
removes observations before deleting metadata. Recording only successful
returns would miss partial erasures.

- Select one exact target and preserve the trigger. Archiving, a preview,
  disabling a timer or marking a favorite is never an erasure. Automatic
  expiry must repeat the archive-age, applied settings, favorite, worktree,
  reservation, runtime and finalization checks after draining readers.
  Forget keeps its own authorization and protection rules. Never acquire a
  profile writer while holding existing session locks. Release, acquire in
  ADR order and recheck the original identity under the new exclusion.
- Reserve capacity through proof, acknowledgment and recovery. Commit and
  read back the exact suppression decision before any owner removal.
  Failure before proven commitment leaves data intact. Unknown commitment
  holds access. After commitment, every old backup for that lineage is
  ineligible even while cleanup is pending. Never forget a second generation
  on retry. A changed protection stops further effects and requires review.
- Require an inventory covering metadata, organization, events, replay,
  attachments, observations, recommendations, mixed references and staging.
  Verify each participating owner and preserve unrelated records. Include
  recoverable sets in the restore veto. Do not delete independent reports,
  user exports or external backups. Report pending cleanup separately from
  verified completion.
- Narrow the ADR preimage retry rule for rollback. After an effect could
  have run, seeing the old bytes again cannot prove it never ran.
  Require independent proof of non-execution before repeating it, or an
  exact transactional receipt and matching postimage to acknowledge it.
  Otherwise hold, including when a loose file is simply absent. Resolve
  this amendment in the ADR before implementation.

## Interruption, upgrades and recovery

Before replacement, durably publish the restore fence and exact effect
inventory outside the replacement set. Every supported startup must discover
it before access. Follow the complete-set contract for owner ordering,
including marker publication last for format 2. On interruption preserve
both sets and the fence. Reconstruct committed facts under exclusion, never
the old authorization. Require fresh confirmation for a new attempt. Only
verified complete installation and durable settlement permit a new normal
open. Never automatically roll back to a preserved copy or resume a session.

Keep current installations unchanged during qualification. Do not infer
enrollment from surviving rows or treat missing local flags as a new
installation. Existing history needs reviewed provenance, a read-only
impact preview including lost restore points, explicit cutover approval
and a preserved source. No silent enrollment on upgrade. A known legacy
backup without independent evidence remains isolated. An enrolled profile
cannot downgrade to a reader that ignores the fence.

The [paired rollback experiment](../specs/2026-12-19-erasure-checkpoint-freshness.md)
bounds the claim. Restoring every local checkpoint along with the files
can look identical to a machine that never erased anything. Keep suspected
whole-profile restores isolated. No hardware or service is assumed. If a
supported restore route can replace the independent evidence, keep that
route disabled. Loss of the only authority can mean permanent loss of access.

## Implementation sequence and acceptance

1. **Next proposed slice, synthetic only.** Extend the disposable fixtures in
   `scripts/erasure_persistence_test.py` and the existing erasure model with
   a table for installed versus candidate scope, expiry versus Forget,
   authority availability and decision outcome. Count actual owner calls
   using test doubles. Require zero normal reads, mutations, evaluations or
   publications on hold or rejection, including two restarts. A rejected
   external candidate leaves a healthy destination readable and unchanged.
   Verify a clean unrelated backup still passes to complete-set validation.
   Run both suites and `scripts/erasure_witness_test.py` with the existing
   privacy workflow. No Rust hooks or persistent profile data in this slice.
2. **Before runtime changes.** Review the ADR amendment, physical platform
   custody, capacity and retention limits, owner coverage, lock order and
   recovery UI independently. Require explicit owner approval, an accepted
   ADR, processing register and notice review, and platform qualification
   under the [custody plan](2026-12-15-session-erasure-custody.md). Resolve
   any unsupported loose-file settlement first.
3. **After approval, exercise real boundaries in isolation.** Instrument
   startup, GC, same-workspace reopen and delayed publications. Race a
   favorite change, disabled timer, expiry, Forget and destination swap
   against confirmation. Interrupt each durable step before and after the
   effect. Require safe refusal or verified single settlement. Run the
   [JSON drill](../../../privacy/erasure-recovery.md#reproduce-the-json-workspace-drill)
   for both triggers with an independent inspection of preserved bytes.
   Prove no target content reaches readers even when all four files return.
   Repeat on each supported backend, macOS and Windows, packaged fresh
   installs and upgrades before any activation decision.

## Plan review

**Investigate.** The first slice can isolate decision behavior without a new
store. It cannot establish production exclusion or durability. Dependencies
5 (all owners and startup), blast radius 5 (profile lockout), state changes
5 (irreversible deletion), reversibility unknown (lost authority) and
uncertainty 5 (platform continuity and loose-file receipts). Assessment
incomplete. The two critical checks are isolation before startup cleanup
and refusal to retry an ambiguous preimage. A passing simulation leaves
both platform and release gates in place.
