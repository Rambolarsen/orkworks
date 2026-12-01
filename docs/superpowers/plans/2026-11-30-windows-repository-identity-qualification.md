---
type: Implementation Plan
title: Windows NTFS repository identity qualification
description: Evidence-first plan for a dormant Windows repository identity adapter under ADR 0080.
tags: [orkworks, repository-identity, windows, plans]
status: draft
workflow_status: accepted-evidence-gated
---

# Windows NTFS repository identity qualification

**Goal:** Make the dormant repository identity registry eligible on a narrowly qualified Windows x64 local NTFS profile, without activating orchestration.

**Contract:** [Accepted Windows design profile](../specs/2026-11-30-windows-repository-identity-design.md), [ADR 0080](../../adr/0080-repository-identity-across-worktrees.md), [platform record](../../validation/repository-identity-platforms.md), and [#2376](https://github.com/Rambolarsen/orkworks/issues/2376). The owner accepted the profile and this evidence-first plan on 2026-11-30; native qualification still precedes dependent adapter code. The accepted v1 registry schema/digests/caps/epochs/retirement remain unchanged.

## Boundaries and deliverables

1. **Native qualification before adapter wiring.** In `crates/orkworksd/src/repository_identity/platform_tests.rs` and a bounded Windows-only test/probe module, prove exact retained-handle directory identity and normalized path behavior on the selected local NTFS volume. Cover primary/linked worktrees, clones, case/non-ASCII/long paths, junctions/symlinks, same-path replacement, relocation, and unsupported filesystem/path classes. The expected negative result is `identity_unsupported` or `identity_invalid`, never path-only identity.
2. **Lock and publication qualification.** Use the existing `store.rs` contract and Windows-only synthetic registry fixtures to prove a retained lock-file identity across two processes, bounded contention, reparse/substitution refusal, and complete-old-or-complete-new results for initial/replacement publication and process interruption. A separate disposable-VM abrupt power-loss test, or independently reviewed equivalent evidence, is mandatory for a durability claim. If unavailable or negative, stop at the unsupported Windows stub and record the precise gap; do not substitute a longer timeout or a process-kill pass.
3. **Dormant adapter only after positive evidence.** Add Windows-specific handle, lock and publication operations in `platform.rs`, bounded registry-file reads and existing lifecycle `cfg` routing in `store.rs`, with focused tests in `platform_tests.rs` and `store.rs`. Reuse the existing `OpenedDirectoryIdentity`, `RetainedRegistryLock` and `publish_registry_bytes` interfaces; keep `records.rs`, `discovery.rs` and `store.rs` wire/storage semantics unchanged unless an observed contract mismatch requires a new owner-reviewed design. No route, desktop, `AppState`, allocation, child spawn or resume wiring.
4. **Record and verify.** Update `docs/validation/repository-identity-platforms.md` and amend ADR 0080 only for a positively qualified profile. Record exact Windows build, filesystem/volume, toolchain, commit and native test/VM receipts. Keep unsupported entries explicit. Run focused Rust tests, `cargo build`, `cargo test`, `cargo fmt --check`, `bash scripts/verify-repo.sh`, docs checks, current-head Windows CI and the applicable `/code-review low` before merge. Stop if any native proof or required check fails.

The implementation should use test-driven development for each behavior change. Preserve all existing macOS/Linux fixtures and the unsupported-platform denial controls. No credential, Git remote, transcript or session data belongs in test receipts.

## Recovery and compatibility checks

- Existing v1 records remain readable without a migration; a failed publication never rewrites the prior valid target into an empty state.
- A post-move failure is unconfirmed until the target is reopened and strictly classified under the retained lock; staging files never become authority.
- A missing registry denies old bindings as unregistered; later explicit enrollment creates a new random epoch. A corrupt/ambiguous registry blocks resolution. The v1 store has no separate post-restart marker that distinguishes a deleted target from a fresh installation.
- A directory or lock-file replacement, changed canonical locator, moved object, unsupported alias or filesystem blocks enrollment and revalidation. Old IDs never reactivate after move-away/back.
- Ordinary sessions and the unsupported Windows result remain unchanged until the entire positive platform qualification is documented and reviewed.

## Proposed guest interruption batch

This proposal applies to the accepted `MoveFileExW` publication candidate.
The [native component results](../../validation/repository-identity-platforms.md)
cover handle identity and writer exit. The guest batch tests the separate
system interruption gate. Review the exact guest, disk configuration and
fixture before running it.

### Guest and control channel

- Use one owner-approved disposable Windows x64 Hyper-V guest and a dedicated,
  fixed-size scratch VHDX with fixed local NTFS as seen by the guest. Identify
  the guest by VM ID and verify the attached scratch disk and its guest volume
  identity before each case. Require a scratch-only data volume, no guest
  access to host folders or disks, no other writer, and a verified non-elevated
  fixture process. Record the guest build, host hypervisor version, virtual
  controller, and the host and guest cache and flush settings.
- Confirm a host-controlled event channel before arming the writer. A
  [PowerShell Direct session](https://learn.microsoft.com/en-us/windows-server/virtualization/hyper-v/powershell-direct)
  is the candidate. Prove that a marker reaches the host while the writer is
  still waiting. Bind each marker to a fresh run nonce, case, disk identity,
  and writer stage. Reject duplicate or out-of-order markers. Keep the host
  receipt in memory until Off. Streaming the marker must require no writes
  to the volume under test.
- After a valid marker, turn off only the revalidated guest using Hyper-V's
  abrupt power-off operation and wait for its Off state. Record the host's
  monotonic elapsed time from marker receipt to Off. Reject the attempt if
  that interval exceeds two seconds or the marker cannot be tied to the run.
  Two seconds is a proposed observation bound. It does not measure the time
  between the guest's commit and receipt on the host.
  [Hyper-V power-off behavior](https://learn.microsoft.com/en-us/powershell/module/hyper-v/stop-vm?view=windowsserver2025-ps)

### Hosted KVM preflight proposal

The hosted route would qualify the guest and control channel for #2376.
The AppX run booted Windows 11 Enterprise Evaluation x64 build 26300 under
KVM and delivered a result over COM1. It polled the container logs every
five seconds and reported after the AppX probe exited. That run establishes
hosted boot and serial output feasibility. The registry trial needs a
live, bidirectional channel and a separate witnessed data disk.
[AppX guest job](https://github.com/Rambolarsen/orkworks/actions/runs/46597548530/job/142476255454) ?
[Pinned AppX workflow](https://github.com/Rambolarsen/orkworks/blob/f2096ed525c078e806c237d373f9d0f9f298cb39/.github/workflows/windows-appx-test.yml) ?
[AppX serial sender](https://github.com/Rambolarsen/orkworks/blob/f2096ed525c078e806c237d373f9d0f9f298cb39/scripts/qualification/windows-appx-x64-vm.bat)

1. **Provision one disposable x64 guest.** Use the AppX job's
   `ubuntu-24.04` hosted label and require usable KVM. Reuse the evaluation
   ISO and SHA-256 pinned in the successful AppX workflow. Pin QEMU,
   firmware, the Windows build, Python and fixture source. Record the
   actual hosted runner image version and free workspace capacity before
   arming. Use a controller that launches and retains the actual QEMU
   child. Keep its boot disk, scratch media and sockets in job-owned
   temporary storage. Attach only those images and read-only provisioning
   media. Run Windows without networking, host folder sharing or device
   passthrough. Stop if storage, hardware acceleration or a required
   input cannot be verified.
2. **Witness the test disk.** Attach a separate, fully allocated 1 GiB
   raw image on a virtual SATA controller. Use QEMU `cache=none`.
   Require direct host file I/O and guest flush processing with the
   guest-visible writeback cache setting recorded. Record the effective
   host filesystem, disk, controller and Windows write-cache policy.
   Match the retained QEMU process's live block attachment and open
   file device and inode to the job-owned image
   with its per-case virtual serial. Guest setup must see that serial
   and its capacity on one non-boot, non-system disk. Format only a
   newly created blank image after those checks. Require a
   `DRIVE_FIXED` path bound to that partition. Use its retained volume
   root handle to verify NTFS and capture the `FileIdInfo` volume serial.
   Verify the owner-only fixture's anchor custody before running as the
   standard test user. Recheck boot and data bindings on each boot.
   Attach a new, separately identified exFAT scratch image for the
   negative control. Require the fixture's native non-NTFS refusal and
   confirm the base is absent.
   [QEMU block and cache options](https://www.qemu.org/docs/master/system/invocation.html) ?
   [Windows disk identity properties](https://learn.microsoft.com/en-us/windows-hardware/drivers/storage/msft-disk)
3. **Prove live delivery with an orderly trial.** Connect COM1 to a
   private Unix socket. Require the guest to report the current trial
   nonce and disk binding before arming the pinned writer. At both
   paused phases the guest and host validate the complete fixture
   marker, including the expected nonce, case, phase and disk binding.
   The guest must observe `ERROR_LOCK_VIOLATION` on the witnessed lock
   before forwarding the marker over the socket. The host keeps the
   validated receipt in memory. The guest relays the
   existing nonce-based release to the child only when the host
   acknowledges that exact phase and receipt. Exercise partial,
   duplicate, reordered and mismatched frames and wrong-disk bindings
   offline before dispatch. A live mismatch invalidates the trial.
   Complete one initial publication and shut the guest down cleanly.
   Observe QEMU exit, then cold-boot the revalidated boot and data
   files in a fresh instance with a new boot nonce. Use the retained
   marker to check the same directory and lock IDs, exact published
   file ID and bytes, and absent stage on read-only recovery.
   A passing receipt must include both live observations, that
   same-disk recovery, and the exFAT refusal.
   [QEMU socket character devices](https://www.qemu.org/docs/master/system/invocation.html)
4. **Review the result before any abrupt cut.** The preflight comprises
   one job of at most 45 minutes. Its controller has no abrupt-stop
   path. On mismatch or timeout, disarm and attempt guest-directed
   orderly shutdown only. Runner reclamation of an unresponsive guest
   counts as cleanup and invalidates the trial.
   After a passing preflight and separate batch approval, the controller
   would send `SIGKILL` only through the retained QEMU child's PID file
   descriptor while the writer waits for the selected phase's withheld
   acknowledgement. The controller issues no extra flush or sync after
   that marker. Confirm that the signal caused the
   exit. Measure from receipt of the full selected frame to observed
   exit using the host monotonic clock. Keep the existing two-second
   bound and trial budget.
   Cold-boot the same boot and data images without restoring guest
   memory or snapshots.
   This would test loss of guest and QEMU state on the witnessed virtual
   storage stack. The host kernel and physical storage remain powered.
   [Linux PID file descriptor signaling](https://man7.org/linux/man-pages/man2/pidfd_send_signal.2.html)

**Review checkpoint.** Dependencies 3 because the exact runner, firmware
and QEMU control need a joint preflight. Blast radius 1 because only
job-owned images and the retained process are in scope. State changes 2
for creating and formatting disposable scratch disks. Reversibility 1
because the job and its images can be discarded. Uncertainty 4 because
live lock-bound serial delivery and disk custody remain unverified.
**Disposition:** On 2026-12-01 the owner replied "keep going" to the
approval question for building this orderly KVM and COM1 preflight
runner. That decision covers implementation and offline checks.
Before dispatch, obtain owner authorization for the exact main commit,
hosted runner image version, QEMU, OVMF, swtpm and xorriso versions, and
the one-job budget. The manual workflow also verifies the pinned Windows
ISO and Python archive and checks free space and KVM access before guest
provisioning. The successful AppX job used KVM inside a container and
measured free space after removing runner tools. Direct runner-user KVM
access and the 40 GiB free-space requirement need confirmation for the
selected image. An unexpected runner image or other input drift leaves
the trial unarmed. Record it before any further decision. A failed preflight
supplies no durability receipt. Keep the Windows result at
`identity_unsupported` while the durability gate remains open.

The Windows installer uses Microsoft's no-prompt EFI image embedded in
the pinned ISO. The runner verifies both hashes and changes only the
four-byte EFI boot catalog sector pointer on the disposable copy. The
installer's first guest reset ends that instance. Provisioning continues
from the same OS disk without the installation ISO. The runner disables
hibernation and requires a guest-originated QEMU shutdown for each
preflight result. Offline verification leaves the hosted setup, KVM and
COM1 behavior for the separately authorized run.

### Writer, recovery reader, and cases

Use source-pinned writer and reader fixtures with two distinct complete,
strict v1 documents of at most 8 KiB each. Pin both SHA-256 digests and keep
the same epoch for replacement. Exercise the approved lock, private staging
and validation sequence. Flush and close the stage, call `MoveFileExW` with
`MOVEFILE_WRITE_THROUGH` and add `MOVEFILE_REPLACE_EXISTING` for replacement.
After the move, reopen the target under the same lock and verify its full
native file identity and exact bytes before emitting the success marker.
Keep the writer and its lock alive at both markers. Between the marker and
the cut, the fixture performs no further registry operations.
[Windows publication flags](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw)

| Case | Cut point | Expected canonical registry on cold boot |
| --- | --- | --- |
| First publication, established parent | Stage flushed and closed, before the move | Absent. Record any surviving stage separately. |
| First publication, established parent | Success marker received | Exact new bytes and expected file identity. |
| First use, directories created in this boot | Success marker received | Complete registry directory chain and exact new bytes and file identity. |
| Replacement, established old target | Stage flushed and closed, before the move | Exact old bytes and file identity. Record any surviving stage separately. |
| Replacement, established old target | Success marker received | Exact new bytes and expected file identity. |

Run each case on a separate scratch seed copy. Establish the old bytes and
existing directory chain in the appropriate seed through an orderly reboot.
For the first-use case, leave the registry directory chain absent in the
seed and create it only in the writer's boot. After the cut, boot the same
scratch disk with no saved VM memory or checkpoint restore. The reader
checks the canonical target and strict document before any repair, creation,
or cleanup. When the lock file is present, acquire it without creating a
replacement and verify the observed identity. Record the parent, lock,
target, and stage states separately. An unexpected lock result, corrupt
document, or ambiguous target blocks qualification. The reader never
promotes or adopts a stage.

### Local fixture controls

Run the synthetic writer and recovery reader with non-elevated x64
Windows Python 3.13 or later, permission to create directory and file symlinks, and
an owned checkout on fixed local NTFS with reviewed ancestor custody.

```powershell
python -B scripts/qualification/ntfs_registry_durability.test.py
```

The tests use a fresh temporary directory and nonce per case. The local parent
validates each newline-delimited marker received through a pipe. It checks
the 16 KiB frame bound, exact fields, run nonce and case, phase order,
witnessed volume, full directory and file IDs, and pinned document digests.
It reopens the recorded directories and verifies that the recorded lock is
still held before releasing the first marker or selecting the interruption
point. Both phases must report the same witnesses. At the selected marker
the parent terminates its own child writer and waits for exit before
reading recovery. This exercises the local pipe. Guest event delivery and
disk binding still need native observations.
These controls assume a stable scratch root and a single writer. The reader
acquires the existing lock with read access and reports identities and
SHA-256 digests for two exact synthetic v1 documents. A fresh-process control
checks the read-only lock, guards native open and mutation calls, and blocks
Python temporary-file probes. The other recovery controls check missing-lock
handling and refusal of unpinned bytes and hard-linked files. The writer
refuses an existing stage or a stage that changes file identity before the
move.

The module binds the publication calls and accepts only the pinned synthetic
bytes under its witnessed scratch base. Before any guest trial, review how the
guest runner establishes the approved scratch volume, protected directories,
and a verified host marker receipt while the writer waits. PowerShell Direct
marker delivery and cold-boot recovery still require guest trials.

### Registry ACL controls

On 2026-12-01, the owner replied "keep going" to the exact approval
question for this disposable fixture rule. This records the scope in
[PR #2544](https://github.com/Rambolarsen/orkworks/pull/2544). The production
registry's ACL admission, compatibility and storage behavior still need
separate evidence and review.

**Evidence.** The Windows image store already checks an explicit protected
owner-only DACL on the held object. A non-elevated Windows x64 `Get-Acl`
snapshot of the Python temporary-directory pattern showed that the scratch root
was owned by the process user and had a protected DACL with three entries.
The child directory and seed file had the same owner but inherited three
entries each and had unprotected DACLs. This sample describes the default
descriptor shape on the observed Windows host.
[Image store ACL verifier](https://github.com/Rambolarsen/orkworks/blob/0b0f56ed/crates/orkworksd/src/image_context/storage/windows/native.rs)

**Admission rule.** Derive the expected SID from the non-elevated process
token. Require that SID as owner, a present, non-null, protected DACL, and
exactly one explicit access-allowed entry for that SID with
`FILE_ALL_ACCESS` and no ACE flags. Stop on a descriptor or handle query
error, malformed entry, or any other owner or DACL shape. Match binary SIDs
and validate native buffer and entry bounds before use. Read the owner and
DACL with `GetSecurityInfo` on the same handle used for the operation.
Request `READ_CONTROL` where the existing access mask does not include it.
Release the native descriptor after inspection.
[GetSecurityInfo](https://learn.microsoft.com/windows/win32/api/aclapi/nf-aclapi-getsecurityinfo) ?
[NULL and empty DACLs](https://learn.microsoft.com/en-us/windows/win32/secauthz/null-dacls-and-empty-dacls)

**Scratch bootstrap.** The local test harness or approved guest runner
creates a new, uniquely named scratch base with the fixture prefix and
the explicit owner-only descriptor. It does this as the approved
standard user, as a direct child of a named trusted anchor on the test
volume. A name collision stops setup. The runner supplies the same
approved base path, volume serial, base file ID and ancestor IDs to both
processes. Each process compares them with its retained handles.
This replaces implicit `GetTempPathW` admission in the ACL controls.
The reader only opens the existing base and the writer creates registry
objects beneath it. An existing directory with an unexpected descriptor
fails admission without any ACL change.

**Scratch custody.** Before arming a guest trial, bind the trusted
anchor to the stable drive-letter root and expected volume. Review that
pathname chain through the scratch base for other ordinary principals'
ability to replace a component. Include parent `FILE_DELETE_CHILD`
access and reparse path checks. Use the same custody rule in local controls
under a trusted local anchor. For the duration of pathname operations,
the writer and reader retain ordinary directory handles without delete
sharing from the stable volume root through the registry parent. Verify each existing component before using it to reach or
create the next. Verify newly created directories before descending.
Require the owner-only DACL from the scratch base downward. For
ancestors above the base, apply the approved anchor policy. After
reboot, the reader reestablishes custody read-only and checks the expected volume
and recorded identities before following each component. Each marker
records both registry directory identities and the lock identity. The
reader validates those identities before opening the registry data. Stop if any required handle or custody check fails. Use the same
standard-user SID for writing and recovery. The test assumes one writer
and excludes interference by other processes running as the owner or by
software with filesystem override privileges.
[Windows file security and access rights](https://learn.microsoft.com/en-us/windows/win32/fileio/file-security-and-access-rights) ?
[Windows deletion and rename access](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-deletefilew)

**Fixture behavior.** Use the image store's descriptor shape
as the test oracle. Create each new scratch directory, lock, seed and
stage with an explicit descriptor at creation. The writer must check a new
lock before locking and the stage before writing. Windows applies the
supplied descriptor only at creation. Check existing objects' ACLs and
preserve them on mismatch. Check the exact opened directory chain before
creating its children. Verify the parent, lock, canonical target if
present, and stage before publication under the same lock. Close the
flushed stage writer, reopen the stage with `GENERIC_READ` and no-follow
semantics, and verify its ACL, original file ID and pinned bytes from that
handle. The verifier has read access, including `READ_CONTROL`. Close it
before the move. The retained
directory chain, verified ACLs, and one-writer assumption cover the
check-to-move interval within this fixture's threat boundary. Reopen the
published target and verify its ACL, identity and exact bytes before the
success marker. The reader checks existing objects before
locking or reading and leaves their ACLs and contents intact. A mismatch
stops the trial. A mismatch after publication leaves the result unconfirmed.
[CreateDirectoryW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createdirectoryw) ?
[CreateFileW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew) ?
[MoveFileExW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw)

**Qualification checks.** Extend the existing Windows fixture and tests in
`scripts/qualification/ntfs_registry_durability*.py`. Run the owner-only
profile through first use, replacement and fresh read-only recovery. Require
that the observed default scratch ACL shape, an inherited ACL and an
extra allow entry for a well-known non-owner SID fail closed on disposable
objects. Exercise the wrong-owner,
null-DACL, empty-DACL and malformed-entry cases with synthetic descriptors
in memory. In an owned scratch tree, attempt to rename a retained ancestor
and require a sharing violation. Replace a component before acquisition
with a symlink into another disposable directory and require refusal
before any lock, stage or marker is created. After publication, replace
the intermediate registry directory and restore its original leaf and lock
to verify that recovery still refuses the changed path. Check that a denied reader
changes no files, that failure before the move emits no success marker
and preserves the old target, and that a denial after publication is
unconfirmed. Test deny cases with the same
valid pinned registry bytes as the positive control. Record the fixture
source, OS and Python versions, admitted and refused cases, and result
classification. Omit account names and SIDs from receipts.

**Local evidence.** The standard Windows temp path on the test host had
two additional access entries with Delete on that directory. The local
runner therefore uses disposable directories inside the owned checkout.
Read-only inspection of that checkout's six-component ancestor chain found
no matching allow entries granting the inspected namespace mutation rights
to principals outside the test user and trusted Windows principals.
That observation applies to this checkout. The fixture consumes a reviewed
anchor, retains its ancestry and checks the witnessed identities. Review
the actual guest anchor separately before running the interruption batch.
The 23 local controls in `scripts/qualification/ntfs_registry_durability.test.py`
passed under non-elevated Windows x64 build 10.0.26300.0 with Python 3.14.10.

**ACL plan review.** Dependencies 2 because this uses the documented Win32
handle APIs and the existing image-store rule. Blast radius 1 and state
changes 2 because the work is limited to disposable fixture objects.
Reversibility 1 because cleanup follows handle release and a fresh fixture
can be created without a migration. Uncertainty 4 because the exact ACL
creation and reopen sequence still needs native evidence under the selected
guest stack. **Disposition:** Approved for the disposable local fixture.
Guest custody, live trial setup and cold-boot evidence remain open.

### Budget and evidence

Run two orderly controls, one first publication and one replacement, before
arming the first cut. Run two trials per interruption case, for a ceiling of
ten abrupt stops and 90 minutes total.
A passing batch requires both controls and all ten valid trials. Stop on the first
identity mismatch, unbound marker, timeout, failed control, or unexpected result.
Keep one metadata receipt per execution, up to 16 KiB each and 192 KiB total.
Record source and fixture digests, disk and volume identity, timing, operation
result, file identities,
target digest or absence, and reboot outcome. Record explicit first-use,
process-exit, guest-interruption, and storage-stack limits.

A lost, reverted, corrupt, or replaced acknowledged target rejects the
candidate on that profile. A clean batch provides evidence for the recorded
guest and virtual disk stack. Review whether the host storage behavior and
cut timing support the required durability claim under ADR 0080 before
enabling the adapter. The host remains powered throughout this batch, so
the result cannot establish host or physical-disk power-loss behavior.

**Review disposition:** Ready for review of the proposed test matrix and budget.
The controlled guest and scratch disk are still unidentified. The live
runner and exact target still need review. The only destructive
step is abrupt power-off of the named disposable guest. Seed copies isolate
each trial and preserve the evidence for a failed case.

## Plan review — 2026-11-30

| Dimension | Rating | Evidence |
| --- | --- | --- |
| Dependencies | 3 | The dormant platform adapter feeds the existing registry; #610 consumers remain separately gated. |
| Blast radius | 3 | Persistent identity metadata is shared across worktrees, but there is no route or active launch consumer in this slice. |
| State changes | 3 | Existing v1 records stay compatible; Windows enrollment adds records only after native qualification. |
| Reversibility | Unknown | A power-loss recovery proof for Windows NTFS has not yet been run. Disabling the adapter is straightforward; state recovery is unproved. |
| Uncertainty | 5 | Same-volume move durability, alias consistency and retained-lock behavior lack native qualification. |

**Disposition: Investigate.** The owner accepted the design and delivery boundaries on 2026-11-30; Windows runtime implementation remains gated on the native durability/identity evidence. The plan covers each #2376 criterion without broadening the existing registry or #610 authority. Review this plan again only if the profile, publication mechanism, recovery rule or acceptance evidence materially changes.
