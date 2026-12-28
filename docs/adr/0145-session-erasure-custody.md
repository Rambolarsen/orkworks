---
type: Architecture Decision
title: Keep session erasure evidence outside recoverable workspaces
description: Proposed local custody, crash recovery, key rotation and retirement rules for whole-session Forget.
tags: [orkworks, architecture, privacy, recovery, storage]
status: draft
---

# Keep session erasure evidence outside recoverable workspaces

- Status: proposed
- Deciders: repository owner, decision pending
- Date: 2026-12-15
- Tracking: [#2173](https://github.com/Rambolarsen/orkworks/issues/2173)

## Context

The [JSON recovery drill](../../privacy/erasure-recovery.md) showed that
restoring observations alone could regenerate a recommendation. Restoring
the session and its files could bring it back intact. An internally consistent
backup can still predate a deletion.

The [whole-session design](../superpowers/specs/2026-12-15-session-erasure-recovery-design.md)
and [synthetic model](https://github.com/Rambolarsen/orkworks/pull/3505)
require an independent current checkpoint and an independent record of
exactly what the operator selected. The model assumes both survive a crash.
This proposal describes how to test those assumptions. No platform has
qualified. Existing Forget, expiry settings and restore behavior stay unchanged.

## Decision

Propose a local, per-account and per-installation-profile authority owned by
the sidecar. Initially support one maintenance operation per profile and
same-version recovery into the same enrolled workspace. No network service.
Keep [ordinary session storage](0103-sqlite-session-storage.md) authoritative
for session contents and lifecycle. Its deletion jobs and format markers
remain necessary. The new authority can veto access, never grant it.

### What survives replacement

| Component | Contents and boundary |
| --- | --- |
| External checkpoint | One protected OS entry per profile. Bind account, profile, format, key generation, increasing commit number, selected slot and digest of its authenticated bytes. Keep it outside both slots and every supported replacement set. |
| Ledger | Two alternating encrypted snapshots in a dedicated private application support directory, outside the workspace, Electron user data and ordinary settings. Each holds the profile identity and per-workspace lineage, admission epoch, erasure sequence, decision history digest and active suppression records. |
| Maintenance record | While pending, bind a random operation ID, phase, exact target, expected prior and next owner states, ordered progress and protection decision to the selected snapshot. For restore include both the sealed candidate and preserved destination digests. Keep any larger encrypted inventory separately under the same custody, addressed by its authenticated digest. |
| Workspace and backup | Carry authenticated owner bindings and the lineage-specific epoch, erasure sequence and decision digest in the complete manifest. Never carry the keys, authoritative ledger, pending job or a reusable authorization. |

A profile commit number orders **all** maintenance updates. A workspace
checkpoint changes for a committed erasure or epoch transition in that
lineage. Progress writes and unrelated workspace activity must not invalidate
its clean backups. Use a fresh random decision ID in the history digest so
two decisions with the same sequence and target cannot be substituted.
Bind owner records to authenticated content, type, lineage, epoch and exact
creation identity. Include every source in shared derivatives. Reject missing
bindings, orphan payloads, duplicates and ambiguous reused IDs before reads,
evaluation, late writes or restore. Never bless loose bytes during import.

A completed suppression record needs only the matching key version and keyed
tokens for the session ID and exact creation identity within that lineage.
Use separate purposes for those tokens. An ID match requires proof of a
distinct generation before reuse. Keep paths, labels, raw identifiers,
requester details, content and timestamps out of completed records. Resolve
necessary private owner locators only inside the protected pending inventory.
Expose counts, phase and reason codes through restricted status. Exclude
tokens, keys, inventories and digests from logs, telemetry and support exports.

### Key custody and limits of local protection

Use an OS-protected random wrapping key per profile. Wrap a separate
snapshot key and independently random secrets for each lineage and epoch.
Derive separate owner authentication and matching keys from each epoch
secret. At retirement, generate a fresh profile wrapping key and rewrap
only the surviving secrets. Rotate the snapshot key and reseal the surviving
state. Verify the new checkpoint before retiring the old protected key,
wrapped copies and old slots. The surviving keys must neither derive the old
secret nor unwrap a saved envelope. This is a test of supported key access,
with no guarantee of forensic removal or revocation of exported secrets.
Require a reviewed authenticated encryption format with unique nonces, strict
bounded decoding and purpose-separated authenticated headers. Bind the
account, profile, key version and commit to the protected envelope. Refuse
aliasing, symlinks, junctions, unexpected ownership, shared access and
unsupported volumes. Use verified directory handles throughout publication.

| Platform candidate | Required qualification |
| --- | --- |
| macOS | Use the [data protection keychain](https://developer.apple.com/documentation/security/ksecusedataprotectionkeychain) with non-synchronizing [device-only, unlocked access](https://developer.apple.com/documentation/security/ksecattraccessiblewhenunlockedthisdeviceonly). Verify the actual signed sidecar identity, entitlements, lock, upgrade and reinstall behavior. |
| Windows | Evaluate a separate local Credential Manager entry for the checkpoint and [current-user DPAPI](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata) for wrapping the profile secret. Exclude machine-wide scope. Test roaming profiles, credential restore, account changes and the packaged process boundary. Reject configurations without proven local isolation. |

These are candidates for protecting secrets. Neither successful decryption nor
a valid signature establishes freshness. Require evidence that supported
backup, reset, import, uninstall, downgrade and fallback paths cannot replace,
remove or bypass the current checkpoint. A signed old checkpoint plus its old
ledger can look consistent. An out-of-band device rollback replacing **all**
authority or a compromised OS account remains outside the guarantee. Isolate
such recoveries for independent operator review. If a supported path can do
this, keep enrollment disabled on that platform.

Rotate wrapping keys by staging a new protected version, reopening and
verifying the successor, committing its key reference through the checkpoint,
then retiring the previous wrapper after recovery checks. Preserve matching
keys while their tokens remain eligible. Rotation after suspected key exposure
requires isolation and fresh independent verification of every owner. A
rewrap cannot repair compromised bindings. Never regenerate missing keys or
fall back to plaintext.

### Commit and recovery

1. Enter the existing [quiescent maintenance boundary](../superpowers/specs/2026-11-07-session-backup-restore-contract.md).
   Under an exclusive cross-process admission gate, reject new leases,
   invalidate outstanding publications and drain work before taking the profile
   writer lock, then workspace leases in stable lineage order, then owner
   locks in registered order. Never wait for a callback requiring a held
   lock. All processes must observe exclusion. Recheck the checkpoint,
   target generation, eligibility, authorization and complete inventory.
2. Reserve space through settlement. Write and flush the private inventory,
   then the inactive slot, including its predecessor digest. Persist directory
   changes, reopen and authenticate the exact bytes. No owner effect yet.
   An unpublished preparation can be discarded only with positive proof
   the protected checkpoint still selects the predecessor and no effect ran.
3. Advance the protected checkpoint under exclusive ownership after verifying
   the predecessor. This commits the decision. Require an atomic durable
   update and fresh readback before any owner effect. An ambiguous result
   blocks use until resolved. Never infer success from slot order, time or
   the largest counter. No automatic fallback to the older slot.
4. For each owner, first commit intent with the exact allowed preimage and
   postimage. After durable settlement, commit its acknowledgment using the
   same slot protocol. An exact preimage may have been restored after the
   effect. Require independent proof of non-execution for this exact intent
   before retrying. Recheck authorization, protections and owner state under
   exclusion. Consume the proof durably before dispatch. A crash after
   consumption can require indefinite isolation even if no effect ran.
   Never recreate the proof from restored files. A proven postimage with
   matching owner evidence permits acknowledgment without replay. Hold any
   third state or changed protection. Preserve unrelated and mixed records.
   A transactional owner must commit a receipt in the same transaction as
   the effect, binding operation, generation, step and both state digests.
   Retain it through durable acknowledgment. A loose-file owner without
   atomic proof must hold if interrupted after removal and before recording
   proof. Require a qualified settlement protocol for each such owner before
   production. Never synthesize a receipt from the remaining files.
5. Verify absence across every owner, refresh and reopen in isolation, then
   publish completion. Revoke old leases and cached outputs. Retire obsolete
   pending inventory and inactive sensitive copies under a tracked cleanup
   obligation. Report residual cleanup separately until verified. A restart
   must resolve this obligation before reusing its storage or keys.

Before **any** ordinary opener or recovery worker proceeds, validate the OS
entry, selected slot, key version and required inventories. Reconcile pending
work before normal use. A missing or inconsistent profile authority blocks
the profile. A valid pending operation fences its affected workspace and
serializes further maintenance. A locked key store permits a later recheck.
Other uncertainty preserves evidence and shows a recovery hold.

For restore, verify every included lineage and the entire candidate against
current decisions before replacement. Reject the whole set on mismatch.
Show that older unrelated changes in the set may also become unavailable
before confirming Forget. Bind the selected set and preserved destination
to the independent maintenance record before the existing restore fence
permits effects. Recheck both and the expected destination transition at
installation and before releasing either fence.
A crash between fence updates keeps ordinary use blocked. Never substitute
another valid backup, open a preserved copy normally or rewrite a sealed set.

### Enrollment and bounded retention

- **Enrollment.** Never treat absence of local evidence as proof of first use.
  Require explicit enrollment of a verified empty, isolated namespace with
  a fresh profile identity. An existing or ambiguous profile with lost keys
  stays isolated. Never reuse its identity or silently import data.
- **Existing data.** Inventory offline and preview counts, protections,
  unreadable classes, unavailable backups and the cost of losing old restore
  points. Require a separate migration decision. A legacy row is insufficient
  evidence that a session was never forgotten. Require independent provenance
  and erasure reconciliation for every admitted owner. Otherwise keep the
  lineage outside enrollment. No inferred historical receipts.
- **Cutover.** Preserve the original under restricted custody. Prepare and
  verify the new bindings in isolation. Install a durable migration fence
  before replacement. Bind old and new manifests and the intended format
  marker to the checkpoint. Before commitment, only a verified unchanged
  source can resume. After commitment, finish the exact cutover or hold.
  Never automatically open pre-enrollment files, old binaries or stale JSON.
- **Retention.** Keep per-session tokens only while the corresponding input
  could still be accepted. No age-based purge. Propose a review at each
  backup retirement and at least quarterly. Before enrollment require approved
  limits for elapsed retention, record count, bytes and recovery space.
  Bind one conservative retirement deadline to the epoch when it starts.
  Never reset it on restore, rewrap or subsequent Forget. Require a qualified
  clock and scheduling margin. Clock uncertainty or a missed deadline stops
  growth and requires review before ordinary use.
  Reserve capacity for the next decision, recovery and retirement before
  admitting writes. If exhaustion approaches, stop growth and surface the
  deadline. Never silently evict records or report an unperformed Forget.
- **Retirement.** To bound history, freeze the lineage, verify every surviving
  owner, then rebind survivors under a fresh epoch and matching keys through
  the same fenced cutover. Before commitment stage and verify a clean
  replacement backup and obtain explicit confirmation of lost restore points.
  Invalidate every older bundle, loose input, staged copy and delayed
  capability. Recheck the replacement set. Prove old inputs are rejected
  across restart, import, reset and downgrade before retiring old tokens and
  keys. Retain the current epoch and commitment. If this cannot finish within
  approved limits, block activation. A later failure requires an operator hold
  and retention review, never an automatic extension or unsafe purge.

## Amendment

### 2026-12-28 — Access after loss of checkpoint evidence

The owner approved the local-first recovery trade-off for qualification.
An ordinary installation may lose access to old data when its only trusted
authority is lost. Starting unrelated work is conditional on independently
verified isolation. Keep independent-device protection optional and gated.
This records the scope of the decision. The physical storage design, ADR
acceptance, implementation and release approval remain open.

The [restore decision](../superpowers/specs/2026-12-19-erasure-checkpoint-freshness.md#restore-decision-before-touching-a-destination)
applies even when the destination has disappeared.

Keep the default local. The protected OS entry has to survive every
supported workspace replacement. It cannot distinguish two histories if
someone rolls back that entry and all host files together. Exclude that
case from the default guarantee. Isolate suspected whole-host restores.
An operator who needs that guarantee would need the separately qualified
[offline witness and independent launcher](../superpowers/specs/2026-12-19-erasure-checkpoint-freshness.md#optional-offline-protection-to-investigate).
Do not require hardware for ordinary installations or offer the protected
mode until its dependencies have been demonstrated.

The [synthetic interruption results](../../privacy/erasure-recovery.md#simulate-a-full-host-restore)
explain the availability cost. Before a reservation, the unchanged original
can remain usable. After reservation, the same local bytes can conceal a
committed deletion. A timeout, successful authentication or administrator
confirmation cannot resolve that ambiguity.

Keep recovery of the original data separate from [starting new work](../superpowers/specs/2026-12-19-erasure-checkpoint-freshness.md#starting-again-without-recovering-old-data).
Only independently verified empty enrollment could provide that option.
If isolation cannot be established, leave it unavailable. Retain the hold
on the original profile. No reset, transfer or new recovery service is
authorized by this proposal.

## Consequences

A workspace tombstone alone can roll back with its files. An external counter
alone misses loose observations. The combined approach adds sensitive local
state, slower maintenance, key-loss risk and possible loss of restore points.
A remote witness could address a broader rollback threat but would introduce
a separate service and processing decision. It is outside this proposal.

The [qualification plan](../superpowers/plans/2026-12-15-session-erasure-custody.md)
must establish feasible custody, failure handling and limits. Update the
processing register, notice, support procedure and release evidence before
any new processing. This proposal authorizes no runtime implementation,
migration, key creation, backup rotation or deletion.
