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

## Stopped inspection and witness artifact preparation — 2026-12-05

The next owner-authorized slice is offline substitute preparation only.
The claim is [#2570 comment](https://github.com/Rambolarsen/orkworks/issues/2570#issuecomment-7439281875).
No real media acquisition, firmware or guest-image reading, guest execution,
license acceptance or provisioning authority is included.

### Proposed read-only collection contract

The [Ubuntu Noble Sleuth Kit package](https://packages.ubuntu.com/en/noble/sleuthkit)
currently lists `4.12.1+dfsg-1.1ubuntu2`; the
[Noble virt-firmware package](https://packages.ubuntu.com/noble/s390x/python/python3-virt-firmware)
lists `24.1.1-2` (architecture-independent package). These are **candidate
versions**, not measured executable, library or package digest pins. Neither
tool nor Windows PowerShell is installed on this preparation host. No tool
was run on real media. Before admitting a collector, qualify its exact
amd64 runner environment, package provenance, executable and loaded library
or interpreter/module hashes, invocation, output grammar and bounded exit
behavior with artificial GPT/FAT/NTFS and variable-store images. Reject drift;
do not install another unreviewed version as a fallback.

On a settled original process's retained private disk identity, the future
collector must validate protective MBR and matching primary/backup GPT headers,
entry-array checksums, usable bounds, unique partition identities and the
512-byte logical sector geometry. Require only EFI, MSR, Windows basic data
in that order, uniquely within bounds. The candidate answer sizes are 300 MiB
EFI, 16 MiB MSR and the remaining Windows partition (at least 32 GiB); the
normalizer checks these sizes but not residual alignment or full coverage.
Confirm actual geometry rather than infer from a label. Sleuth Kit's [mmls](https://www.sleuthkit.org/sleuthkit/man/mmls.html)
is a candidate layout read; prove exact type GUIDs and GPT integrity separately
if its output does not establish them. Do not use a partition label as type
authority. Use userspace read-only raw image and explicit filesystem/sector
selection. [ifind](https://www.sleuthkit.org/sleuthkit/man/ifind.html) may
resolve exact names, but can also find unallocated records; require an
allocated regular file, unique exact parent/name, unnamed data stream,
no reparse point or alias, in the expected filesystem and within its partition.
[icat](https://www.sleuthkit.org/sleuthkit/man/icat.html) may extract the validated
inode without deleted-file recovery, slack or sparse-hole elision. Enforce a
fixed maximum length before and during each read; verify extracted length equals
metadata length. No privileged mount, write tool, auto filesystem discovery,
recursive dump, arbitrary path or raw output publication. Fail on ambiguous
identity, file size, parser or I/O errors. Recheck retained media identity and
digest after extraction, and bind to the same generation and settled exit as
the gate; this normalizer alone cannot establish any of those facts.

| Expected partition and logical path | Byte cap |
| --- | ---: |
| ESP `EFI/Microsoft/Boot/bootmgfw.efi` | 16 MiB |
| ESP `EFI/Microsoft/Boot/BCD` | 16 MiB |
| Windows `Windows/System32/ntoskrnl.exe` | 32 MiB |
| Windows `Windows/Setup/State/State.ini` | 4 KiB |
| Windows `Windows/System32/Tasks/OrkWorksQualification` (completion only) | 64 KiB |
| Windows `ProgramData/OrkWorksQualification/claude-guest-isolation.ps1` (completion only) | 1 MiB |

These paths/caps are a candidate contract; presence is not a signature check,
proof of BCD correctness, or proof the image booted. Extract the first four
paths at each phase; if the inspected state is complete, extract the final
pair as well. For intermediate state the selected extraction output must omit
the final pair even if already staged: this is not an absence assertion. The installed task's bytes may differ from submitted registration XML;
measure the exact serialized installed bytes independently on harmless Windows
substitutes and pin them before admission. The actual source State.ini grammar
and initial WIM state remain unavailable. The synthetic grammar accepts only
one `[State]` section with one recognized `ImageState` value, ASCII or UTF-16LE
BOM; any additional/unknown value is unavailable pending source-compatible
review. Completion observer must independently join the actual registry value
with the file state, as described by [Setup States](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/windows-setup-states).

For the variable store, investigate `virt-fw-vars` read-only extraction (or
its underlying pinned parser) on generated substitute records before selecting
a live collector. The [UEFI authenticated-variable rules](https://uefi.org/specs/UEFI/2.11/08_Services_Runtime_Services.html)
identify global PK/KEK and the image security database db/dbx namespaces.
Require one unambiguous active record each, expected namespace and attributes
(candidate `0x27`: nonvolatile, boot-service, runtime, time-authenticated),
nonempty bounded raw data (aggregate payload cannot exceed store size);
compare exact SHA-256 of the value bytes in that
order to pins independently obtained from the approved stock variables copy.
Reject parser ambiguity, changed data/attribute/namespace, missing keys, or
any change that weakens Secure Boot; byte hashes of a pretty-printed key
summary are not equivalent. Do not set/delete variables, replace the template,
or infer policy from guest Secure Boot alone. Exact active-record selection,
stock attributes and hashes, effective Secure Boot mode and allowed changed
boot variables must be independently qualified; this is not a parser for
OVMF binaries.

`claude_stopped_evidence.py` checks only synthetic normalized partition, file
and variable tuples, computes the key and final file fingerprints, and returns
the existing `StoppedEvidence` shape. All bytes in its fixtures are fake.
It does not launch readers, open images, verify GPT checksums, resolve NTFS/FAT
metadata or establish that extraction came from the stopped retained process.
Do not wire it to a live owner before those prerequisites and source semantics
are settled. No real reader pins, WIM read or raw collector are delivered here.

### Draft answer and witness artifacts

`claude_provisioning_answer.xml.in` is an intentionally unusable review
candidate: not named `Autounattend.xml`, unresolved owner license decision,
private disposable password and reviewed `windowsPE`/`specialize` command
placeholders. It selects only image index 1 on blank virtual disk 0, no wipe,
explicit partition IDs, no network/dynamic update and no autologon. These
settings do not replace the host's independently verified no-NIC profile or
blank-disk pin. Source-image WSIM/unattend schema validation and a separate
owner license decision are required before generating the actual private file.
Do not resolve placeholders from environment credentials, store real passwords,
or auto-accept a license in a fixture. OOBE completion on Server Core is
unmeasured; no claim of unattended installation is made.

`claude_provisioning_witnesses.json.in` is the fixed draft wire contract,
with an unusable challenge placeholder. The harmless gate tests substitute a
fixed fake challenge and feed the records through the existing serial
validation. It contains expected field names and values, **not** observations
or commands. A production witness must construct these only from measured
values, not replay a completion template. Proposed concrete code boundaries:

- WinPE: fixed synchronous command locates exactly one read-only answer
  volume by an independently staged marker and fresh challenge; no PowerShell
  assumption, no environment/script-path search from untrusted strings. Verify
  exact 32 lowercase hex bytes and one unique media match before emitting only
  the bounded ASCII `winpe-start` frame and returning. Missing, duplicate,
  malformed media or serial write errors produce no admissible frame.
- Specialize: fixed system-context command repeats media/challenge binding,
  copies only reviewed fixed observer/probe artifacts to private fixed guest
  paths, registers one fixed startup task and verifies the resulting task
  action, principal, trigger and script hash before the `specialize-ready`
  frame. No arbitrary script selection or external account. The startup
  task's default path is no-op unless one separately approved read-only
  qualification input contains the fresh per-boot qualification challenge and
  reviewed probe parameters. This is a new challenge, not the persisted
  provisioning nonce; the answer medium is not that input. No boot-time probe in Setup.
- Setup completion: dedicated bounded observer launched from `SetupComplete.cmd`; the hook
  returns without shutting down while the observer waits for actual completion.
  Independently bind the observer to the unique read-only answer medium and
  original provisioning challenge; verify exact build 20348, UBR 587, edition
  `ServerStandardEval`, complete state in both registry and file, Secure Boot
  true, fixed task and probe identity. Only then emit one ASCII line, bounded
  by 4096 bytes including line termination; no extra keys or guest data. Allow
  the already proposed grace interval for a fresh host inventory before
  requesting normal shutdown. Missing, duplicate, conflicting, stale or partial
  evidence remains unavailable and the owner settles the original process.

The actual WinPE command, specialize script, completion observer, startup
task and qualification-input binding are still **unimplemented**; avoid
staging an executable template without an independent artifact review. The
synthetic record tests do not qualify Setup hook timing, task serialization,
COM1 access or guest-media discovery. Actual reader/guest code and exact
artifact digests belong to the next separately scoped offline implementation,
followed by a complete owner-reviewed execution packet. No new runtime
approval has been inferred.

**Review disposition:** ready for synthetic normalization/template checks;
**investigate before actual collectors or runnable witness artifacts**. Reuse
existing architecture and approval gates. Dependencies 4 (reader version,
source WIM, Windows behavior), blast radius 1 (no callers outside fixtures),
state change 1 (draft artifact and pure records only), reversibility 1 (local
revert), uncertainty 4 (actual tool grammar and guest semantics unmeasured).

Independent read-only review found insufficient partition sizes, ambiguous
intermediate selected-file contract, observer timing/challenge wording and
aggregate key bounds, plus gaps in adversarial coverage. The normalizer now
checks minimum Windows and exact ESP/MSR sizes, total key payload capacity,
LF/CRLF state grammar and same-cardinality identity collisions. Synthetic
regressions cover invalid generations, specialized UTF-16LE state, and
refusal of unexpected completion records; the draft distinguishes the
fresh qualification challenge from the provisioning nonce.

Local focused verification passed all 56 tests (12 media derivative, 22
provisioning gate and draft frames, 14 guest-profile, 8 stopped extraction and
static answer). The local full repository verifier built Rust and ran its
bulk suite: 4,108 passed, 2 failed, 31 ignored; unchanged lock/deadline-sensitive
image cleanup and queued-read tests failed with `WouldBlock` and `Expired`
respectively. Both passed individual reruns. All remaining verifier steps
passed independently: reporter and native ABI tests, desktop type-check,
2,089 desktop tests (5 skipped), desktop build, 2,799 documentation tests
and documentation build/currency. This is not a clean full local run; hosted
required CI remains the merge gate. No guest, live image reader or native
Claude was invoked by these checks.

## Synthetic reader qualification proposal

The owner authorized this next offline-only slice after #3017. [Task claim](https://github.com/Rambolarsen/orkworks/issues/2570#issuecomment-7442386796).
Measure the Noble candidate reader packages on a fresh Ubuntu 24.04 x86-64
**non-root test process**; no real Windows ISO, writable guest disk, OVMF
variables image, key material, guest process, firmware code or model. Do not
run anything under QEMU or use a privileged mount. The local host lacks these
readers and the direct upstream PyPI download was denied; use the repository's
normal harmless hosted CI route, not an alternate media acquisition route.

`claude_synthetic_readers.py` accepts no paths. It creates all fixture files in
one private temporary directory and deletes them at exit. GPT/EFI/MSR/basic-data
geometry is deliberately toy-sized (64 MiB FAT and NTFS rather than actual
Windows target sizes). The image has no bootable payload. Fixture generation
uses `sgdisk`, `mkfs.fat`, `mtools`, `mkntfs`, `ntfscp` on those private regular
files only; no block devices, kernel mounts or real installed files. For
positive observations, the candidate Sleuth Kit `mmls` reports the expected
three numeric rows, `fls` and `ifind` resolve the known harmless names, and
`istat` records candidate metadata output for review and checks the measured
toy allocation/stream/size fields; `icat` reproduces exact independent
payload bytes.
Record missing-name observations as well. FAT contains a nested file, NTFS a
root file; neither represents the actual Windows paths. The recursive `fls`
listing is **only** on this tiny generated fixture, not a proposed live read.
Before and after the complete reader batch compare retained synthetic file identity,
size, mode and digest. The test has fixed commands and a 30 s per-command
budget; its captured output bound is checked after process exit, not a live
streaming limit. Never reuse this test as a collector for real media.

The artificial 64 KiB data-only firmware volume follows the public [PI volume
header](https://github.com/tianocore/edk2/blob/master/MdePkg/Include/Pi/PiFirmwareVolume.h)
and [EDK II variable record](https://github.com/tianocore/edk2/blob/master/MdeModulePkg/Include/Guid/VariableFormat.h)
shapes. It has no firmware code, uses two fixed artificial variable names and
GUIDs, and contains only opaque fake bytes, never enrolled keys or Security
Boot variables. Probe the read-only `virt-fw-vars --input … --output-json <private-output-file>`
export: compare exact name, namespace, attributes and raw data bytes to the
known generated record list; compare input identity and digest before and
after. Record an additional artificial same-name/different-GUID case to
identify whether the reader preserves distinct identities. Any loss of
identity or ambiguous export is a limitation, not permission to accept a
normalized variable list as proof. Exact active-record validation and stock
PK/KEK/db/dbx pins remain separate prerequisites.

The path-routed `Claude synthetic readers (Ubuntu)` job downloads only the
exact candidate Noble packages from signed APT repositories, records their
digests, installs them on the disposable runner, checks installed versions and
package integrity (including command status), verifies ownership of the fixed
reader executable paths, and records those same executable, linked Sleuth Kit library and
virt-firmware Python package file hashes. Generation tools are recorded but
are not live reader pins. Python interpreter and package file hashes are
observations, not a complete loaded dependency closure; exact package/dependency
pins and compatibility must be reviewed before any live collector use. The
receipt is log-only and contains synthetic metadata and tool hashes, not raw
media or secrets. Missing candidate packages, drift, failed byte comparison or
unsettled execution make the relevant synthetic result unavailable; no
unreviewed version fallback. Local pure helper tests check candidate output
grammar, exact fixture record bytes and mismatch handling without tools.

**Disposition:** test-only measurement, not approval of actual collectors. No
new runtime capability, guest boot or installed image inspection. The actual
source WIM state, authoritative GPT/FS identity, allocation/stream/reparse
checks, effective variable policy, exact dependency closure, real artifact
pins and executable WinPE/specialize/witness scripts remain open. The hosted
receipt must be reviewed before deciding whether these proposed tools are
suitable and what independent checks are required.

Independent read-only review caught package/PATH identity mismatch, private
output/CWD ambiguity, masked package-verification status and incomplete
negative-result receipts. The fixture now binds the actual package-owned
reader paths to the measured commands, uses only private output files and
working directory, preserves dpkg status, records stderr and the collision
classification, and tightens exact lookup and JSON/record grammar tests.

### Hosted synthetic reader observations — 2026-12-05

The [first attempt](https://github.com/Rambolarsen/orkworks/actions/runs/47549895558/job/145767009502)
installed both candidate packages and measured their executables but stopped
at fixture generation: resolving `mmd` to its multicall binary changed its
invocation name. Preserve the measured alias in argv[0] and hash the resolved
binary; the regression now covers this distinction. The candidate read tools
were not run on that failed fixture.

The [next job](https://github.com/Rambolarsen/orkworks/actions/runs/47550214257/job/145768087479)
completed the non-root synthetic-fixture observations on `ubuntu-24.04`.
The PR merge checkout `3c9364df286a6a49d3c1e56633f09cd1c6034565` contained
head `4f5b34e1f34b728555091f8e60735b00d716f158`. Exact downloaded package
SHA-256 values (now checked before installation in the fixture job):

| Package | Observed SHA-256 |
| --- | --- |
| sleuthkit `4.12.1+dfsg-1.1ubuntu2` amd64 | `c29bd74d30081d72c18b7300611c1aee8c4f19c3b23a8d92f536cf505ce85d5e` |
| python3-virt-firmware `24.1.1-2` all | `27f1b7e0f7370fb05b97e0e61681c3a8df0f6811c160637c4c5306a5027bae62` |

The log records all six package-owned executable SHA-256 values, `/usr/bin/python3.12`,
resolved generation tool identities, the linked Sleuth Kit libraries and
virt-firmware package files. These are runner observations and package pins
for this **synthetic test only**, not an approved complete dependency closure.
For example `libtsk.so.19.2.1` measured
`b6c250b1b95bfb3f0322f7905991bec969c8562db7258a07a172266e4e4cee7a`;
`virt-fw-vars` measured
`fb75d70bd2e41f0ab136e3b8f4780e6d8c5d0b1f306e2458348364ccda370534`.

| Observation | Consequence for a future stopped-media reader |
| --- | --- |
| `mmls` returned three expected numeric rows, 512-byte sectors, and synthetic partition **labels**, not type GUIDs or primary/backup GPT CRC proof. | Independent GPT integrity and exact role verification remain mandatory. |
| FAT lookup returned `21` from both `fls` and `ifind`; `istat` showed allocated regular file and 25-byte size. NTFS returned exact unnamed data address `64-128-2` from `fls`, but only `64` from `ifind`. `istat` showed one link and resident `$DATA (128-2)` size 25; the `$FILE_NAME` attribute's actual size was 0. | Exact stream metadata and allocated-name checks are essential; neither the bare inode nor the file-name size alone identifies the data. The fixture pins the observed toy grammar, not arbitrary real NTFS semantics. |
| Both `icat` reads returned the exact 25 independent bytes, SHA-256 `a9893ab50816a611c5f59e6931e89363ef04b6d44acb6b11c4d1605b2b4d95ac`. Both missing-name `ifind` calls returned **exit 0**, stdout `File not found` plus LF and empty stderr. | A successful process exit alone cannot establish lookup success. Require exact typed results and matching metadata; an unavailable path is unavailable. |
| The two different artificial variable names exported JSON version 2, exact names/GUIDs, attributes 39 and 7, hex-encoded raw data, and time field. No synthetic input identity or byte change was observed. | The positive export is useful for opaque record-byte comparison, but does not yet qualify stock key policy or raw active-record validation. |
| The same-name/different-fake-GUID artificial input exited 0 and its normalized export **did not preserve the exact expected record set**. | The candidate JSON export is **not sufficient for authoritative independent active-variable inventory**. Require a reviewed independent raw identity/cardinality check before using any normalized export, or reject the reader. A zero exit and apparent key presence cannot establish uniqueness. |

Recheck these observed outcomes with the fixture-only assertions and exact
package digest checks. Actual media/tool custody, raw active records,
stock PK/KEK/db/dbx values, Windows source WIM state, additional filesystem
and stream variants and guest witness code remain unqualified. No real
firmware, key material, guest boot or native execution was involved.

An independent reviewer re-read the exact hosted job, matched the package
and tool identities, output observations and limitations to the log, and
confirmed that the follow-up assertions match the observed synthetic
grammar. The new package hash checks and assertions require their own fresh
hosted result.
