---
type: Qualification Plan
title: Windows loopback trial for structured Claude review
description: Proposed pinned Windows x64 native trial with synthetic input, local scripted responses and bounded saved-result verification.
tags: [orkworks, claude, review, qualification, windows]
status: draft
workflow_status: proposed-for-scoped-owner-review
---

# Windows loopback trial for structured Claude review

[#2570](https://github.com/Rambolarsen/orkworks/issues/2570) tracks the
[structured review design](../specs/2026-12-01-claude-structured-review-design.md).
When asked to approve that design as the basis for planning, the owner replied
“keep going.” This plan interprets the reply as approval to draft the trial.
The objective is to prove that the actual native runtime can bind one approved
snapshot to one specific foreground child invocation and recover that
invocation’s original report after exit. A scripted local provider supplies
responses. The trial measures transport and evidence, with review quality
and hosted provider behavior outside its scope.

## Candidate and start conditions

- Pin one disposable Windows Server 2022 x64 guest, the exact guest build and
  Node 22 binary. Stage the reviewed runner, fixture scripts and locked
  dependencies before isolating the guest. Use a clean account, scratch
  OrkWorks workspace, two synthetic worktrees and a private Claude profile.
- Pin the published `@anthropic-ai/claude-agent-sdk@0.3.332` and
  [its matching native release](https://github.com/anthropics/claude-agent-sdk-typescript/releases/tag/v0.3.332).
  SDK archive SHA-512 in base64 is
  `N0ejnrTLMNJYXkvhdmLEy8QSfjym2ljJCkUBCrLKesYNGgqooi8zHDHawNsi+An6zav/ImPnpi27sbRsRjfcOw==`.
  Windows x64 package SHA-512 is
  `UgAe9yBXZJU3km8SY2/jRetE16HpPtWhEcfmQscS4PQFwqGvKHbpUjIZ6J917gAKA8jpJ2PRtDNpDHvCcgrOqg==`.
  The package member `package/claude.exe` has SHA-256
  `e6652f9170a07df45f1db3e0520f1df0f7b385181ff74f70f49398a67b5fd320`. Verify the staged archives
  and hash the executable at its explicit launch path. Never resolve an ambient
  `claude` installation. [Native SDK distribution](https://code.claude.com/docs/en/agent-sdk/typescript#installation)
- Use one owned CLI process per attempt, launched through the SDK on stdio.
  Configure a fixed Anthropic-compatible loopback fixture at
  `127.0.0.1` using `ANTHROPIC_BASE_URL` and a fixture-only credential.
  Disable external networking at the guest boundary and independently prove
  loopback works and external connections fail before launch. Use an explicit
  environment, no real credentials, no inherited settings or hooks, no
  workspace tools beyond the single foreground Agent needed for the case,
  and no arbitrary I/O capability in the reviewer. Verify effective
  settings with a harmless substitute. Verify the pinned route can disable
  automatic request retries for the disconnect case before admitting it. [Claude gateway configuration](https://code.claude.com/docs/en/llm-gateway)
- The launcher owns the process tree through Windows Job Object evidence.
  Exercise launch, cancellation and cleanup with a harmless child and
  descendant before approval. Keep the guest isolated through cleanup. A
  failed prerequisite blocks native launch. [Windows ownership fixture](https://github.com/Rambolarsen/orkworks/tree/4e563c35/crates/process-ownership-fixture)

## Cases and evidence

The preflight scripts must distinguish parent and child provider requests
using independently observed native evidence. Use an isolated native session,
the exact approved user UUID, the parent Agent tool-use and result IDs, the
child identity, and a unique output boundary. A deliberately authored
provider echo, arrival order or prompt similarity cannot identify a child
request. If the observed native source cannot establish that association,
stop and record unavailable. Compute the digest of the complete decoded
UTF-8 plan block inside the independently identified child request in memory.
Compare it with the sidecar fixture approval digest. Include Unicode and
CRLF and document any reversible representation changes.

| Native attempt | Expected evidence |
| --- | --- |
| Approve revision A and finish | Exact native prompt, complete child input A, successful parent tool result and one original child report. |
| Approve identical revision A again | Separate request, native parent and child provenance. Neither report can be attached to the other request. |
| Approve revision B at the same path, then edit the source after admission | The child receives only the approved B snapshot. The saved report stays labeled B. |
| Supply a wrong or incomplete child snapshot through the fixture | The verifier records unavailable even if the tool reports success. |
| Cancel while the fixture holds the child response | Cancel fences publication. Releasing the response cannot publish. The launcher verifies exit and process-tree cleanup. |
| End the provider connection before a successful result | No report, retry or implicit launch. An unresolved native outcome remains unavailable. |

For each claimed success, close the CLI and observer, then cold-read the
exact original output from the authorized saved-data scope. Compare original
output identity and digest from the live receipt without using its excerpt
as the saved-read source. Exercise a matching linked-worktree decoy and the
saved-read fixture’s wrong, duplicate and overwritten invocation cases
offline. Cover changed archive bytes, wrong or merged UUIDs, reordered
results and stale cancel acknowledgments offline before launch.

## Limits and approval

Request one batch of at most six native launches. Allow up to 45 seconds
from each launch to verification or cancellation, followed by at most
15 seconds for cleanup, within an eight-minute batch deadline. Allow at
most eight loopback model-shaped requests per attempt with a 256 KiB limit
per request and response. Use synthetic plan blocks no larger than 8 KiB
and retain at most a 2 KiB verified excerpt per success. Allow zero hosted
requests, no reruns and no fallback launch. A mismatch in the pinned
inputs, an unexpected destination, excess, loss of ownership or unsettled
cleanup stops the batch. Record cases left unrun.

Keep only local case aliases, verified identities or non-secret references,
digests, findings excerpts and verdicts. Remove synthetic saved data and
scratch files after verification and keep the redacted receipt locally for
at most seven days. The trial operator verifies process-tree cleanup and then discards the
disposable guest. The run packet must pin the exact
fixture/program revisions, guest, launcher and operator and record passing
offline controls before an execution decision.

**Disposition — Investigate.** Dependencies **5** because the native runtime
must supply identity across separate sidecar, SDK and saved-data owners.
Blast radius **1**, state changes **2**, and reversibility **1** apply only
with the verified disposable guest and owned launcher. Uncertainty **5**
remains for native child attribution and stable recovery. The source pin is
ready. The trial assessment remains incomplete until the fixture, guest
isolation and process-tree cleanup evidence are available.

## Guest isolation and launcher candidate

[#2613](https://github.com/Rambolarsen/orkworks/pull/2613) verified the
offline HTTP fixture and ran the existing Windows Job Object tests with
harmless targets. The Job fixture launches a closed target vocabulary, uses
the child’s stdin as a release gate, and discards stdout and stderr. Those
results do not verify the SDK’s three-stream launcher. The
[ConPTY fixture](https://github.com/Rambolarsen/orkworks/blob/6f36e7bd/scripts/qualification/windows-conpty-input-mode.cpp#L97-L128)
provides a local precedent for atomic Job assignment at process creation. Its
console pipes serve a different protocol.

### Disposable guest proof

Propose a Windows Server 2022 x64 guest under QEMU/KVM with `-nic none`.
Stage the pinned binaries and synthetic cases on a read-only attached image.
The host controller retains and verifies the exact QEMU configuration. It
checks the running device inventory at boot and before teardown and keeps
monitor access private to the controller. The device allowlist excludes
network adapters, forwarding, vsock, removable pass-through and host shares.
The controller issues no device changes after boot. COM1 is a one-way status
sink with a bounded parser that never executes guest text. No raw model
input, transcript or credential crosses that channel. Do not reuse the Windows 11
AppX invocation, which provided the container a TUN device for a different
test. [QEMU network options](https://www.qemu.org/docs/master/system/invocation.html#network-options)
· [Windows Server 2022 evaluation media](https://www.microsoft.com/en-us/evalcenter/evaluate-windows-server-2022)
· [AppX guest precedent](https://github.com/Rambolarsen/orkworks/actions/runs/46597548530)

Require both host and guest observations for the same boot. The host checks
the configured device inventory and launches a disposable canary listener it
can reach. The guest verifies the absence of an active non-loopback interface
and routable IPv4 or IPv6 path, confirms an authenticated harmless exchange
with the loopback fixture, and attempts a bounded connection to the host
canary by literal address. The host must observe zero connections from the
guest while that listener is live. Match the guest receipt against the
current boot’s staged challenge. A timeout alone supplies no isolation proof.
Missing, inconsistent or stale evidence stops before Claude launch. Keep
the guest isolated through cleanup.

### SDK stdio and Job ownership

Propose one fixture-specific Windows launcher for the SDK
`spawnClaudeCodeProcess` callback. The first check uses a fixed, hash-pinned
harmless parent that exchanges framed stdin/stdout and emits a separate stderr
marker, plus a known harmless descendant. Restrict this build to those
targets. A later native candidate would require its own exact allowlisted
binary, arguments, environment and launch approval.
[Claude SDK custom process interface](https://code.claude.com/docs/en/agent-sdk/typescript)

Create a private unnamed Job Object with kill-on-close and no breakaway.
Use `STARTUPINFOEXW` with `PROC_THREAD_ATTRIBUTE_JOB_LIST` and an explicit
`PROC_THREAD_ATTRIBUTE_HANDLE_LIST` for the three child stdio ends. Keep the
Job, parent handles and an independent local cancellation channel out of the
child’s inherited handles. Start suspended, verify the retained root handle
belongs to this Job, and then release it. Forward only the three SDK streams.
The SDK adapter routes cancellation over a private local named pipe bound to
the exact controller process and attempt. The launcher rejects remote pipe
clients and validates the peer against the retained controller identity before
acting. The child receives no pipe handle or cancellation authority. Confirm
normal stdin EOF only after the SDK intentionally closes input for this
request. Drain stdout and stderr independently with bounded buffers and
preserve complete final frames on normal exit. An unexpected stream break or
buffer exhaustion aborts the attempt. A blocked stream consumer cannot hold
up cancellation or cleanup. [Windows process attributes](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute)
· [Windows Job Object lifecycle](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects)

On normal exit or cancellation, require separate observations of retained
root and descendant exit and an empty Job census while the owner can still
inspect the Job. A `kill` return, stream EOF or parent exit alone does not
prove cleanup. The launcher observes controller death through the retained
controller handle independently of the streams and pipe. On cancellation,
controller death or excess, terminate the Job and verify the bounded census
while its handle is live. Treat stale, repeated or missing cancel replies as
insufficient for settlement. Cover held output, late writes and root exit
with a live descendant. Before testing launcher death, a separate surviving
observer retains the original process handles but no Job handle, preserving
kill-on-last-close. If it cannot prove a complete census, retain the exit
witnesses for diagnosis and record cleanup as unavailable. Discarding the guest is teardown and
does not convert an incomplete process receipt into a pass.

### Scoped decision

Approve the no-NIC guest candidate and the fixed harmless stdio launcher
before implementing these preparation checks. The exact media, host,
toolchain, pipe protocol and guest run allowance still need
a reviewed run packet. This proposal grants no permission to boot a guest,
launch Claude or send model requests.

## Proposed guest-only run packet

The first guest run would qualify the offline environment for
[#2570](https://github.com/Rambolarsen/orkworks/issues/2570). It would run
the fixed PowerShell topology and loopback probe and return a redacted
boot and teardown receipt. Its media inventory would contain only
Windows, the synthetic bootstrap, and the probe. The [hosted harmless
fixture result](https://github.com/Rambolarsen/orkworks/pull/2653) is
the input baseline at `51aaa1292f2ce8b85654ce42316af7d2a898ff0e`.
Pin the unchanged PowerShell probe to that baseline and the Python verifier
to the reviewed qualification-profile revision in the actual run packet.

### Separate Windows provisioning from qualification

The merged [qualification profile](https://github.com/Rambolarsen/orkworks/blob/51aaa1292f2ce8b85654ce42316af7d2a898ff0e/scripts/qualification/claude_guest_isolation.py)
expects an installed `boot.raw`, a separate probe ISO, and a single boot.
Windows Setup looks for `Autounattend.xml` at the root of read-only
removable media and may reboot between configuration passes. QEMU exits
on reboot under the qualification profile. Provisioning therefore needs
its own offline profile with the official installer, its read-only answer
media, a scratch boot disk, and bounded Setup restarts. Record the Setup
phase and verify the process has exited before taking the base disk
digest. Keep the base disk and firmware variables private. The execution
decision must cover the provisioning run and the measured guest boot.
[Windows Setup search order](https://learn.microsoft.com/windows-hardware/manufacture/desktop/windows-setup-automation-overview#implicit-answer-file-search-order)
· [QEMU reboot behavior](https://www.qemu.org/docs/master/system/invocation.html)

Pin the English x64 Windows Server 2022 evaluation ISO. A complete
download from the [Microsoft Evaluation Center](https://www.microsoft.com/en-us/evalcenter/download-windows-server-2022)
on 2026-12-01 resolved to [SERVER_EVAL_x64FRE_en-us.iso](https://software-static.download.prss.microsoft.com/sg/download/888969d5-f34g-4e03-ac9d-1f9786c66749/SERVER_EVAL_x64FRE_en-us.iso).
The downloaded file measured 5,044,094,976 bytes with SHA-256
`3e4fa6d8507b554856fc9ca6079cc402df11a8b79344871669f0251535255325`.
Require both the size and the digest on the staged copy before provisioning.

Read-only inspection found an EFI El Torito boot entry, an x64 EFI boot
file, and four en-US x64 images in `sources/install.wim`, all at
`10.0.20348.587`. Select image index `1` (`ServerStandardEval`, Server
Core) for the first guest-only packet to reduce the storage footprint.
The catalog records the source build and boot entries. The measured boot
must still verify the actual Windows build against the probe receipt.

Keep any Setup-only credentials disposable and confined to scratch media
and guest disk. A qualification startup task in the base image would read
a fixed probe and its per-boot challenge from a fresh probe ISO.

### Runner and boot evidence

Use one manually authorized `ubuntu-24.04` x64 runner. The previous
[AppX run](https://github.com/Rambolarsen/orkworks/actions/runs/46597548530)
establishes a KVM precedent. Before admission, record the runner image,
actual KVM access, exact QEMU and OVMF versions and digests, and measured
writable capacity. A standard public runner lists 14 GB of storage.
Windows Server calls for a 32 GB minimum system partition. A sparse disk
can provide that logical capacity independently of host allocations. The
[Pinned AppX workflow](https://github.com/Rambolarsen/orkworks/blob/f2096ed525c078e806c237d373f9d0f9f298cb39/.github/workflows/windows-appx-test.yml#L96-L113)
required at least 40 GiB free after pruning that job's tool caches.
Measure this job's headroom for the ISO, provisioned blocks, scratch copy,
and logs before either run. Select a different reviewed runner if the
measured capacity cannot cover those allocations.
[GitHub runner specifications](https://docs.github.com/en/actions/reference/runners/github-hosted-runners#standard-github-hosted-runners-for-public-repositories)
· [Windows Server storage requirements](https://learn.microsoft.com/windows-server/get-started/hardware-requirements)

#### Observed host-only readiness

A fresh [Ubuntu 24.04 x64 diagnostic job](https://github.com/Rambolarsen/orkworks/actions/runs/46742401723/job/142982803349)
used runner image `20261122.23.1` and kernel `7.0.0-1018-aws`. Runner
scratch and `/mnt` shared the root filesystem, which had 94,472,241,152
bytes free after tool installation. The job allocated a 16 MiB scratch
file to confirm write access. It retained the runner's tool caches.

The default account in the [initial job](https://github.com/Rambolarsen/orkworks/actions/runs/46741523561/job/142979683793)
could not open `/dev/kvm` (`root:kvm`, mode `0660`). In the successful
job, the probe ran as the original non-root UID with `kvm` as its
effective group and no new privileges. It returned KVM API `12`, user
memory capability `1`, and in-kernel interrupt controller capability
`1`. The probe used host queries only. [KVM API](https://docs.kernel.org/virt/kvm/api.html#kvm-get-api-version)

| Observed file | Package version | SHA-256 |
| --- | --- | --- |
| `qemu-system-x86_64` | `1:8.2.2+ds-0ubuntu1.18` | `8a35ccba41582fc6c38b9df85fc9e35fa1d42f414d2d7d8090ee9b2f5e7c0854` |
| `OVMF_CODE_4M.secboot.fd` | `2024.02-2ubuntu0.10` | `1286f2a3217d09b374d05951355d7a561c8bacecd74845c8a1fbb71a48c0de8d` |
| `OVMF_VARS_4M.fd` | `2024.02-2ubuntu0.10` | `5d2ac383371b408398accee7ec27c8c09ea5b74a0de0ceea6513388b15be5d1e` |
| `OVMF_VARS_4M.ms.fd` | `2024.02-2ubuntu0.10` | `a9b2b13aba3d4629593913471af7545bd8eef1d414f33cab4c86fff7d5bc09b9` |

The observed QEMU build advertised KVM and listed `q35` aliases for both
`pc-q35-noble` and `pc-q35-8.2`. The capacity and fingerprints describe the
sampled runner. Recheck them on the job selected for provisioning or
qualification.

#### Host-only fingerprint refresh — 2026-12-04

After the [disk-first diagnostic refused the changed package](2026-12-04-claude-disk-first-paused-inventory.md#authorized-attempt-and-result--2026-12-04),
the owner replied “keep going” to the recommendation to refresh host-only
fingerprints and review a new toolchain baseline. This authorized a separate
host-only assessment, not a rerun of the consumed paused diagnostic.

The [one-shot host job](https://github.com/Rambolarsen/orkworks/actions/runs/47400540774/job/145277470866)
completed successfully on attempt 1 in 12 seconds from
[commit `cc676da7f5d98aa8f044dccf331e0744a2a4ad00`](https://github.com/Rambolarsen/orkworks/blob/cc676da7f5d98aa8f044dccf331e0744a2a4ad00/.github/workflows/claude-guest-host-evidence.yml).
Its source SHA-256 was
`f43b65fce9e36af336aa2de487af5d9048d8645822bd2a66f608a6a4ea229404`.
The exact source of the [previous host diagnostic](https://github.com/Rambolarsen/orkworks/blob/20564dd4c5ab264b8f14a65eb766b76a0fc9e7d3/.github/workflows/claude-guest-host-evidence.yml)
was reused except for the workflow name, a separate unused narrow push
trigger, and the machine help filter to include explicit `pc-q35-8.2`.
YAML parsing and shell syntax checks passed. QEMU was invoked only for
version, machine help and accelerator help; the retained KVM probe queries
API version and two capabilities and never creates a VM. No unrelated push
workflow matched the chosen branch and path. The exact-job check API and
GitHub connector's decoded job log corroborated the result.

| Host input | Observed value | Comparison to archived baseline |
| --- | --- | --- |
| Runner | `ubuntu24`, image `20261129.29.1`, kernel `7.0.0-1020-azure` | Image changed; kernel matches the previous paused runner. |
| QEMU packages (`qemu-system-x86`, `qemu-system-common`, `qemu-system-data`) | `1:8.2.2+ds-0ubuntu1.20` | All three match the version listing in the refused run; x86 package differs from the approved `0ubuntu1.18` pin. |
| `/usr/bin/qemu-system-x86_64` SHA-256 | `774bfda7b6e41beece5b3abff3568b08b268e0df126eb3b301c1d533a25f2510` | Changed from `8a35ccba41582fc6c38b9df85fc9e35fa1d42f414d2d7d8090ee9b2f5e7c0854`. |
| OVMF package | `2024.02-2ubuntu0.10` | Unchanged. |
| `OVMF_CODE_4M.secboot.fd` | 3,653,632 bytes; `1286f2a3217d09b374d05951355d7a561c8bacecd74845c8a1fbb71a48c0de8d` | SHA-256 matches archived pin. |
| `OVMF_VARS_4M.fd` | 540,672 bytes; `5d2ac383371b408398accee7ec27c8c09ea5b74a0de0ceea6513388b15be5d1e` | SHA-256 matches archived pin. |
| `OVMF_VARS_4M.ms.fd` | 540,672 bytes; `a9b2b13aba3d4629593913471af7545bd8eef1d414f33cab4c86fff7d5bc09b9` | SHA-256 matches archived pin. |
| Machine and accelerator help | `pc-q35-8.2` listed explicitly, `q35` alias for it, `kvm` and `tcg` listed | Machine name remains available; no device or backend observation. |
| KVM host API | `/dev/kvm` `root:kvm`, mode `0660`; non-root UID 1001, effective GID 993, API 12, user memory 1, IRQ chip 1 | Host capability checks match; no VM creation. |
| Capacity | Four host CPUs, 16,367,500 KiB RAM; runner scratch and `/mnt` on `/` with 90,974,412,800 bytes free after package installation; 16 MiB pre-install scratch allocation succeeded | Sampled host only, not provisioning capacity qualification. |

**Review disposition — proposed refreshed host baseline; guest profile approval
pending.** The package and executable identity changed despite the same
upstream QEMU version and advertised machine name. The unchanged firmware
hashes and successful KVM host checks support proposing the observed
`0ubuntu1.20` toolchain as a new candidate, not assuming equivalence with
the archived `0ubuntu1.18` configuration. No source-diff audit or running
firmware observation is asserted. Keep the old pins and device inventory as
historical evidence, and require all three newly observed QEMU package
versions, the new executable hash and the existing firmware hashes before
any new paused observation. Do not relax the version or digest gate.

Propose a separately reviewed, bounded synthetic paused diagnostic on this
candidate that re-observes **all three** exact configurations: the original
installer-first and installed-image qualification profiles and the unsampled
disk-first provisioning restart. Compare the complete device multisets,
argv, flash, block and character backends and empty network inventory to
the archived approved shapes and the proposed restart shape. An expected
multiset is a comparison input, not self-approval. A new executable, package,
firmware, configuration or run-budget change requires renewed review.
Capacity and KVM accessibility must be rechecked for the selected job. No
paused diagnostic, VM, guest boot, provisioning, native Claude invocation
or model-provider request was performed in this host assessment. Separate
owner authorization of the precise diagnostic packet remains required; actual
provisioning, guest qualification boot and native Claude execution remain
separately gated.

**Owner decision — refreshed toolchain adopted for offline preparation.**
The owner replied “keep going” to the recommendation following #2961 to
adopt the refreshed baseline and prepare a bounded packet. The
[three-profile paused diagnostic](2026-12-04-claude-three-profile-paused-inventory.md)
records exact pins, source delta and the separately approved one-job
observation. All three paused configurations matched their comparison shapes
on the refreshed binary. The owner accepted the three observed shapes for
offline preparation on 2026-12-05. The [offline provisioning design](2026-12-05-claude-offline-provisioning-controller.md)
proposes the installer derivative, phase evidence and private base custody;
its concrete new design and execution gates remain pending. No guest boot
or provisioning is authorized.

#### Proposed machine and firmware profile

Use the explicit `pc-q35-8.2` machine from the fingerprinted QEMU build in
both stages. Set `smm=on` and `cfi.pflash01.secure=on`. The second setting
protects variable-store flash through SMM. Pair the pinned read-only
`OVMF_CODE_4M.secboot.fd` with a private copy of the pinned
`OVMF_VARS_4M.ms.fd` for provisioning. The exact Ubuntu package's enrolled
Secure Boot descriptor specifies this template. Its code filename is a
symlink to the fingerprinted `secboot` binary. Qualification starts from a
fresh copy of the firmware variables produced by provisioning. Record the
derived digest and keep that original private.
[Ubuntu OVMF package](https://archive.ubuntu.com/ubuntu/pool/main/e/edk2/ovmf_2024.02-2ubuntu0.10_all.deb)
· [OVMF Secure Boot configuration](https://github.com/tianocore/edk2/blob/edk2-stable202402/OvmfPkg/README#secure-boot)

A bounded read of the pinned ISO found that its default EFI El Torito
image matches `efisys.bin`. The same ISO also includes
`efi/microsoft/boot/efisys_noprompt.bin` at 1,474,560 bytes with SHA-256
`e7eb523c4468ffd2853723b1646ac41f655716b0906b1d665d35b315bf223e96`.
Both images contain x64 loaders with a Windows Production PCA 2011
certificate chain. The stock variables template includes that CA in its
allow database and contains one SHA-256 entry, the empty-content digest,
in its forbidden database. These observations establish the packaged
inputs. The boot result under that policy remains untested.
[Microsoft boot-media guidance](https://support.microsoft.com/en-us/servicing/os/windows/2025/02/updating-windows-bootable-media-to-use-the-pca2023-signed-boot-manager)

For unattended provisioning, propose a private installer derivative
using the ISO's no-prompt EFI image as its El Torito entry. Require the
original ISO pin and verify the derivative's read-only installer contents
and boot entry before use. Keep the Windows image files and signed
executables byte-identical. Record the derivative digest and retain no
media after the run. Attach the answer-file image separately as read-only.
The first phase orders the installer before the scratch disk. On a
matched Setup reset, wait for QEMU exit before starting the disk-first
phase with the same private disk and variables. Bind the allowed phase
transitions to Setup evidence and a bounded restart allowance. Treat an
unexpected reset, signature rejection, or missing phase evidence as a
failed run.
[Windows UEFI ISO authoring](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/oscdimg-command-line-options)
· [QEMU boot order](https://www.qemu.org/docs/master/system/bootindex.html)
· [QEMU shutdown reasons](https://www.qemu.org/docs/master/interop/qemu-qmp-ref.html#enum-ShutdownCause)

Review the variables policy, installer derivation, and exact boot profiles
before implementation. Collect the initial QMP inventories with synthetic
disks while vCPUs stay paused. Review the two profiles' device and backend
inventories before a Windows boot. A machine alias or a newly observed
device list alone cannot establish the approved profile.

#### Observed paused device inventories — 2026-12-02

The owner authorized only the synthetic paused inventory check following
[#2696](https://github.com/Rambolarsen/orkworks/pull/2696).
One [Ubuntu 24.04 x64 inventory job](https://github.com/Rambolarsen/orkworks/actions/runs/46822795558/job/143260401860)
completed successfully using the [one-shot diagnostic revision](https://github.com/Rambolarsen/orkworks/blob/61ec0bd96386eed0d1c304b8508caf33ddedf935/.github/workflows/claude-paused-inventory.yml).
It matched the QEMU and OVMF package versions and the executable, Secure Boot
code and Microsoft-enrolled variables hashes above before launch. Runner
image `20261122.23.1`, kernel `7.0.0-1020-azure`, four host CPUs,
16,367,496 KiB RAM and 90,890,719,232 free bytes were observed. The
non-root controller opened KVM under the effective `kvm` group.

Two sequential instances used `pc-q35-8.2,smm=on`,
`cfi.pflash01.secure=on`, KVM, host CPU, 8 GiB RAM and four vCPUs.
The effective arguments read from each retained process matched its
constructed arguments, including `-S -nodefaults -nic none -display none
-monitor none -no-reboot`. Each used a private Unix QMP socket and file
COM1 sink. Each boot disk was a zero-filled sparse 64 MiB raw file; CD
images were zero-filled 2 MiB placeholders, not bootable ISOs. Both used
fresh copies of the pinned stock variables template, not provisioned
variables.

| Observed storage | Initial provisioning | Qualification |
| --- | --- | --- |
| Read-only firmware code | pflash0 | pflash0 |
| Private writable variables | pflash1 | pflash1 |
| Writable synthetic boot disk | ide.0, bootindex 2 | ide.0, bootindex 1 |
| Read-only synthetic installer | ide.1, bootindex 1 | absent |
| Read-only synthetic answer | ide.2, no explicit bootindex | absent |
| Read-only synthetic probe | absent | ide.1, no explicit bootindex |

QMP `query-block` matched all expected paths and access modes, with no
backing files. `query-named-block-nodes` showed ten and eight nodes
respectively, one raw and one file node per attached image. Both flash
devices reported `secure = true` in `info qtree`. The only character
backends were `compat_monitor0` (private QMP) and `serial0` (file).
Both `info network` replies were empty. Independent recounting of the
raw device rows reproduced the following complete multiset; the sole
difference was the extra provisioning CD drive.

| Device types (each has the indicated count) | Initial provisioning | Qualification |
| --- | ---: | ---: |
| ICH9-LPC, ICH9-SMB, VGA, fw_cfg_io, hpet, i8042, ich9-ahci, ide-hd, isa-pcspk, isa-serial | 1 each | 1 each |
| kvm-ioapic, kvm-pit, kvmclock, kvmvapic, mc146818rtc, mch, port92, ps2-kbd, ps2-mouse, q35-pcihost, vmmouse, vmport | 1 each | 1 each |
| cfi.pflash01, i8257, kvm-i8259 | 2 each | 2 each |
| smbus-eeprom | 8 | 8 |
| ide-cd | 2 | 1 |
| Total | 38 | 37 |

KVM reported present and enabled. Before and after enumeration, both
`query-status` replies were `prelaunch` with `running: false`. The
controller sent only observational QMP requests after negotiation, then
`quit` without releasing vCPUs. Both original processes exited with code
zero; the synthetic disks and variables retained their original SHA-256
digests and COM1 stayed empty. The job removed its scratch directory.

**Result at observation — paused inventory passed; profile approval was pending.** No NIC,
network backend, vsock or host-share device was observed. Review the full
inventory and backend configuration, including the machine's implicit
`fw_cfg_io`, `vmport` and `vmmouse` interfaces, before adopting an
allowlist. The observation must not approve itself. The disk-first
provisioning restart phase was not sampled separately. The check did not
run firmware instructions, verify Secure Boot enforcement, derive an
installer, provision Windows, run a guest canary, or launch Claude. The
measured free space is not a capacity guarantee for actual provisioning.
Recheck the exact final profile, derived media and variables on the
authorized runner. Windows provisioning, qualification boot and native
Claude execution remain separately gated.

#### Qualification profile preparation

The qualification candidate retains the 37-device multiset above. QEMU's
`fw_cfg_io` supplies firmware configuration; `vmport` enables the emulated
compatibility I/O interface used by `vmmouse`. Keep the observed implicit
devices for this pinned candidate, with no explicit file-backed firmware
configuration or added shared-device/backend arguments. The retained-process
argument comparison and the live device/backend observations establish the
candidate's configured boundaries, alongside the separate network witnesses.
[QEMU 8.2.2 options](https://github.com/qemu/qemu/blob/v8.2.2/qemu-options.hx#L67-L69)
? [Firmware configuration](https://www.qemu.org/docs/master/specs/fw_cfg.html)

The offline verifier now constructs the measured qualification command
with the explicit machine and secure-flash setting. It also compares the
two secure flash observations, the four attached raw media, eight raw/file
nodes and two character backends against that command at boot and teardown.
The QMP serial observation identifies a file backend; the retained argv
binds its path to the private COM1 sink. Generated flash node names may
vary, and the attached raw node must have a corresponding named node.
An unexpected attachment, access mode, backing chain, node identity or
character backend yields unavailable even when device counts match.

The device multiset is an independently reviewed run-packet input (see the
owner decision below).
These local checks use fabricated QMP replies shaped from the paused
receipt, so they prepare the qualification verifier. The exact
provisioning profiles, disk-first inventory, installer derivative and
installed base image still require evidence before the guest run.

#### Independent archived-inventory review — 2026-12-04

A fresh offline review used the [original inventory job](https://github.com/Rambolarsen/orkworks/actions/runs/46822795558/job/143260401860)
and its [exact diagnostic source](https://github.com/Rambolarsen/orkworks/blob/61ec0bd96386eed0d1c304b8508caf33ddedf935/.github/workflows/claude-paused-inventory.yml),
not just the summarized receipt or the fabricated Python fixtures. The local
copy of the job log had SHA-256
`52e4534138eeced613ae8161e9b6ba78e1ea7a43ce0c50b3b21b8ce60d394ae2`.
Recounting the raw `QTREE` rows matched the published multiset exactly for
both profiles (38 and 37 devices). The logged effective qualification argv
matched the current command builder byte for byte; replaying the archived
QMP responses through the current inventory parser and verifier passed using
the independently recounted candidate devices. This is a compatibility check
with historical observations, not an approval or live isolation check.

| Boundary reviewed | Archived observation | Proposed disposition |
| --- | --- | --- |
| Machine and implicit devices | Pinned q35/KVM profile, complete counts above, including firmware configuration, mouse compatibility, clocks, interrupt controllers, DMA and eight EEPROMs | Retain exactly this machine-generated multiset; do not infer that every emulated interface is absent or harmless. |
| Firmware configuration and compatibility I/O | One `fw_cfg_io`, one `vmport`, one `vmmouse`; no explicit external firmware item or added communication device in argv | Accept only the observed implicit interfaces for this profile; no additional file-backed firmware configuration, shared-device or remote-display configuration. |
| Storage and secure flash | Two secure flash devices. Initial provisioning: five raw attachments and ten raw/file nodes; qualification: four and eight. All reported backing depths zero; code and CD media read-only, boot and variables writable. Attached raw node identities agree with named nodes. | Allow only the staged roles and access modes above, bound to private scratch or the pinned firmware. Generated flash node names are not stable identifiers. |
| Host and guest channels | Empty network inventory in both instances. Exactly two open character backends: private Unix QMP and file COM1. Effective argv specifies no display server, NIC, host share or additional backend. | QMP is controller-only; COM1 is bounded guest output, not a terminal or host command channel. No general-purpose guest/host data exchange or external network backend is authorized. |
| Lifecycle | KVM present and enabled, both status checks `prelaunch`/not running, clean exit, unchanged synthetic media and empty COM1 | Evidence applies only to these paused instances; no observations of running firmware, Windows or teardown after a boot. |

The review supports proposing the 37-device qualification multiset together
with the exact measured command and backend constraints for owner adoption.
It also supports the 38-device inventory as the **initial installer-first**
provisioning candidate only. The disk-first provisioning restart profile is
not qualified: changing boot order is a separate effective configuration even
if the device counts remain unchanged. Require its own paused inventory and
review before approving a provisioning controller or any provisioning boot.

These are configured-channel constraints for a disposable, cooperative test,
not a claim of a hardened hypervisor, absence of side channels, or containment
of arbitrary hostile guest code. Firmware configuration is guest-visible
machine data ([QEMU firmware configuration](https://www.qemu.org/docs/master/specs/fw_cfg.html));
the observed implicit compatibility devices remain part of the trusted
virtualization boundary. A trusted, fingerprinted host, QEMU/KVM and firmware,
private staged media and no real credentials remain prerequisites. The
archived receipt does not establish the content of all firmware configuration
items, Secure Boot enforcement or the absence of host-side defects.

The verifier checks the supplied evidence, not the provenance of live handles,
filesystem identity, input digests or process settlement. In particular, its
qualification backend check is not a provisioning verifier, and matching
counts alone neither binds the disk roles nor verifies the controller owns
the observations. The proposed controller must retain process/QMP ownership,
verify the actual staged inputs and host capacity, check the full approved
configuration before release and at teardown, and collect the independent
canary and Windows witnesses specified below. Missing or changed evidence
leaves the result unavailable. No new code, media, guest or native invocation
was needed for this review.

**Owner decision — approved 2026-12-04 for further offline preparation only.**
In response to the explicit adoption request in the review conversation for
[PR #2931](https://github.com/Rambolarsen/orkworks/pull/2931), the owner replied
“approved.” The reviewed initial and qualification shapes may serve as
expected configuration inputs, not as permission to release vCPUs. The disk-first profile, installer derivative,
installed base and final run packet remain unresolved. Separate express
approval is required for provisioning, qualification boot and native Claude
execution; the structured review design review in #2570 remained open at this point.

The [separate disk-first paused-inventory packet](2026-12-04-claude-disk-first-paused-inventory.md)
records the narrow approved diagnostic and its single attempt. The host
pin gate rejected the newer QEMU package before QEMU launch; the restart
inventory remains unavailable. A new toolchain assessment and separately
approved diagnostic are required. No guest boot is authorized.

#### Qualification evidence

The qualification controller would start one guest with the merged
`-nic none` profile and retain the original QEMU process and private QMP
connection. Use a fresh scratch copy of the pinned disk and firmware
variables. Bind the independent canary to one explicit private IPv4
interface before generating the read-only probe ISO, so the staged
challenge and destination match the live listener. Inspect effective
arguments and the approved device counts before releasing the paused guest
and again before teardown. Read effective arguments from the retained
process. Compare device counts against a reviewed inventory for the pinned
machine and firmware. A newly observed inventory cannot approve
itself. Require an empty network-backend inventory at both phases.

The matched COM1 receipt must show the expected Windows build, a successful
loopback exchange, zero active non-loopback adapters and routes, and an
unreachable canary. The live host canary must pass both positive controls
and count zero other connections. Keep listening until the retained guest
process exits, then take the final canary observation and remove scratch
media. Treat an unexpected
reboot, device drift, missing receipt, deadline, or unsettled exit as a
failed preflight. Keep a redacted receipt with input digests, the matched
boot observations, and the teardown result. The qualification allowance
would be one boot, ten minutes through the receipt, and 60 seconds for
teardown, with no reruns.

**Disposition — Investigate.** The ISO bytes and source image are pinned.
A host-only run measured runner capacity, KVM access, and toolchain
fingerprints. The machine, variables template, and installer boot image
are proposed for review. The initial paused inventories are observed and their configured-channel
boundary is approved for offline preparation only. The disk-first inventory,
installed image, and capacity recheck on the selected provisioning runner
remain pending. Dependencies **4**
and uncertainty **4**
reflect those unresolved inputs. Blast radius **1**, state change **2**,
and reversibility **2** apply to the proposed disposable runner and
private scratch with a bounded process owner. Review the separate offline
provisioning profile and controller before authorizing their execution.

## Product design acceptance — 2026-12-10

The owner accepted the [structured review direction](../specs/2026-12-01-claude-structured-review-design.md#scoped-owner-acceptance--2026-12-10)
for further qualification. This supersedes only the pending product design
review, not the guest, provisioning, exact input, permission, evidence or
execution gates in this plan. The six-launch proposal is still unapproved for
execution. Reuse existing offline evidence and resolve the outstanding
preflight prerequisites before presenting an exact frozen run packet for a
separate owner decision. No provider, provisioning, guest boot, native
launch, production wiring or activation follows from the design acceptance.
