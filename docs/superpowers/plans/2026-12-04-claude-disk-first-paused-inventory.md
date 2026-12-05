---
type: Qualification Plan
title: Paused disk-first provisioning restart inventory
description: Proposed one-shot synthetic QEMU diagnostic, exact source delta and evidence admission checks for the unmeasured restart configuration in issue 2570.
tags: [orkworks, claude, review, qualification, windows]
status: draft
workflow_status: attempted-host-pin-refusal
---

# Paused disk-first provisioning restart inventory

**Goal:** Obtain independently reviewable paused device/backend evidence for
one disk-first provisioning restart configuration, without executing firmware,
Windows, a coding harness or a model request. This is preparation for
[#2570](https://github.com/Rambolarsen/orkworks/issues/2570), within the
[Windows loopback trial plan](2026-12-01-claude-structured-review-windows-trial.md#independent-archived-inventory-review--2026-12-04).
The owner adopted the two previously observed profiles for offline preparation
only in [#2931](https://github.com/Rambolarsen/orkworks/pull/2931). The disk-first
restart was not observed and is not approved. This packet is an inert proposal,
not an active GitHub workflow or execution authorization by itself. The
separately authorized attempt and its refusal are recorded below.

## Proposed profile and receipt

Reuse the initial installer-first profile rather than the installed-image
qualification profile. Keep the installer and answer media attached read-only:
Windows Setup may need them across restarts; their retention is a proposed
configuration, not evidence that Setup requires or accepts it. Only exchange
the explicit boot priorities. Do not substitute the qualification probe ISO.

| Input or observation | Previous installer-first | Proposed disk-first restart |
| --- | --- | --- |
| Writable synthetic `boot.raw`, `ide.0` | Priority 2 | Priority 1 |
| Read-only synthetic `installer.iso`, `ide.1` | Priority 1 | Priority 2 |
| Read-only synthetic `answer.iso`, `ide.2` | No explicit priority | Unchanged |
| Firmware code and private variables | Pinned code, secure flash and stock variables copy | Unchanged |
| Expected device multiset | 38 complete device rows | Same 38 rows, hypothesis only |
| Expected storage nodes | Five raw attachments, ten raw/file nodes, zero backing depth | Same roles, access and node associations |
| Expected character/network observations | Private Unix QMP, file COM1, empty network inventory | Unchanged |

The [original paused receipt](https://github.com/Rambolarsen/orkworks/actions/runs/46822795558/job/143260401860)
is the comparison evidence. Use the exact machine, security settings,
resource allocation, package versions and three host-input hashes already
pinned in its source. No change to `fw_cfg_io`, `vmport`, `vmmouse` or other
implicit devices is proposed. The 64 MiB sparse boot disk and two 2 MiB
placeholder CD images are synthetic; the variables are a fresh copy of the
pinned stock template rather than variables modified by Setup. The receipt
would not establish actual firmware boot order, Setup reset behavior or a
valid bootable installed disk. It tests the configured attachment/priority
shape only.

## Exact candidate delta (not deployed)

The source is the [historical one-shot workflow](https://github.com/Rambolarsen/orkworks/blob/61ec0bd96386eed0d1c304b8508caf33ddedf935/.github/workflows/claude-paused-inventory.yml)
at commit `61ec0bd96386eed0d1c304b8508caf33ddedf935`, not the current main
workflow tree. Its UTF-8 file SHA-256 is
`b40e3560408f806f1d63c6dcc4b0c8b50f33640f6d41e8b08fcaf17687d0faa3`.
Apply only the following unified diff to those original bytes. The candidate
file SHA-256 is
`98baafe96555b532606d4651f856922d845ef648922f2d9aa5a43ff3ced0d267`.
The trigger branch name is separate from this documentation branch and the
previous diagnostic. Do not create or push it as part of preparation.

```diff
--- a/.github/workflows/claude-paused-inventory.yml
+++ b/.github/workflows/claude-paused-inventory.yml
@@ -1 +1 @@
-name: Claude paused device inventory
+name: Claude paused disk-first restart inventory
@@ -5 +5 @@
-    branches: [claude-paused-inventory-2570]
+    branches: [claude-paused-restart-run-2570]
@@ -102 +102 @@
-                      device += ",bootindex=" + ("2" if profile == "provisioning" else "1")
+                      device += ",bootindex=1"
@@ -104 +104 @@
-                      device += ",bootindex=1"
+                      device += ",bootindex=2"
@@ -196,2 +196 @@
-          observe("provisioning", ["installer", "answer"])
-          observe("qualification", ["probe"])
+          observe("provisioning-restart", ["installer", "answer"])
```

The locally reconstructed candidate passed YAML parsing, `bash -n` for each
shell step and Python AST parsing of the embedded controller; inspection
confirmed exactly one `observe` invocation with the restart media roles.
Applying the diff extracted from this document to the historical file in
temporary scratch reproduced the candidate hash. Evaluating only its pure
argument-building statements against the archived installer-first paths
produced exactly the two intended priority changes; no controller, QEMU
process or workflow was executed. The host-pin step, empty
workflow-token permissions, `ubuntu-24.04` runner, eight-minute job bound,
non-root KVM-only controller identity, private scratch, process ownership,
QMP request/response bounds, and teardown logic are unchanged from the
previous run. No active workflow is present in this documentation change.

## Admission and review sequence

- [x] Owner reviews the proposed delta and explicitly authorizes **one**
  synthetic paused diagnostic job, no reruns. Record the decision separately
  from the existing offline-preparation approval.
- [x] After approval, reconstruct the exact candidate in an owned, separate
  one-shot checkout; verify the base and candidate file hashes, syntax and
  exact delta again. Check the chosen trigger branch is unused and review
  workflows on the chosen base for unintended push-triggered work. Do not
  merge the one-shot workflow into `main`; any changed bytes, trigger, runner,
  launch allowance or pin require renewed scoped review before the push.
- [x] Only then push the pinned diagnostic to its narrow trigger, identify
  exactly one matching job by branch, revision and workflow, and observe its
  completion. No retries on drift, timeout, ambiguity or failed cleanup.
  The candidate checks current host architecture, toolchain fingerprints
  and KVM availability and records scratch capacity before launch. The
  capacity observation is not an installed-image capacity qualification.
  Reject mismatch before interpreting an inventory.
- [ ] Confirm the original process effective arguments match the candidate;
  retain raw `QTREE`, `NETWORK`, `COUNTS`, `BLOCKS`, `NODES`, `CHARS` and KVM
  observations, `STATUS_BEFORE` and `STATUS_AFTER`, and exit evidence in the
  exact run log. Both status observations must be `prelaunch` and not running.
  Only the existing observational QMP requests, negotiation and `quit` are
  permitted; no CPU release, media mutation, hotplug or monitor shell action.
  Require process exit zero, unchanged synthetic media and variables (the
  controller checks their before/after digests), empty COM1 and scratch
  teardown. A missing check or unexpected observation leaves the result
  unavailable; a successful job alone is insufficient.
- [ ] Independently recount device rows and compare the complete multiset to
  the owner-adopted installer-first inventory. Compare effective argv
  after normalizing only per-run private paths and the two stated priorities;
  check secure flash, each attached raw/file node and access mode, no backing
  chain, character endpoints and empty network inventory. Generated flash
  node names may differ. The existing Python verifier is qualification-only,
  not a restart verifier. Do not use the observed list as its own expected
  allowlist. Record the exact job URL, source revision and discrepancies even
  when the expected device count is reproduced.
- [ ] Present the receipt and independent review to the owner for adoption of
  the separately observed restart candidate. Preserve a failed or incomplete
  receipt as unavailable rather than changing the expectation or relaunching.
  Remove only the owned one-shot branch after retaining the evidence. The
  actual installer derivative, provisioned disk/variables, phase transition
  controller, provisioning run, qualification boot and native Claude trial
  remain separate deliverables and approval gates.

## Proposal review disposition

**Was ready for scoped paused-diagnostic authorization, not for unapproved
execution.** Reviewing the historical workflow and exact candidate delta
resolves the risk of attaching qualification media or starting both original
profiles. The separate trigger and inert patch avoid launching an unapproved
job from this docs PR. The firmware fallback behavior and Setup restart
requirements are not established by a paused command; preserve those as
open inputs to the later provisioning design. Any extra firmware or channels,
backend drift or replay without the retained-process evidence is a refusal,
not an alternative route. Current runner capacity and exact package availability
are unknown until that job performs its own preflight.

| Risk dimension | Rating | Basis |
| --- | ---: | --- |
| Dependencies | 3 | One hosted runner, pinned packages and KVM; availability must be rechecked. |
| Blast radius | 1 | One disposable job, private synthetic scratch, no guest execution. |
| State change | 2 | A future one-shot branch/job and temporary host resources only. |
| Reversibility | 2 | Retained process cleanup and job teardown; missing settlement is unavailable. |
| Uncertainty | 3 | Restart candidate is unmeasured; expected device counts are a hypothesis. |

No guest lifecycle, structured review interface, installation media or product
behavior is modified by this packet. The parent design review remains open.

## Authorized attempt and result — 2026-12-04

**Owner decision:** The owner replied “keep going” to the explicit request in
[PR #2943](https://github.com/Rambolarsen/orkworks/pull/2943) to execute the
exact proposed single paused diagnostic. This authorized one job, no reruns
and no vCPU release. The candidate file bytes matched the SHA-256 above;
the reviewed base was `63b896bb9c8be3ff07cd99c3965beb1960811c39`.
Review of the base workflow triggers found no other workflow matching the
one-shot branch and path. The branch was unused before the create-only push.

| Evidence | Observed result |
| --- | --- |
| Exact diagnostic source | [Commit `dbff9bc1be692da184b04c6ba3fc02269ee2592d`](https://github.com/Rambolarsen/orkworks/blob/dbff9bc1be692da184b04c6ba3fc02269ee2592d/.github/workflows/claude-paused-inventory.yml); only the approved workflow added to the selected base. |
| Hosted attempt | [Run 47396118797, job 145261967122, attempt 1](https://github.com/Rambolarsen/orkworks/actions/runs/47396118797/job/145261967122), one push-triggered `inventory` job. Failed in 16 seconds. |
| Runner | `ubuntu24`, image `20261129.29.1`, kernel `7.0.0-1020-azure`. |
| QEMU package versions | `qemu-system-x86`, `qemu-system-common` and `qemu-system-data` all `1:8.2.2+ds-0ubuntu1.20`; expected QEMU `1:8.2.2+ds-0ubuntu1.18`. |
| OVMF version | `2024.02-2ubuntu0.10`, matching the package version pin; file digests were not reached. |
| Failure step | `Pin host inputs`, exit code 1 after the package listing and the first, mismatching QEMU version assertion. |
| Observation step | Skipped by Actions; the retained historical step label says “both profiles,” but the exact candidate has only one observation call. No QEMU process, media preparation, QMP inventory or guest receipt. |

The exact-job evidence helper corroborated attempt, head, failed pin step
and skipped observation step. Its sole annotation reported exit code 1.
The shell log download was blocked on the redirected storage host; the
separately authorized GitHub connector retrieved the exact job log, including
the actual package versions above. The strict version assertion stopped the
job before executable and firmware digest verification, scratch capacity
measurement, KVM access, or entry into the QEMU controller. Do not infer a
hash match or device inventory from the unchanged reported OVMF package
version. No retries were requested or performed.

**Disposition — unavailable (host pin drift).** The single diagnostic job
was consumed, with zero QEMU launches and no guest boot. The disk-first
restart remains unobserved and unqualified. Neither the previously adopted
inventories nor the predicted 38-device count constitute approval for this
new QEMU package. Preserve the version gate; do not relax it or silently
substitute a newer executable. A future host-only fingerprint assessment
for the installed QEMU/OVMF build and a separately reviewed profile baseline
are prerequisites to proposing a new paused run budget. Actual provisioning,
qualification boot and native Claude execution remain separately gated.

The [subsequent host-only refresh](2026-12-01-claude-structured-review-windows-trial.md#host-only-fingerprint-refresh--2026-12-04)
measured the changed QEMU executable and all three unchanged OVMF hashes.
It supports a proposed new toolchain candidate, not a restart inventory
result or a rerun authorization. Any later paused diagnostic must separately
re-establish the installer-first and qualification observations on the changed
binary as well as the disk-first configuration.

The [subsequent three-profile paused observation](2026-12-04-claude-three-profile-paused-inventory.md#authorized-observation-and-independent-review--2026-12-04)
re-observed all three shapes under the refreshed toolchain in one separately
authorized job; the independent review matched the expected configured
channels. The owner subsequently adopted those three refreshed shapes for
offline preparation only on 2026-12-05. This later receipt does not turn the
original failed admission attempt into a pass.
