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

Run the synthetic writer and recovery reader on non-elevated x64 Windows
Python with a fixed NTFS temporary directory and permission to create
directory and file symlinks.

```powershell
python -B scripts/qualification/ntfs_registry_durability.test.py
```

The tests use a fresh temporary directory and nonce per case. The local parent
receives each marker through a pipe and checks its nonce, phase, and ordering.
It confirms that the paused writer still holds the registry lock. For an
after-move case, the parent releases the first marker and checks that both
markers describe the same file identities. At the selected marker the parent
terminates its own child writer and waits for exit before reading recovery.
These controls assume a stable scratch root and a single writer. The reader
acquires the existing lock with read access and reports identities and
SHA-256 digests for two exact synthetic v1 documents. A fresh-process control checks the read-only lock and guards
against temporary-file probes. The other recovery controls check missing-lock
handling and refusal of unpinned bytes and hard-linked files. The writer
refuses an existing stage or a stage that changes file identity before the
move.

The module binds the publication calls and accepts only the pinned synthetic
bytes under its temporary directory. Before any guest trial, review how the
guest runner establishes the approved scratch volume, protected directories,
and a verified host marker receipt while the writer waits. PowerShell Direct
marker delivery and cold-boot recovery still require guest trials.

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
