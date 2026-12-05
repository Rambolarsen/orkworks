---
type: Qualification Plan
title: Offline installer derivative and provisioning controller
description: Proposed byte-preserving media derivation, bounded Windows Setup phase evidence, private custody and implementation checks for issue 2570.
tags: [orkworks, claude, qualification, windows, provisioning]
status: draft
workflow_status: offline-substitute-implementation
---

# Offline installer derivative and provisioning controller

**Goal:** Prepare the private Windows Server 2022 evaluation base without
changing signed installer files or granting a guest additional channels.
This is a design and offline implementation handoff for
[#2570](https://github.com/Rambolarsen/orkworks/issues/2570), not a guest run
packet. Follow the [trial plan](2026-12-01-claude-structured-review-windows-trial.md)
and the [adopted paused configurations](2026-12-04-claude-three-profile-paused-inventory.md#authorized-observation-and-independent-review--2026-12-04).
The owner replied “keep going” on 2026-12-05 to the recommendation following
[#2965](https://github.com/Rambolarsen/orkworks/pull/2965) to adopt those shapes
for offline preparation and prepare this controller. Actual installer-first,
disk-first and qualification runtime behavior remains unmeasured. This
adoption does not approve the new design below or any execution.

## Installer derivative: proposed narrow transformation

Use the exact 5,044,094,976-byte evaluation ISO, SHA-256
`3e4fa6d8507b554856fc9ca6079cc402df11a8b79344871669f0251535255325`, and image
index 1 (ServerStandardEval, Server Core, en-US x64, source build
`10.0.20348.587`). Derive a private copy of the ISO that uses the original,
Microsoft-supplied no-prompt EFI image. Do not disable or change Secure Boot,
replace signed loaders, change firmware keys, modify WIM files, or change
any Windows payload. The goal is unattended media selection, not a change
to any signature-verification policy.

A re-authored ISO using vendor tooling would require separate UDF and boot
layout validation. Prefer a **catalog-only reference change** if the exact
source layout admits it: use pinned PyCdlib 1.22.0 (wheel SHA-256
`bfa0b3631345a14b2741fe088398b6b8dc2838442ea607fd07d027dcc67b9e94`) to inspect
the original UDF extents and El Torito catalog. The [UEFI media specification](https://uefi.org/specs/UEFI/2.11/13_Protocols_Media_Access.html)
describes the EFI catalog entry; its [EDK II layout](https://github.com/tianocore/edk2/blob/master/MdePkg/Include/IndustryStandard/ElTorito.h)
and the pinned parser establish the load-RBA field. Require a single bootable
EFI section entry, original FAT boot image matching `efisys.bin`, and an
existing single contiguous, sector-aligned in-bounds extent for
`efi/microsoft/boot/efisys_noprompt.bin`, 1,474,560 bytes, SHA-256
`e7eb523c4468ffd2853723b1646ac41f655716b0906b1d665d35b315bf223e96`.
Require equivalent image geometry, the expected EFI platform and unchanged
load-size and other catalog fields. Independently identify the exact entry
in the raw catalog, not by a guessed offset or a search across the whole ISO.

Copy only after full source size/digest verification and capacity admission.
On an exclusively created derivative, change only the load-RBA field in that
one EFI entry to reference the existing verified no-prompt extent. Preserve
all other bytes, including the original EFI image, the legacy boot entry,
file tree, and signed files. Stream-compare the whole source and derivative:
same length, differences confined to the one four-byte catalog field, parsed
catalog validation and exact new target resolution. Reopen both views and
verify the EFI image and named member identities. If the catalog itself is
exposed as a named file, record the same catalog-field exception; no other
named member may overlap the changed bytes. Hash the derivative and prove
the source stayed unchanged. Refuse ambiguous, fragmented, unaligned or
unexpected layout; do not fall back to a re-authoring or boot-manager change.

**Offline investigation:** The prior scratch profile retains the extracted
`efisys.bin`, catalog boot image and `efisys_noprompt.bin`. The first two
measured identical SHA-256
`3c9eda1afa10b8c6d9bb061a3a1fa16e4c633a2d1d2382dc9a6e5d248d66b61f`; the
no-prompt image matched its pin above. A non-bootable synthetic ISO/UDF
fixture constructed using the retained pinned parser successfully changed
only a catalog load-RBA field: the derivative was equal length, all four
fake named payloads were byte-identical, and reopening resolved the new EFI
target. This proves the mechanical method on the synthetic layout only.
The complete source ISO is no longer in the local scratch; a bounded
read-only request to the pinned Microsoft download host was sandbox-denied.
The actual catalog entry offset, no-prompt extent and derivative digest are
**unavailable**. Do not infer them from the synthetic fixture. A later
owner-approved source acquisition/staging route must supply the full pinned
ISO; no real derivative has been made.

## Provisioning boundary and phase witness

Prepare a separate, non-bootable read-only answer ISO with one root
`Autounattend.xml`, fixed reviewed scripts, and one fresh per-run challenge.
The [Setup search order](https://learn.microsoft.com/windows-hardware/manufacture/desktop/windows-setup-automation-overview#implicit-answer-file-search-order)
permits read-only removable media, but actual discovery remains untested.
Use the selected image index and only the single private scratch disk;
explicit GPT EFI/MSR/Windows partitions, no deletion or access to host disks,
no remote shares, domain, product keys, external dependencies or real
credentials. Any disposable account credential stays private in answer
media and guest disk; do not log or export it. The exact answer file,
script bytes, license decision and source-image compatibility must be
reviewed before provisioning. The private answer ISO is separate from the
catalog-only installer derivative and remains unchanged across restarts.

Use the adopted configuration shapes and refreshed QEMU/OVMF pins. The
controller owns the retained non-root QEMU process and its private QMP
stream. At every launch recheck staged input identity, pinned argv, secure
flash, full device and backend allowlist, empty network inventory and
prelaunch/not-running state. One release of that instance is possible only
under an explicit provisioning execution approval. No hotplug, host share,
inbound monitor exposed to the guest or arbitrary guest-driven host command.
Observe live inventory again at phase milestones; require a fresh live
observation before accepting termination evidence. QMP becomes unavailable
when the process exits; do not manufacture an after-exit QMP observation.

Do not infer Windows Setup progress from a reboot. Keep one canonical private
`boot.raw` and `uefi.raw` through the provisioning phases, with a fresh QMP
stream and COM1 output generation for each retained process. Close and archive
private output after exit before creating a new sink/socket; bind every
frame to the exact run challenge, source marker and current process, never
to an old log. The first launch binds the exact blank disk and stock variables
copy; after each settled exit, record the disk/variables identities and
changed digests as the next launch inputs. Do not compare writable values
to the initial blank/stock hash or silently replace them. Use only the
following bounded phase markers:

- `winpe-start` emitted once by a fixed `windowsPE` synchronous command; it
  proves that the intended answer-file code ran, **not** that an image was
  applied. Do not assume PowerShell exists in stock Windows PE; qualify the
  fixed WinPE witness separately with harmless substitute inputs.
- `specialize-ready` emitted by a fixed system-context specialize command
  after staging the reviewed completion observer and qualification startup
  task. Require a single matching read-only answer volume and challenge;
  no arbitrary scripts, media or path selection. The qualification task must
  run only with the separately reviewed probe input, not during Setup.
- `provision-complete` emitted once by a bounded post-Setup completion
  observer: exact expected build/edition, matching image-state file/registry
  values `IMAGE_STATE_COMPLETE`, Secure Boot confirmed true, pinned probe
  task/script present. Propose starting a separate completion observer from
  `SetupComplete.cmd` and returning from the hook; the observer waits within
  the remaining deadline for completion before emitting and requesting normal
  guest shutdown, with a bounded grace interval for a final host inventory.
  Do not reboot inside `SetupComplete.cmd`, infer success from its return
  code, or assume that its invocation means Setup already completed.

[RunSynchronous in WinPE](https://learn.microsoft.com/en-us/windows-hardware/customize/desktop/unattend/microsoft-windows-setup-runsynchronous-runsynchronouscommand)
· [Specialize context](https://learn.microsoft.com/en-us/windows-hardware/customize/desktop/unattend/microsoft-windows-deployment-runsynchronous-runsynchronouscommand)
· [SetupComplete limitations](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/add-a-custom-script-to-windows-setup)
· [Setup image states](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/windows-setup-states)
· [Secure Boot witness](https://learn.microsoft.com/en-us/powershell/module/secureboot/confirm-securebootuefi)

After each clean retained-process exit, use a pinned read-only userspace
raw-disk inspector (propose Sleuth Kit partition/filesystem reads rather
than privileged mounting or a second VM) on the stopped private disk. Check
unique GPT/ESP/Windows partitions and their bounds, boot-manager and BCD
presence on the ESP, installed image files and `%WINDIR%/Setup/State/State.ini`.
Read only bounded, expected paths; retain redacted Setup-log progress for
diagnosis, not free-form text as execution authority. [Partition reader](https://sleuthkit.org/sleuthkit/man/mmls.html)
· [Filesystem reader](https://www.sleuthkit.org/sleuthkit/man/fls.html)
· [Windows Setup logs](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/windows-setup-log-files-and-event-logs).
Pin and qualify the inspector and confirm the exact source WIM initial image
state on the full ISO before approving any live run. Also pin a read-only
variable-store inspection method: admit changed boot-order variables but
require the enrolled PK, KEK, allow and deny database contents to match the
approved template; an unexpected key-policy change is unavailable even if
the guest reports Secure Boot enabled. Parser errors or missing state are
unavailable; do not mount a guest disk as root or invent a phase from a reset
reason alone. The source WIM image state and exact witness
behavior remain unmeasured.

### Proposed bounded transition contract

The original `-no-reboot` setting converts a guest reset into a process
shutdown. The [QMP lifecycle reference](https://www.qemu.org/docs/master/interop/qemu-qmp-ref.html#event-SHUTDOWN)
distinguishes guest reset/shutdown from host intervention. Require one
matching guest-originated `SHUTDOWN` event with the appropriate reason,
original process exit zero and settled streams before inspecting the disk
or admitting a successor. A `RESET` event without settlement, host quit,
missing event, guest panic, wrong nonce or stale/repeated milestone is not
an admitted transition.

| Current launch | Required serial and independent stopped-disk evidence | Termination | Next permitted state |
| --- | --- | --- | --- |
| Installer-first | Fresh `winpe-start`; expected GPT boot files and newly applied image; `IMAGE_STATE_GENERALIZE_RESEAL_TO_OOBE` (verify this source state before the run) | `guest-reset` and settled exit | First disk-first launch |
| First disk-first | Fresh `specialize-ready`; matching boot files and `IMAGE_STATE_SPECIALIZE_RESEAL_TO_OOBE` | `guest-reset` and settled exit | One final disk-first launch |
| Either disk-first with successful completion | Fresh `provision-complete`; host re-reads `IMAGE_STATE_COMPLETE`, exact boot files and pinned task/script | `guest-shutdown` and settled exit | Private base pair eligible for custody |
| Any other outcome, repeated phase, unexpected power/reset, timeout, drift, ambiguous input or cleanup | Insufficient or conflicting evidence | Abort/settle original process | Unavailable; no retry |

Allow direct completion on the first disk-first launch if both required
specialize and completion markers and stopped-disk completion evidence are
present. No return to installer-first after the first reset; retained
installer priority is lower, but firmware fallback is not ruled out by
`bootindex` alone ([QEMU boot order](https://www.qemu.org/docs/master/system/bootindex.html)).
Treat renewed WinPE start, lost boot state or unrecognized extra restart as
failed. Propose one provisioning attempt: at most one installer-first and
two disk-first launches, 25 minutes initial, 10 minutes each restart and
45 minutes total through evidence, with a separate 60-second teardown bound.
Budgets are review inputs, not observed setup durations. A missing witness
will fail even if Windows would eventually finish. No relaxation or rerun
without a separately reviewed packet.

## Capacity and custody

Propose a 36 GiB logical raw disk, ensuring the Windows system partition is
at least 32 GB after EFI/MSR allocation ([requirements](https://learn.microsoft.com/en-us/windows-server/get-started/hardware-requirements)).
Use a private sparse file but admit space against full allocations, not
assumed sparseness. Reserve 1 GiB for bounded auxiliary media and logs and
8 GiB free headroom. In a disposable runner, source ISO can be discarded
only after the derivative passes verification; installer/answer media can
be discarded after provisioning and its digest/receipt verification. The
peak budgets before allocating any of these files are:

| Stage | Worst-case owned allocation plus reserve |
| --- | ---: |
| Derivation: source and equal-length derivative | 19,751,866,368 bytes |
| Provisioning: one 36 GiB disk and derivative ISO | 53,362,477,056 bytes |
| Qualification: sealed base and full-size private copy | 86,973,087,744 bytes |

Recheck remaining capacity for incremental allocations and possible growth
at every stage. The refreshed paused runner measured 94,544,547,840 bytes
free, which is not a future capacity guarantee. If headroom is insufficient,
stop and request a reviewed runner, not a smaller disk or relaxed reserve.
Hash the base disk and variables only after verified final exit. Seal both
private originals; qualify only new scratch copies. No base, media, answer
files, credentials or raw guest logs leave the authorized host.

The disposable hosted job cannot preserve scratch for a later job. Proposal:
require distinct provisioning and qualification-boot approvals, recorded
before any combined job, with qualification conditional on the verified
provisioning receipt and fresh copy. No native Claude in this job. If only
provisioning is authorized, discard the base at job end and retain only
redacted evidence; a later job needs a newly authorized provisioning run
or a separately approved persistent private host, not an unreviewed upload.
No indefinite hold for owner review and no implicit qualification permission.

## Offline implementation plan and acceptance checks

**Owner decision:** The owner replied “keep going” to the explicit request
in [PR #2997](https://github.com/Rambolarsen/orkworks/pull/2997) to implement
and test the derivative helper and provisioning controller using harmless
substitutes only. This did not authorize source acquisition or a guest run.


- [x] After owner approval of this design, create an offline installer
  derivation helper in `scripts/qualification/claude_installer_derivative.py`
  with a companion test; explicit input/output paths, size/hash pin,
  narrow transformation, byte-comparison receipt. Test synthetic ISO/UDF
  success plus wrong pin, ambiguous EFI entry, bad geometry/extent, altered
  payload or destination alias/existence, truncated copy and failed reopen.
  No media uploaded or booted.
- [ ] Verify an actual derivative only once the full pinned source is available
  through an authorized acquisition/staging route.
- [x] Prepare a separate offline controller evidence gate `scripts/qualification/claude_provisioning.py`
  and companion offline tests. Keep pure profile/phase admission and receipt
  validation independent from launch authority; reuse the reviewed profile
  backend checks where they apply, preserve qualification-only behavior.
  Cover exact role/boot-priority inventory for both provisioning shapes,
  invalid state, stale run/phase, unexpected QMP event, repeated resets,
  missing post-exit evidence, deadline, aborted process and inadequate capacity.
  Test ownership/exit with harmless substitutes and a synthetic disk-image
  observer; do not run QEMU during offline development. Test writable input
  handoff binding and refused variable-key policy drift.
- [ ] Prepare and pin actual disk/variable collectors and verify the real
  source WIM state before any live read or provisioning run.
- [ ] Prepare and review the fixed answer-file template, witness and
  qualification startup-task code separately from runtime authority. Check
  exact challenge/media binding, bounded serial frames, missing/duplicate
  receipts, cannot accept partial completion, task no-op without approved
  probe and no external credential or data access. Windows/WinPE behavior
  remains a live qualification prerequisite; substitute tests are not proof.
- [ ] Review the complete media and controller artifacts, pinned dependencies,
  exact execution/capacity/cleanup packet and separately scoped owner
  decisions before any provisioning launch. Use TDD for all implementation
  and run the appropriate repository verification. Qualification boot and
  native execution remain separate approvals.

**Disposition at initial review — investigate before implementation.** The catalog-only
method is demonstrated on fake media, not the actual pinned ISO; the exact
source extent and WIM state are unavailable, and inspector/tool and guest
witness behavior must be qualified. Dependencies **4**, uncertainty **4**,
blast radius **1**, state change **3**, reversibility **2** for private
scratch and bounded disposal. The separate approval of this concrete design
and source-acquisition route precedes its dependent implementation. No
provisioning controller has been activated and no guest boot occurred.

## Offline implementation evidence

The new `claude_installer_derivative.py` public entry point accepts only the
full fixed evaluation-media pin and creates an exclusive read-only
derivative in canonical owner-private scratch. A private fixture seam uses
fake pins. It checks owner-private single-link source custody, retained
source/destination path identity, parser version, contiguous
EFI extents and equal geometry, a unique raw EFI catalog entry, member
extents, capacity, complete byte comparison and parser reopen. Failure
removes only the retained created file identity, not a replaced path. The
**real derivative remains unavailable**; no actual source ISO was read.

The `claude_provisioning.py` gate checks the adopted provisioning argv and
38-device backend roles, frozen file identities and hashes, ordered
serial milestones, collector-supplied launch generation and ordered
observation ordinals, bounded capacities and monotonic deadlines, exact
terminal-event inventory and retained original process exit. It binds the
36 GiB blank disk SHA-256 and stock variables digest at admission; later
launches require the settled changed digest pair and immutable read-only
media. Installer/answer expected digests must be supplied separately from
observed input hashes. The four expected key-policy digests are independently supplied
inputs (PK, KEK, db, dbx), not a guest assertion. Completion requires both
fixed task/probe hashes and stopped `IMAGE_STATE_COMPLETE` evidence.
No launch, release, QMP connection or live disk/variable collector exists
in this gate. A future separately scoped owner must collect and bind
those observations and own cleanup; a fabricated witness remains synthetic.
The answer file, guest scripts, pinned actual inspectors and source image
state remain unimplemented/unqualified prerequisites.

The path-routed Linux harmless fixture job reruns the synthetic ISO tests
with the hash-pinned PyCdlib wheel, the pure provisioning gate and harmless
owned subprocess, and the unchanged qualification regression tests. No
real media, QEMU guest or model is invoked by these fixtures.

Local focused verification passed 12 synthetic media checks, 22 pure gate/
harmless process checks and all 14 existing qualification checks. Archived
refreshed QMP responses also replayed successfully for all three profile
argument/backend verifiers. A fresh read-only reviewer found missing
per-launch observation binding, separate expected media pins and source
link/access custody; all were addressed with adversarial regression tests.
The gate's generation and ordinal values must still be collected by the
future retained owner; the pure gate cannot prove transport authenticity.
The real ISO/derivative, live collectors, guest witnesses and execution
packet are not ready.

The full local `bash scripts/verify-repo.sh` under Node 22 completed with
all repository checks passing (Rust bulk 4,089 tests, desktop 2,079
passed/5 skipped, documentation 2,799 across its two suites). This does
not qualify any guest run.
