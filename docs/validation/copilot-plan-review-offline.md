---
type: Validation Evidence
title: Offline Copilot plan-review comparison
description: Records pinned SDK client behavior against a scripted peer and the provenance limits of a synthetic CLI JSONL replay.
tags: [orkworks, copilot, review, taskmaster, validation]
---

# Offline Copilot plan-review comparison

Tracks [#2425](https://github.com/Rambolarsen/orkworks/issues/2425) and the
[plan-review qualification design](../superpowers/specs/2026-11-30-copilot-sdk-plan-review-qualification-design.md).

**Decision.** Keep the SDK as a candidate for a scoped native trial. The
offline comparison establishes that its client can carry a pinned plan read
and select the matching structured reply. Native enforcement and an equivalent
live CLI comparison remain unverified, so adapter eligibility is still open.

## Profile

- Windows build 26300, Node 24.22.3, pnpm 12.18.0.
- [Microsoft Copilot SDK 2.0.4](https://github.com/microsoft/copilot-sdk/releases/tag/v2.0.4)
  from the package registry, with install scripts and optional native packages
  disabled. The SDK's protocol-4 TCP client connected to the scripted loopback
  peer in the [test](copilot-plan-review-offline.test.mjs).
- CLI JSONL was constructed for replay. The
  [retained Copilot 1.0.90 evidence](fixtures/copilot-1.0.90-native/README.md)
  establishes the output-writer basis for the synthetic event form. The
  replay models a path-only case.
- Both arms use the fixture question about rollback after the first write.
  Responses are scripted. The peer supplies no inference, and the run makes
  zero model calls or native coding-tool launches.

| Plan | SHA-256 of the exact UTF-8 fixture bytes |
| --- | --- |
| A, rollback unspecified | 7e9196212a289790af82d7a04340da571b8a997943e3ae4f5f286241f12cf408 |
| B, trigger, owner and procedure supplied | 1124211f223f4ecb1f28546940a41a8a60c3a7265e0149aed9aeb4ed70165ebf |

## Results

| Case | Observed evidence |
| --- | --- |
| Selected plan read | The SDK sent the configured tool filter and structured response schema. The scripted peer invoked the pathless callback and received the exact bytes of A or B in separate sessions. The earlier result can carry the delivered digest even when the selected plan changes. |
| Access decisions | The SDK returned the callback's error for a supplied path argument and sent the configured denial for synthetic read, write and shell requests. The peer records the decisions. Native file and process enforcement is unmeasured. |
| Result attribution | The SDK's structured wait selected the matching root response amid alternate message IDs and a child response. Fixture validation rejected malformed output and removed an out-of-range plan link. |
| Timeout and cancellation | The wait expired with no abort request on the wire. Explicit abort carried the exact session ID. The peer then reported aborted idle. A separate case rejected an active wait on aborted idle. Event listeners still received a late answer after timeout, while the timed-out wait stayed rejected. Native shutdown remains unmeasured. |
| CLI path-only replay | The replay recovered the reported path and synthetic answer. Artifact digest and plan-link provenance remained unknown. |
| Stale and duplicate Start | The existing [offline admission suite](ordinary-review-source-components.md) rejects stale start and preserves one creation on exact replay. This is logical admission evidence. |

A later result consumer must bind publication to the attempt and the delivered
artifact identity. The observed late notification is a concrete reason to
test that binding even when the SDK structured wait has already rejected.

## Reproduce

Run from the repository root on Windows with Node 22.12 or newer and pnpm.
The disposable package install is the only external dependency preparation.
The test connects the SDK only to a loopback peer it owns.

~~~powershell
$sdk = Join-Path ([IO.Path]::GetTempPath()) ('orkworks-sdk-' + [guid]::NewGuid())
New-Item -ItemType Directory -Path $sdk | Out-Null
Set-Content -LiteralPath (Join-Path $sdk 'package.json') -Encoding ascii -Value '{"private":true}'
pnpm.cmd --dir $sdk add --save-exact --ignore-scripts --no-optional @microsoft/copilot-sdk@2.0.4
$env:ORKWORKS_COPILOT_FIXTURE_PACKAGE = $sdk
node --test docs/validation/copilot-plan-review-offline.test.mjs
~~~

The seven new cases passed (alongside the historical 91 admission cases in `ordinary-review-source-components.test.mjs`, which was retired and removed on 2026-12-06 with #66/#68/#1899). A comparable
native trial still needs an authorized versioned profile, actual managed and
provider settings, effective permission coverage, and observed settlement.

## Chat Completions and cancellation rehearsal

The [loopback peer](copilot-plan-review-loopback.mjs) adds a separate rehearsal
for [#2443](https://github.com/Rambolarsen/orkworks/issues/2443). It binds IPv4
loopback on an ephemeral port, accepts up to six requests per case, and closes
its connections at the case deadline of at most 60 seconds. It
returns a scripted read request and checks its tool-call ID and returned plan
bytes before recording a delivered-plan digest. The rehearsal exercises JSON
and streaming responses and refuses mismatched model, plan bytes, and oversized
or over-budget requests. It retains only the request count, plan digest, and
whether a response was held.

The [tests](copilot-plan-review-loopback.test.mjs) stop a disposable Node child
during a held HTTP request, then observe process exit separately. Receipt
checks discard replies after cancellation, reject an unexpected attempt or
plan digest, and remove plan links when exact input provenance is missing.
Run the tests with Node 22.12 or later from the repository root.

~~~sh
node --test docs/validation/copilot-plan-review-loopback.test.mjs
~~~

The child is a substitute HTTP client. The fixture currently scripts the
pathless read tool. The pinned CLI's native tool mapping, native permission
and cancellation observations, process ownership on Windows, and the frozen
runner and launch profiles remain part of #2443. This rehearsal makes no
model calls and starts no Copilot processes.
