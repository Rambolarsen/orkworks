---
type: Validation Evidence
title: Structured Claude review offline preflight
description: Synthetic loopback and evidence refusal checks, plus Windows cleanup observations from the existing harmless process-ownership suite.
tags: [orkworks, claude, review, qualification, windows]
status: stable
---

# Structured Claude review offline preflight

This packet covers the harmless preparation for [#2570](https://github.com/Rambolarsen/orkworks/issues/2570)
and the [Windows trial plan](../../../superpowers/plans/2026-12-01-claude-structured-review-windows-trial.md).
It starts a bounded Anthropic-style HTTP peer on IPv4 loopback, a harmless
Node client and no Claude process. The peer returns scripted tool and report
frames. The verifier receives independently supplied synthetic approval,
live, saved and lifecycle observations. The peer does not assign native child
identity. Its request ID and completed response provide only one corroborating
fact.

From the repository root, use Node 22 and run:

```sh
node --test docs/validation/fixtures/claude-native-plan-review/preflight.test.mjs
```

The fixture checks exact Unicode and CRLF input, refusal of an additional text
slot, bounded routes and request bodies, disconnect, and a canceled response
that cannot subsequently corroborate a report. The synthetic verifier refuses
wrong or merged approval IDs, results reordered before their matching call,
wrong-worktree and competing saved rows, changed output, stale cancellation
and unsettled cleanup. Artifact pin checks use harmless byte files. Results
show only `synthetic-complete` or `unavailable`.

The [hosted Windows x64 run](https://github.com/Rambolarsen/orkworks/actions/runs/46614126740)
also ran the existing process-ownership fixture unchanged. Seven library
checks and twelve Job Object tests passed with harmless targets. These
checks exercise owner membership, cancellation and independent exit
observation. They qualify only the substitute behavior on that runner.

Before requesting native execution, verify external egress denial in the
selected disposable guest and connect the exact SDK launcher to an
independently verified ownership and cleanup route. Prove which native
evidence binds the child context to a loopback request and which saved
evidence recovers the original output. The offline tests intentionally
supply those observations. This packet consumes no native attempt and authorizes
no Claude launch, model request, hosted provider or change to product behavior.

## Harmless guest and launcher checks

The host fixture builds the pinned no-NIC qualification command and checks
the owned monitor's device counts, secure flash, attached media, named block
nodes and character backends at boot and teardown. It checks an independent
listener before and after the guest witness. The updated command and
backend shapes come from the [paused inventory receipt](https://github.com/Rambolarsen/orkworks/pull/2718). The verifier requires the
same boot challenge and canary endpoint in the source observations. The
PowerShell guest probe checks the IPv4 and IPv6 loopback routes, rejects
unexpected route shapes, and emits only a bounded topology and canary
receipt. The host controller still needs to collect those observations
through its original process and QMP handles in the approved guest run.

Run the host and Windows PowerShell checks from the repository root:

```sh
python3 -B scripts/qualification/claude_guest_isolation.test.py
```

```powershell
pwsh -NoProfile -File scripts/qualification/claude-guest-isolation.test.ps1
```

The launcher fixture uses only its own fixed harmless target modes.
The Windows tests check stdio and descendant settlement on an existing
Windows x64 runner. To reproduce them, compile the launcher in an x64
Visual Studio developer shell from the repository root. Use a fresh scratch
directory for the build output.

```bat
set "HARNESS_SCRATCH=%TEMP%\orkworks-harmless"
mkdir "%HARNESS_SCRATCH%"
set "ORKWORKS_HARMLESS_LAUNCHER=%HARNESS_SCRATCH%\claude-harmless-launcher.exe"
cl /nologo /std:c++17 /EHsc /W4 /MT /Fo:"%HARNESS_SCRATCH%\claude-harmless-launcher.obj" /Fe:"%ORKWORKS_HARMLESS_LAUNCHER%" scripts\qualification\claude-harmless-launcher.cpp
node --test scripts/qualification/claude-harmless-launcher.test.mjs
```

The [hosted fixture run](https://github.com/Rambolarsen/orkworks/actions/runs/46684953359)
passed 10 host checks, the Windows PowerShell loopback and topology checks,
and 15 native Windows checks for the harmless launcher. After launcher
death, the observer confirms both retained process handles have exited.
The independent observer has no Job census in this case.

The [independent archived-inventory review](../../../superpowers/plans/2026-12-01-claude-structured-review-windows-trial.md#independent-archived-inventory-review--2026-12-04)
recounted both observed device multisets and replayed the actual paused
qualification QMP responses through the verifier. The configured-channel
boundary was owner-approved for offline preparation only on 2026-12-04,
not qualified for boot. The
installer-first profile is distinct from the still-unsampled disk-first
provisioning restart profile. No provisioning, qualification boot or native
execution is authorized by this evidence.

## Offline installer and provisioning substitutions

The [offline provisioning design](../../../superpowers/plans/2026-12-05-claude-offline-provisioning-controller.md)
records the separate approval and evidence boundaries. The helper exercises
only a fake ISO/UDF layout; the controller checks supplied phase evidence
and uses a harmless owned subprocess, with no QEMU launch authority. Run
from the repository root on a POSIX host using a fresh private test venv:

```sh
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
python3 -m venv "$scratch/venv"
"$scratch/venv/bin/python" -m pip install --require-hashes --only-binary=:all: --no-deps -r scripts/qualification/claude_installer_derivative.requirements.txt
"$scratch/venv/bin/python" -B scripts/qualification/claude_installer_derivative.test.py
python3 -B scripts/qualification/claude_provisioning.test.py
python3 -B scripts/qualification/claude_stopped_evidence.test.py
python3 -B scripts/qualification/claude_synthetic_readers.test.py
```

These fixtures do not establish actual ISO layout, a bootable derivative,
Windows Setup state, live process/QMP provenance or a provisioning run.
The synthetic stopped-image normalizer checks extracted record shapes and
exact byte fingerprints; the draft answer and serial witness artifacts are
intentionally non-runnable and exercised with fake records only. See the
[read-only collection and witness proposal](../../../superpowers/plans/2026-12-05-claude-offline-provisioning-controller.md#stopped-inspection-and-witness-artifact-preparation--2026-12-05).
The [hosted synthetic-reader observations](../../../superpowers/plans/2026-12-05-claude-offline-provisioning-controller.md#hosted-synthetic-reader-observations--2026-12-05)
measure candidate Noble reader packages on generated toy disk and data-only
firmware records. Successful byte reads do not qualify the actual reader:
missing-name success status and a non-preserved synthetic variable identity
set require independent validation. The actual source, complete dependency
and reader custody, real extracted evidence, Windows answer-file validation
and executable witness scripts remain separate prerequisites.

The checks prepare the isolation and launcher boundaries. The reviewed
guest media, actual no-NIC boot, SDK adapter binding, native child-input
evidence and execution decision remain required before the Claude trial.
