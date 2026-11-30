---
type: Implementation Plan
title: Prepare the Windows Copilot plan-review trial
description: Defines the frozen inputs, offline checks, evidence, and approval gate for comparing the native Copilot SDK and CLI.
tags: [orkworks, copilot, review, qualification, windows]
status: draft
workflow_status: proposed
---

# Prepare the Windows Copilot plan-review trial

Tracks [#2443](https://github.com/Rambolarsen/orkworks/issues/2443). Prepare a
reviewable packet for comparing exact plan delivery, effective tool permissions,
and cancellation on one Windows x64 runner. The
[qualification design](../specs/2026-11-30-copilot-sdk-plan-review-qualification-design.md)
defines the question and acceptance boundaries. The
[offline comparison](../../validation/copilot-plan-review-offline.md) supplies
the two synthetic plans, their digests, and the existing result checks.

The packet is ready for execution review when the chosen runner and actual
artifact bytes are pinned, the same loopback fixture serves both paths, and
harmless substitutes demonstrate cancellation, cleanup, and receipt validation.
Native execution requires separate approval of that complete packet.

## Freeze the candidate and environment

- [ ] Record exact Windows x64 build, runner image, Node version, and separate
  fixture and configuration directories. Record effective managed settings.
  Stage dependencies before isolation. Verify that the test account has no
  inherited Copilot credentials or repository settings and that the runner
  allows the fixture loopback connection while blocking external networking.
  Keep the runner's isolation in force through cleanup.
- [ ] Pin the published SDK and matching Windows native package to
  `@microsoft/copilot-sdk@2.0.4` and `@microsoft/copilot-sdk-win32-x64@2.0.4`.
  Verify the registry integrity values in #2443 against the packages actually
  staged and record the dependency lock. The pinned SDK resolver checks both
  the Windows wrapper `copilot-runtime.exe` and its adjacent `runtime.node`.
  Hash both from the launch path.
  Match the portable CLI archive `copilot-win32-x64.zip` from release
  `v1.0.117` to asset ID `800522544` and SHA-256
  `57a7101fb6d7e3fc43b34f35c58a527c2a42762fb493a75630a17a47c3f115e7`.
  Hash the extracted CLI executable separately. Retain the exact launch
  arguments, environment allowlist, provider settings, and source digests.
  [Pinned SDK reference](https://github.com/microsoft/copilot-sdk/blob/b37e9a311f9fb6a7c31a568af13369ea059aa3e9/nodejs/README.md)
  · [Pinned runtime resolver](https://github.com/microsoft/copilot-sdk/blob/b37e9a311f9fb6a7c31a568af13369ea059aa3e9/nodejs/src/runtimeArtifacts.ts)
  · [Portable CLI release](https://github.com/github/copilot-cli/releases/tag/v1.0.117)
- [ ] Select the same explicit model ID and `wireApi: completions` for the
  OpenAI-compatible loopback endpoint in both arms. For the SDK, disable its
  GitHub provider and use the pinned Windows runtime over owned stdio. For the
  CLI, use offline mode, a private configuration directory and disabled
  auto-update. Freeze the exact version-specific settings and command. Treat
  documented configuration and transport support as leads until the runtime
  has supplied its own receipt.
  [CLI provider settings](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-config-dir-reference#provider-settings)
  · [CLI offline mode](https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/authenticate-copilot-cli#offline-mode)

## Prove the packet offline

- [ ] Exercise the scripted HTTP fixture with a harmless substitute client.
  Cover one exact chat-completions request, the bounded tool-result exchange,
  a held response, a released late response, and rejection of unexpected paths,
  model IDs, and over-budget requests. Collect only request counts, derived
  digests and case outcomes. Use the same fixture script for SDK and CLI.
- [ ] Check the owned launcher with a harmless child and descendant on the
  selected Windows profile. Require independent exit observations for the
  original process and its descendants before reporting cleanup. Reuse the
  ownership and observation cases in
  [the Windows fixture](https://github.com/Rambolarsen/orkworks/blob/82e4ffb4abd53dbad7fbe03333636e24dbd1398a/crates/process-ownership-fixture/tests/windows_job.rs).
  The SDK's stdio shutdown or abort acknowledgement and the CLI's stop
  request are process-control observations. Record final settlement
  separately for each attempt.
- [ ] Exercise the receipt parser with the two literal plan digests and the
  existing stale-result and malformed-location cases. Reject a valid reply
  when its case, runtime identity, or delivered digest disagrees with the
  attempt. Check that a CLI path-only event remains unconfirmed. Pin the
  launcher, fixture, and receipt-parser bytes after these checks.

## Execute only after approval

The proposed batch has six serial starts at most, one fresh session per case,
with at most six loopback model requests and 60 seconds per case. The total
eight-minute window includes cleanup. An identity mismatch, unexpected
destination, unowned process, or lost cleanup authority stops the batch.
The proposal allows zero retries, substitutions, hosted requests, or
non-fixture input. See [#2443](https://github.com/Rambolarsen/orkworks/issues/2443)
for the cases and stopping rules.

| Case | Evidence required |
| --- | --- |
| Plan A and B | Bind the exact returned plan bytes and the correlated answer to their attempt. A file path or tool success leaves delivery unconfirmed. |
| Tool permissions | Keep allowed selected-plan access and harmless unrelated read, write, and shell challenges in the same profile. Record advertised tools, observed decisions, and any effects. An unchanged canary without a decision leaves enforcement unverified. |
| Cancellation | Correlate deadline, owned cancellation, runtime settlement, and process exit. The released late response must fail the attempt's publication check. |

Retain per-case version and configuration identifiers, derived digests, ordinal
request counts, permission evidence, and settlement. Keep raw request and
response bodies, stdout, and disposable profiles transient. Compare the arms
using #2443's adapter decision criteria.

## Plan review

| Dimension | Rating | Evidence |
| --- | --- | --- |
| Dependencies | 3 | Two pinned runtimes, one fixture, and a Windows ownership and isolation proof. |
| Blast radius | 1 | Proposed isolated runner and synthetic data. |
| State changes | 1 | Disposable fixture state and evidence receipts. |
| Reversibility | Unknown | Cleanup on the selected runner still needs the harmless-child proof. |
| Uncertainty | 4 | Native Chat Completions handling, tool decisions, and cancellation settlement are unobserved. |

**Disposition — Investigate.** Upstream documentation gives both arms a
Chat Completions configuration. The release API confirms the portable CLI
archive digest. The actual Windows runner, staged SDK package and executable
hashes, launcher, and harmless-substitute results are still needed before the
packet can be approved. The proposed batch has no current execution allowance.
