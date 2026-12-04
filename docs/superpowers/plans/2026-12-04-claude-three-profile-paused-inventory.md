---
type: Qualification Plan
title: Refreshed three-profile paused inventory
description: Proposed exact synthetic paused diagnostic for the newly measured QEMU build, with independent comparison and an explicit one-job approval gate.
tags: [orkworks, claude, review, qualification, windows]
status: draft
workflow_status: proposed-for-scoped-owner-review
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

- [ ] Owner approves the exact candidate hash, one job and the maximum three
  sequential synthetic paused instances with no vCPU release or reruns.
  Record this separately from adoption of the host fingerprints.
- [ ] Reconstruct the candidate from the exact source and delta in a separate
  owned one-shot checkout; verify both hashes, syntax, all three calls and
  exact arguments. Verify the trigger branch is unused and no other push
  workflow on the selected base would be activated. Any material change to
  these bytes, pins, profile configuration, runner or allowance needs renewed
  scoped review. Do not merge the runnable diagnostic into `main`.
- [ ] After approval, trigger once and identify exactly one matching job and
  attempt by branch, revision and workflow. At admission require the three
  QEMU package versions, OVMF package version and four file digests; record
  actual runner image, kernel, CPUs, memory, free capacity and KVM access.
  These are host readiness checks for the synthetic diagnostic, not capacity
  approval for Windows provisioning. A mismatch or incomplete pin step
  refuses launch; no automatic retries or fallback toolchain.
- [ ] For every profile require a distinct retained process, exact effective
  argv, KVM present/enabled, raw `QTREE`, `NETWORK`, `COUNTS`, `BLOCKS`,
  `NODES`, `CHARS` plus both `STATUS_BEFORE` and `STATUS_AFTER` recording
  `prelaunch` and `running: false`. The existing controller issues only
  its observational QMP requests, negotiation and `quit`. Record clean exit,
  unchanged media/variables via the controller digest assertion, empty COM1,
  and scratch cleanup. Missing, malformed or partial evidence is unavailable.
- [ ] Independently recount full `QTREE` rows against the archived approved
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

## Review disposition

**Ready for scoped owner review, not execution.** A three-profile packet is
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
