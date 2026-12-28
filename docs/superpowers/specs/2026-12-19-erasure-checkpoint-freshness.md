---
type: Design Proposal
title: Detect stale erasure checkpoints after local rollback
description: Proposed local-first recovery boundary, independently held checkpoint and qualification cases for paired rollback.
tags: [orkworks, privacy, recovery, storage]
status: draft
workflow_status: proposed
---

# Detect stale erasure checkpoints after local rollback

For [#2173](https://github.com/Rambolarsen/orkworks/issues/2173). This is a
proposal for review. It adds no device requirement to the current product,
changes no signing settings and authorizes no access to customer data.

## What the tests established

The [native probes](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7863247409)
found that Windows Credential Manager with user-scoped DPAPI and a disposable
macOS file keychain could each return a rotated value after immediate writer
exit. Both also returned the earlier value after an authorized rewrite. The
macOS Data Protection Keychain probe lacked an entitlement. Its
[provisioning gate](../../agents/release-signing.md#macos-erasure-checkpoint-qualification)
is separate. These helpers never restored a device or ran as the packaged
sidecar.

Consider a workspace and checkpoint at revision 7. Forget commits revision
8. Restoring only the workspace leaves a detectable mismatch. Restoring
the local checkpoint, its keys, the ledger and the workspace together to
revision 7 produces the same local inputs as a machine that never committed
8. A signed file, an encrypted counter, a second disk partition and a clock
inside that rollback boundary all have this limitation.

**Default decision proposed for ordinary local installations:** keep
paired rollback unsupported. Preserve the [ADR 0145](../../adr/0145-session-erasure-custody.md)
checks for workspace-only replacement as a separate, still unqualified
proposal. Quarantine suspected whole-profile or device restores before
launch. If independent current evidence is unavailable, do not approve
recovery or silently initialize an empty ledger. Local software cannot
promise to notice an undisclosed full rollback. Document this limitation
in the [operator procedure](../../../privacy/erasure-recovery.md).

## Decisions before launch

The [Windows probe](https://github.com/Rambolarsen/orkworks/actions/runs/50623949562/job/156207589910)
and [macOS file-keychain control](https://github.com/Rambolarsen/orkworks/actions/runs/50623949562/job/156207589582)
rejected a known old file while the newer checkpoint remained. Both
accepted that same file after the checkpoint was rewritten too. Removing
the test key caused two fresh checks to hold even when file and checkpoint
matched. The controller retained a synthetic test key for comparison.
This exercised file replacement and authorized writes only. The macOS
Data Protection Keychain still requires [separate qualification](../../agents/release-signing.md#macos-erasure-checkpoint-qualification).

| Evidence available before ordinary access | Decision |
| --- | --- |
| Known workspace-only replacement with an independent current authority and an authenticated earlier erasure decision in the candidate | Reject the candidate. Leave a verified healthy destination untouched. A generic mismatch alone requires isolation. |
| Suspected whole-profile restore on a default installation, even with valid signatures and matching local records | Keep the affected scope isolated. Do not reconstruct a current decision from the restored keychain, SQL queue or backup. |
| Protected installation with missing launch policy, unavailable witness, lost key or uncertain enrollment | Deny ordinary access, preserve both slots and outstanding work, and permit a restricted recheck. Never enroll over existing evidence. |
| Fresh independent commitment matches the exact selected checkpoint and no transition is pending | Continue to owner, suppression and complete-set validation. Matching alone grants no permission to open or delete. |

For a protected installation, the launch policy **and** the witness must
survive outside the set being restored. Require the independently managed
launcher to deny an older binary, direct sidecar launch or alternate profile
that could bypass the check. Restoring the application and its local policy
together must not turn protection off. If the platform cannot enforce that
boundary, leave protected mode unavailable. No shipped launcher has proved it.

In an isolated qualification environment, capture a complete pre-deletion
image, complete a synthetic deletion, then restore the image including
local keys, policy and binaries while retaining the independent decision.
Require zero normal reads, cleanup calls, evaluations and exports through
two restarts. Repeat with the witness disconnected, a replacement witness
and a previous signed installer. A current clean image with the original
witness must reach validation. Keep a separate control where all evidence
rolls back together and explicitly record that detection is unsupported.

## Restore decision before touching a destination

The [complete backup drill](../../../privacy/erasure-recovery.md#check-a-complete-backup-against-a-missing-destination)
reproduced an older session and its replay when the saved workspace folder
was missing. At [354acb5a](https://github.com/Rambolarsen/orkworks/tree/354acb5a6e487379012143af9796f2fdb58e9f8c)
the [maintenance handler](../../../crates/orkworksd/src/session_store/maintenance.rs)
checks a backup seal and can then take a [lease](../../../crates/orkworksd/src/workspace_runtime.rs)
that creates the destination directory. Neither that seal nor both operator
confirmations establish whether Forget or expiry happened after capture.

The proposed sidecar decision applies before ordinary startup, background
cleanup and offline maintenance. Keep the candidate, the installed workspace
and the profile authority distinct. Evaluate each affected scope even if
the candidate itself already fails.

1. **Establish scope without opening owners.** Resolve enrollment and any
   pending operation from outside the replacement set. Check the original
   profile authority and, where required, the independent witness. Inspect
   candidate evidence with bounded read-only validation. Do this before
   destination initialization, ordinary metadata reads or a lease that
   creates a path. A missing destination is a possible recovery case.
   It supplies no evidence of first use or of an empty erasure history.
2. **Decide whether review can proceed.** Reject the entire candidate when
   authenticated evidence proves a stale decision or an erased generation,
   including replay alone. Isolate uncertain evidence in place. A healthy
   destination remains available when only the external copy fails. A
   pending operation still fences its affected owners. If the authority
   itself is uncertain, hold every profile-dependent workspace. A matching
   decision permits the separate complete-set and storage-format checks.
3. **Bind the review.** Enter the [exclusive maintenance boundary](2026-11-07-session-backup-restore-contract.md#same-version-restore-and-preservation)
   in [ADR lock order](../../adr/0145-session-erasure-custody.md#commit-and-recovery).
   Drain writers, recheck authority and capture the destination state
   without creating a missing root. If the platform cannot hold an absent
   destination this way, refuse that route. Show what would be lost.
   Bind both confirmations to this operation, exact sealed bytes,
   enrolled lineage, current erasure decision and destination identity
   or verified absence. For an absent
   destination, bind its verified parent and intended child name under
   exclusion. Do not create the child to test for absence.
4. **Recheck before replacement.** Revalidate the decision, complete set
   and destination under exclusion before any creation or replacement.
   If another process creates the missing folder, the decision changes
   or the witness disconnects, stop and require a new review.
   Preserve all existing destination data
   and unresolved evidence separately. Failure to preserve either blocks replacement.
   Bind the preservation evidence or verified absence to the maintenance
   record before publishing the restore fence. Keep both fences through
   verification of the installed owners. Interruption requires reconciliation.

The same admission rules apply to the offline inspect, backup, switch,
upgrade and recover paths where they read or change protected owners.
Finishing or discarding an interrupted format operation cannot clear an
erasure hold. Do not expose session lists, export data or run recommendation
evaluation through a recovery screen.

## Optional offline protection to investigate

For an operator who requires detection of paired rollback, evaluate one
separately administered, physically attached device per protected profile.
Call it the witness. It must authenticate the enrolled writer, maintain a
non-resettable record across power loss and answer a fresh challenge using
a device identity anchored outside the restored host. No provider, cloud
account or network connection. An ordinary removable file or export can be
copied back and is insufficient. No device is selected or qualified.

The availability cost is explicit. The witness must participate before each
protected open and maintenance decision. Protect the installed launch policy,
required witness identity and profile enrollment independently of the
restorable account. A supported launcher must reject missing policy, old
binaries, alternate profiles for the same lineage, copied enrollment,
downgrades and reset paths before any reader starts. Never infer that a
missing enrollment flag means an unprotected installation. Without an
independent enforcement point, this option stays disabled. Arbitrary OS
compromise, direct reading of files and replacing the witness together
with the host remain outside the claim.

### Minimum state and rules

- Enroll an empty namespace with a random profile handle, binding to the
  approved account, installation and witness. Existing profiles require
  the separate inventory, approval and cutover in ADR 0145. No retrospective
  decisions from surviving session rows. A new witness cannot self-enroll
  over a missing one.
- Store one current commitment and at most one pending transition per
  profile. Bind the format, enrollment generation, profile commit number
  and digest of the complete selected checkpoint. Include a random operation
  identifier and exact predecessor and successor for a pending update.
  The local authenticated snapshot covers the per-workspace decisions,
  selected job and owner evidence. Keep names, paths, session contents,
  raw session IDs, keys and per-session tokens off the witness.
- Treat handles and commitments as sensitive. Restrict access to the
  enrolled principal, retain only the current and necessary pending proof,
  and keep them out of logs and support exports. Removal or transfer
  requires independent proof of continuity or permanent exclusion of old
  inputs. Do not reset to a lower counter. Review retention, device custody,
  loss handling, the processing register and notice before deployment.
- Require fresh authenticated responses bound to the challenge, profile,
  operation and current state. Reject replayed responses, wrong identity,
  sequence exhaustion, gaps, same-number forks and unverified state.
  Never pick the highest available local number or accept an older signed
  receipt by itself.

### Update order and recovery

Use the [existing maintenance order](../../adr/0145-session-erasure-custody.md#commit-and-recovery)
and [complete-set restore fence](2026-11-07-session-backup-restore-contract.md).
Serialize authorized writers across hosts as well as local processes.
Keep the witness session exclusive through effect verification. Recheck
ownership before every effect and publication. Revoke leases and stop
publication on disconnect, suspend, session replacement or lost exclusion.
A supported design must exclude a second writer while the former could
still act. If this cannot be shown, block activation.

1. Drain all owners and compare the exact local and witness commitments.
   Validate the live set and prepare the next durable inactive slot and
   inventory. No irreversible effect yet.
2. Have the witness reserve the exact successor only if the predecessor
   still matches and there is no other pending operation. Read back the
   reservation with a fresh challenge. A lost reply requires reconciliation.
3. Advance the local checkpoint under that reservation. This preserves the
   local commit decision of ADR 0145. Verify the selected bytes and all
   corresponding evidence. With a matching local successor, finalize the
   witness using the same operation ID. Read back both before authorizing
   an owner effect. Retry identical operations idempotently.
4. Repeat this protocol for each durable intent, acknowledgment, completion,
   key rotation, restore and epoch change. Revalidate each owner against
   the exact selected inventory. A receipt must identify that operation.
   Absence alone never proves a deletion succeeded. Continue to enforce the
   workspace-specific epoch and decision checks on backups. A profile
   progress update alone must not invalidate an unrelated workspace backup.

If the owner effect ran but its acknowledgment was lost, recover only from
an independently verifiable owner receipt committed atomically with that
effect. Match the operation ID, target generation, step, preimage and actual
postimage before recording acknowledgment without repeating the effect.
If no such receipt survives, keep the operation fenced indefinitely pending
independent reconciliation. Neither a witness reservation nor a missing
file proves settlement. Never retry an uncertain effect blindly.

| Fresh witness result | Local evidence | Required action |
| --- | --- | --- |
| Stable 7 | Exact 7, unpublished 8 | Discard only proven uncommitted staging. No owner effect. |
| Pending 7 to 8 | Exact 7 | Hold. This may be a crash before local commit or a rollback after it. Never cancel from local evidence alone. |
| Pending 7 to 8 | Exact 8 with bound job and verified transition | Resume finalization of 8 only, then recheck both. |
| Stable 8 | Exact 8 | Resume the bound job under its fence or admit a verified settled workspace. |
| Stable 8 | Valid older 7, different digest at 8 or unknown newer state | Isolate the profile before any normal read, repair, evaluation, default or export. |
| Missing, locked, foreign, ambiguous or unavailable | Any | Preserve both slots, jobs and selected sets. Offer a restricted recheck. Never substitute local-only mode. |

A pending predecessor without independent proof can remain unavailable
indefinitely. An operator may recover the exact verified successor from
preserved evidence under a separately approved procedure. A manual override
or a new blank device must never authorize the old copy. The witness proves
freshness only. It cannot reconstruct lost content, keys or receipts.

## Loss of access and recovery

Keep a restricted status view available even when ordinary access is
blocked. Show the affected scope, reason, whether work is pending and the
next permitted action. Do not display names, paths, identifiers, key
material or record contents. Record the outcome privately against the
support case. Support cannot grant an exception.

| Condition | What can restore access |
| --- | --- |
| Key store locked or enrolled device temporarily unavailable | Unlock or reconnect the original authority. Start a fresh check. Discard prior confirmations. |
| Interrupted operation with an exact successor | Verify the bound inventory and owner evidence. Finish only the recorded transition. If the effect may have run, require its matching atomic receipt and postimage before acknowledging it. |
| Pending reservation with only the predecessor, or a missing receipt after possible dispatch | Preserve both slots, job and owner evidence. Keep the affected scope on hold until independently reconciled. Elapsed time cannot cancel the reservation or authorize a retry. |
| Lost key, destroyed witness or unknown enrollment | Keep dependent data inaccessible. A replacement device, support code, copied backup or reinstallation cannot establish continuity. Permanent loss of access is possible. |

Before enrollment, explain this loss risk and verify that the owner can
perform a restricted recovery drill. If the owner needs guaranteed access
after losing the sole authority, this design is unsuitable. A second
authority or remote escrow would require a separate design addressing
freshness, revocation and custody. Neither is a fallback here.

### Starting again without recovering old data

An operator could request a separately provisioned empty profile for new
work. This option is conditional on [verified empty enrollment](../../adr/0145-session-erasure-custody.md#enrollment-and-bounded-retention).
Require an explicit decision and an independently established new identity
and storage boundary. Never offer a reset of the held profile. A new name,
an empty directory or a missing profile marker is insufficient.

Exclude all held roots, aliases, backup and staging locations, previous
keys, cached projections, native resume references and automatic workspace
discovery. No old session, setting, hook registration or recommendation
may be imported. If an older launcher, direct sidecar or alternate profile
could still reach the held lineage, refuse provisioning. Do not enable
this route until those exclusions are enforceable.

A new profile neither settles an old request nor retires the original
evidence. Keep its custody, access restrictions, preservation requirements
and retention review with the original owner. A later recheck must use the
original authority and the original recovery process.

### Required recovery demonstrations

Use disposable signed installations on each supported platform and
backend. Inspect owner calls and files through two restarts.

- Given a stale backup and a missing destination, when both confirmations
  are supplied, reject the backup without creating a destination or reading
  ordinary records. Repeat with unknown evidence and require isolation.
  Restore a verified current backup as a positive control.
- Given a reviewed candidate, when a writer creates a previously absent
  destination or changes the selected backup, cancel the operation. Preserve
  the intervening data and require a fresh review.
- Given a held profile, when the original authority returns, repeat every
  check before releasing access. A different authority or an older binary
  must leave the hold intact.
- Given an independently provisioned empty profile, when a recent-workspace
  entry, alias or resume action points into held data, deny access before
  any owner call. Verify an unrelated new workspace opens and the original
  profile and outstanding requests remain unchanged.

## Qualification plan and decision gate

1. After owner approval, extend the disposable fixture with a simulated
   external witness and a separately retained enrollment rule. Snapshot
   **all** host state at 7 including credentials. Commit Forget at 8, then
   replay that snapshot. The local-only control must demonstrate the blind
   spot. The protected path must refuse both before and after a second
   restart, with no stale read, write, replay or derived output.
2. Interrupt before and after every reservation, local publication, witness
   finalization, readback and owner effect. Test every row above, stale
   challenges, two writers, lost acknowledgment, full capacity, missing
   enrollment, cloned profiles, device replacement and removal mid-use.
   Verify correct success paths as well as holds. Preserve a clean unrelated
   workspace, detect swapped jobs and never repeat an acknowledged effect.
   Lose the acknowledgment immediately after an effect. With an intact
   owner receipt require completion and exactly one effect. With a missing
   or mismatched receipt require a hold after both restarts and no retry.
3. Require separate review before device selection, hardware access or
   packaging. Demonstrate independent launch enforcement, authenticated
   exclusivity, native account boundaries, power loss, recovery after
   disconnection, backup exclusions and real reset, reinstall, transfer and
   downgrade tests on both platforms. Include the signed macOS gate. Record
   residual lockout risks and a private recovery drill before any release
   claim. Update the ADR and get explicit owner approval before integration.

Plan review for the protected mode is **Investigate**. Dependencies 5
(separate hardware and launcher), blast radius 5 (whole profile), state
changes 5 (irreversible external decisions), reversibility unknown (loss of
the only witness) and uncertainty 5 (no qualified device). The assessment
is incomplete. The next decision is limited to simulating the protocol.
A passing simulation cannot qualify a device or enable product behavior.
