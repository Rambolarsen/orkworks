---
type: Qualification Plan
title: Refreshed three-profile paused inventory
description: Proposed exact synthetic paused diagnostic for the newly measured QEMU build, with independent comparison and an explicit one-job approval gate.
tags: [orkworks, claude, review, qualification, windows]
status: draft
workflow_status: adopted-for-offline-preparation
---

# Refreshed three-profile paused inventory

**Goal:** Re-observe the three configured-channel candidates against the
refreshed host toolchain, without executing firmware, Windows or a native
coding harness. [#2570](https://github.com/Rambolarsen/orkworks/issues/2570)
remains a written design task. The [host refresh](2026-12-01-claude-structured-review-windows-trial.md#host-only-fingerprint-refresh--2026-12-04)
measured QEMU `1:8.2.2+ds-0ubuntu1.20` and all three unchanged OVMF file
hashes. The owner replied “keep going” to the explicit recommendation to
adopt this refreshed toolchain for offline preparation and prepare the
three-profile packet. That adoption does not authorize executing this
packet; the new QEMU binary has no approved device inventory. The earlier
[one-job attempt](2026-12-04-claude-disk-first-paused-inventory.md#authorized-attempt-and-result--2026-12-04)
remains consumed and unavailable.

## Bounded candidate

One fresh `ubuntu-24.04` x64 hosted job, eight-minute job timeout, at most
three sequential paused QEMU instances, no reruns. Each instance has its own
private scratch with a fresh stock variables copy and zero-filled synthetic
64 MiB sparse disk and 2 MiB placeholder CDs. The disk-first observation is
an independent configuration specimen, not a Setup restart or a transition
using previously modified media. The existing controller retains the new
process and private QMP stream, sets the no-NIC, no-display and no-reboot
profile, and never releases vCPUs. Wait for clean exit and unchanged media
before advancing to the next instance. Abort the remaining calls on a
controller assertion or exception. Keep partial evidence unavailable rather
than relaunching.

| Profile (in order) | `boot.raw` at `ide.0` | Read-only media | Expected device rows and block topology |
| --- | --- | --- | --- |
| Installer-first (`provisioning`) | Boot priority 2 | Installer at `ide.1`, priority 1; answer at `ide.2`, no explicit priority | 38, two secure flash devices, five raw attachments and ten raw/file nodes |
| Disk-first (`provisioning-restart`) | Boot priority 1 | Installer at `ide.1`, priority 2; answer unchanged | Same 38 and five/ten topology, hypothesis only |
| Qualification (`qualification`) | Boot priority 1 | Probe at `ide.1`, no explicit priority | 37, two secure flash devices, four raw attachments and eight raw/file nodes |

Always use the exact `pc-q35-8.2` configuration and host resources from the
original paused run. Require the same private writable variables, read-only
firmware code and no additional backends. The names and expected multisets
are comparison inputs, not allowed-device approval for the new binary. An
observed difference, including an implicit device change, cannot be accepted
merely because the machine name stayed the same. Running firmware and Setup
behavior, actual boot order and installed image qualification are outside
this packet.

## Exact source delta (inert)

Start from the [original two-profile workflow](https://github.com/Rambolarsen/orkworks/blob/61ec0bd96386eed0d1c304b8508caf33ddedf935/.github/workflows/claude-paused-inventory.yml),
commit `61ec0bd96386eed0d1c304b8508caf33ddedf935`. Its source SHA-256 is
`b40e3560408f806f1d63c6dcc4b0c8b50f33640f6d41e8b08fcaf17687d0faa3`.
The following zero-context unified diff creates the exact proposed candidate,
SHA-256 `290d4c132dec023cb7fc65f5710dd2f517f8962cf9f5103535506757be34d989`.
Update the package assertion for all three QEMU packages and the executable
hash, add the hash check for the ordinary variables template, and retain
both existing firmware pins. The pin check must finish before entering the
controller; no relaxation or replacement-at-runtime is permitted. The
proposed one-shot trigger is separate from this documentation branch. Do
not create or push it as part of offline preparation.

```diff
--- a/.github/workflows/claude-paused-inventory.yml
+++ b/.github/workflows/claude-paused-inventory.yml
@@ -1 +1 @@
-name: Claude paused device inventory
+name: Claude refreshed three-profile paused inventory
@@ -5 +5 @@
-    branches: [claude-paused-inventory-2570]
+    branches: [claude-paused-refresh-run-2570]
@@ -26 +26,3 @@
-          test "$(dpkg-query -W -f='${Version}' qemu-system-x86)" = "1:8.2.2+ds-0ubuntu1.18"
+          for package in qemu-system-x86 qemu-system-common qemu-system-data; do
+            test "$(dpkg-query -W -f='${Version}' "$package")" = "1:8.2.2+ds-0ubuntu1.20"
+          done
@@ -29 +31 @@
-          8a35ccba41582fc6c38b9df85fc9e35fa1d42f414d2d7d8090ee9b2f5e7c0854  /usr/bin/qemu-system-x86_64
+          774bfda7b6e41beece5b3abff3568b08b268e0df126eb3b301c1d533a25f2510  /usr/bin/qemu-system-x86_64
@@ -30,0 +33 @@
+          5d2ac383371b408398accee7ec27c8c09ea5b74a0de0ceea6513388b15be5d1e  /usr/share/OVMF/OVMF_VARS_4M.fd
@@ -38 +41 @@
-      - name: Observe both profiles without releasing vCPUs
+      - name: Observe three profiles without releasing vCPUs
@@ -104 +107 @@
-                      device += ",bootindex=1"
+                      device += ",bootindex=" + ("1" if profile == "provisioning" else "2")
@@ -196,0 +200 @@
+          observe("provisioning-restart", ["installer", "answer"])
```

Offline source reconstruction passed YAML parsing, shell syntax checks and
Python AST parsing. Inspection found exactly three top-level observation
calls and unchanged process/QMP ownership and pause checks. Evaluating only
pure argument-building statements produced byte-for-byte equal vectors to
the archival installer-first and qualification vectors when supplied their
private paths. The restart vector matches the installer-first vector except
for the two explicit priorities. No workflow, controller, QEMU or guest was
launched to verify this proposal. The sole new runtime evidence remains the
host-only fingerprint receipt.

## Admission and review checks

- [x] Owner approves the exact candidate hash, one job and the maximum three
  sequential synthetic paused instances with no vCPU release or reruns.
  Record this separately from adoption of the host fingerprints.
- [x] Reconstruct the candidate from the exact source and delta in a separate
  owned one-shot checkout; verify both hashes, syntax, all three calls and
  exact arguments. Verify the trigger branch is unused and no other push
  workflow on the selected base would be activated. Any material change to
  these bytes, pins, profile configuration, runner or allowance needs renewed
  scoped review. Do not merge the runnable diagnostic into `main`.
- [x] After approval, trigger once and identify exactly one matching job and
  attempt by branch, revision and workflow. At admission require the three
  QEMU package versions, OVMF package version and four file digests; record
  actual runner image, kernel, CPUs, memory, free capacity and KVM access.
  These are host readiness checks for the synthetic diagnostic, not capacity
  approval for Windows provisioning. A mismatch or incomplete pin step
  refuses launch; no automatic retries or fallback toolchain.
- [x] For every profile require a distinct retained process, exact effective
  argv, KVM present/enabled, raw `QTREE`, `NETWORK`, `COUNTS`, `BLOCKS`,
  `NODES`, `CHARS` plus both `STATUS_BEFORE` and `STATUS_AFTER` recording
  `prelaunch` and `running: false`. The existing controller issues only
  its observational QMP requests, negotiation and `quit`. Record clean exit,
  unchanged media/variables via the controller digest assertion, empty COM1,
  and scratch cleanup. Missing, malformed or partial evidence is unavailable.
- [x] Independently recount full `QTREE` rows against the archived approved
  per-profile multisets, using installer-first as the comparison for the
  restart hypothesis. Compare each attachment and node identity/access,
  zero backing depth, both secure flash properties, the two character
  backends and empty network inventory. Normalize only private paths and
  generated flash node names; compare the separately specified priorities.
  The qualification-only Python verifier may replay the qualification
  receipt, not the two provisioning profiles. Do not treat a successful
  workflow or matching count as an approved inventory. Any additional
  configuration/backend or other discrepancy remains unresolved regardless
  of the job result.
- [ ] Retain exact run/job link, source revision and host fingerprints,
  document raw evidence or a precise evidence gap, and remove only the
  owned one-shot branch/worktree after evidence custody. Present the three
  observations for separate owner adoption. Actual installer derivative,
  installed base, provisioning controller, provisioning, qualification boot
  and native Claude execution remain separate gates.

## Proposal review disposition

**Was ready for scoped owner review, not unapproved execution.** A three-profile packet is
needed because measuring the missing restart alone would leave the two
previously approved profiles tied to the old executable. Reusing the exact
controller minimizes the review surface; strict package and digest checks
avoid silently choosing an updated build. The offline argv comparison
shows configuration continuity but says nothing about effective devices
on the new binary. Fresh, synthetic scratch isolates the measurement from
actual Setup state; it cannot establish firmware behavior. No approval is
inferred from the new device observation itself.

| Risk dimension | Rating | Basis |
| --- | ---: | --- |
| Dependencies | 3 | Hosted runner, exact pinned packages, KVM and private scratch. Recheck on selected job. |
| Blast radius | 1 | One disposable job, paused synthetic instances, no guest execution. |
| State change | 2 | One future temporary branch/job; sequential temporary process and media lifecycles. |
| Reversibility | 2 | Retained-handle cleanup and scratch reset; incomplete settlement remains unavailable. |
| Uncertainty | 3 | New binary unobserved; device counts and backend match are hypotheses. |

The host-only evidence is durable; all guest-related gates remain intact.

## Authorized observation and independent review — 2026-12-04

**Owner decision:** The owner replied “keep going” to the explicit request
in [PR #2965](https://github.com/Rambolarsen/orkworks/pull/2965) to run the
exact one-job candidate with at most three sequential paused synthetic
instances, no vCPU release and no reruns. The reviewed source SHA-256 above
was reconstructed and rechecked before the single create-only push. The
selected base was `5f9ec5e06f83f9cddd56a2f34ff1ac1bd40b9f25`; inspection
found no other matching push-triggered workflow. The trigger branch was
unused before the push.

The [exact diagnostic](https://github.com/Rambolarsen/orkworks/blob/f422ebe57405a13e8e7484ad44dcd583a2a34011/.github/workflows/claude-paused-inventory.yml)
ran once in [run 47426084933, job 145366839365, attempt 1](https://github.com/Rambolarsen/orkworks/actions/runs/47426084933/job/145366839365).
The exact-job evidence helper reported success of both pin and observation
steps, and the authorized GitHub connector returned the decoded job log.
The job completed in 41 seconds. Runner image `20261129.29.1`, kernel
`7.0.0-1018-aws`, four CPUs, 16,078,396 KiB RAM and 94,544,547,840 bytes
free on the root filesystem were observed. All three QEMU package versions
matched `1:8.2.2+ds-0ubuntu1.20`; OVMF matched `2024.02-2ubuntu0.10`.
All four file hashes passed. The non-root UID 1001 with effective KVM group
993 opened `/dev/kvm`. These are sampled host observations, not a capacity
qualification for the installed image.

| Observed property | Installer-first | Disk-first restart | Qualification |
| --- | ---: | ---: | ---: |
| Full device multiset, independently recounted | 38 | 38 | 37 |
| Attached raw media | 5 | 5 | 4 |
| Named raw/file nodes | 10 | 10 | 8 |
| Secure flash devices | 2 | 2 | 2 |
| Character backends | 2 | 2 | 2 |
| Network backend rows | 0 | 0 | 0 |
| Status before and after | `prelaunch`, not running | `prelaunch`, not running | `prelaunch`, not running |
| Retained process exit | 0 | 0 | 0 |

The locally extracted profile spans (including timestamps, raw QMP evidence
and exit statements) had SHA-256
`9d0251a1c8b7629ce04f0aa79b395e230bf94673495d245f1407207a925d7718`;
this is not a hash of the full job log. Independent comparison against the
[original archive](https://github.com/Rambolarsen/orkworks/actions/runs/46822795558/job/143260401860)
confirmed the following:

- The full `QTREE` text for each refreshed profile matched its corresponding
  archived comparison after normalizing only private paths. The disk-first
  comparison was the installer-first tree. Every raw device-row recount
  matched the logged `COUNTS` and the archived complete multiset; the new
  binary did not add a device type or change a count in these observations.
- Effective argv matched the archived installer-first and qualification
  vectors after private-path normalization. Disk-first differed from
  installer-first only in the two expected boot priorities. This binds the
  configured priorities, not actual UEFI boot order.
- Two secure flash properties, attached media roles and `qdev` identities,
  raw/file path and access pairs, zero backing depth and attached-raw-node
  identity all matched. Generated firmware node names may differ; the
  explicitly named boot and CD nodes matched their role names. Both
  character backends were open: private QMP and file COM1. Network replies
  were empty. The current qualification-only verifier replayed the actual
  qualification QMP responses against the archival comparison multiset and
  passed; the two provisioning profiles were checked independently rather
  than forced through the qualification verifier.
- All three distinct scratch paths, KVM present/enabled observations, both
  prelaunch states and zero exits were present in order. Each controller
  asserted unchanged synthetic disk and variables digests and empty COM1.
  The existing scratch cleanup trap and hosted job teardown completed;
  the receipt does not independently enumerate the removed filesystem paths.

**Review disposition at observation — matched; owner adoption was pending.**
The complete observed device and backend configuration of all three
profiles on the newly fingerprinted toolchain is suitable for proposing
an offline-preparation allowlist, subject to owner adoption. These are
configured-channel observations of synthetic paused instances, not proof of
runtime isolation, firmware execution, Setup transition behavior or a
bootable base. The single job allowance is consumed; no rerun, provisioning,
qualification boot, native Claude execution or model-provider request
occurred. The provisioning controller, private installer derivative and
resulting installed base/phase evidence remain separate unresolved
deliverables. Actual provisioning, qualification boot and native execution
require their own approvals. A new input or profile
drift requires renewed scoped review.

**Owner decision — adopted for offline preparation on 2026-12-05.** The
owner replied “keep going” to the recommendation following #2965 to adopt
all three observed configurations and prepare installer/provisioning work.
The [offline provisioning design](2026-12-05-claude-offline-provisioning-controller.md)
requires separate review of its new media/controller choices. Actual
provisioning, qualification boot and native Claude execution are not approved.
