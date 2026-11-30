---
type: Validation Evidence
title: Copilot native plan-review preflight packet
description: Freezes a dependency-free loopback fixture, exact plan receipts, and targeted stop evidence from harmless Windows stand-ins.
tags: [orkworks, copilot, plan-review, validation]
---

# Copilot native plan-review preflight packet

Tracks [#2443](https://github.com/Rambolarsen/orkworks/issues/2443) and follows
the [offline SDK and CLI comparison](../../copilot-plan-review-offline.md).
This packet freezes the **preflight** inputs. The native launch packet still
needs an identified disposable runner and exact executable settings.

## Frozen inputs and observed behavior

[packet.json](packet.json) records the two plan digests, source digests,
published candidate artifact pins, loopback model and proposed batch budget.
The candidate pair is Copilot SDK and matching Windows runtime 2.0.4 with
Copilot CLI 1.0.117 win32-x64. Package pins refer to published archives.
Installation and local binary verification belong to a later runner preflight.

## Reference materialized hashes

On 2026-11-30, a separate Windows preparation environment downloaded the
published CLI ZIP and installed the SDK packages with pnpm 12.18.0 and install
scripts disabled. It computed the following SHA-256 values without starting
either Copilot runtime. The CLI ZIP and Node ZIP matched their publishers'
[CLI checksum file](https://github.com/github/copilot-cli/releases/download/v1.0.117/SHA256SUMS.txt)
and [Node checksum file](https://nodejs.org/dist/v22.22.2/SHASUMS256.txt).

| File | SHA-256 |
| --- | --- |
| Copilot CLI `v1.0.117` `copilot-win32-x64.zip` | `57a7101fb6d7e3fc43b34f35c58a527c2a42762fb493a75630a17a47c3f115e7` |
| CLI archive's `copilot.exe` | `2cb31175c781ab41a46ae6916c7332d9f05dca3fe298aaa29c8b71b7e11b9734` |
| SDK native package `copilot-runtime.exe` | `06ad3856c7a137f4333adec9a4763593a7f84ec14ac3fb773be2c870667d3d22` |
| SDK native package `runtime.node` | `550fda5cf8c8580a7596a79988bdfc78df3187658e1cf05d2a37d75913a9b0da` |
| SDK native package `MicrosoftAuthClientCore.dll` | `18f62a8a03266454094a2a1611f7ca93fc8865ef32421f0d63fdbcaf6668d5e0` |
| Node `v22.22.2` `node-v22.22.2-win-x64.zip` | `7c93e9d92bf68c07182b471aa187e35ee6cd08ef0f24ab060dfff605fcc1c57c` |
| Node archive's `node.exe` | `ae1a50511be58e987483fdbc12125407443926d2d394669ade2352776e920dd3` |

These are reference bytes, **not** proof of the designated runner's installed
profile. The runner preflight must rehash the exact files it will execute,
record its image or snapshot and effective settings, and stop on any mismatch.

[preflight.mjs](preflight.mjs) supplies one scripted Chat Completions
provider. Its listener binds to 127.0.0.1 and answers model discovery plus
buffered and streamed completions. It accepts six completion requests per
case. The fixture assigns one provider instance to one case. A production
observation would still need the launcher to bind that instance to an exact
native session and attempt.

| Check | What the stand-in established |
| --- | --- |
| Shared provider route | Both candidate request shapes received a tool call and structured final response, using streamed and buffered replies. This exercises the fixture's wire responses. |
| Artifact receipt | The parser produced a digest only for the exact UTF-8 plan text on one matching tool result. It refused a path alone, a different revision, the wrong call ID, duplicate results, and CRLF-altered bytes. |
| Disconnect and replay | Disconnecting during a held response closed the case. Releasing the response or replaying the request could not send a current answer. |
| Targeted stop | Stopping a Node child through its owned child handle produced a process exit and left a second Node child alive. This is forced stop evidence for the substitute. |
| Source freeze | The tests verified the byte hashes of both scripts and the two existing plan digests. The fixture directory sets LF checkout for those bytes. |

The [tests](preflight.test.mjs) ran on Windows x64 with Node 24.22.3 without
starting the Copilot runtime or CLI. Reproduce from the repository root.

~~~powershell
node --test docs/validation/fixtures/copilot-native-plan-review/preflight.test.mjs
~~~

## Native launch packet still open

- Identify the disposable Windows runner, verify that both pinned binaries
  can access the loopback-only endpoint, and record their materialized identities,
  exact invocation and effective settings. The SDK candidate uses an owned
  stdio runtime and a pathless selected-plan reader. The CLI candidate uses
  its native read tool, private configuration, offline mode and JSONL.
  [Pinned SDK reference](https://github.com/microsoft/copilot-sdk/blob/v2.0.4/nodejs/README.md)
  · [CLI programmatic reference](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-programmatic-reference)
- Freeze the native permission probes and receipts against the actual tool names
  and arguments. Count a hidden tool, a denied attempt and a witnessed effect
  separately. An absent effect alone leaves enforcement unverified.
- Freeze how the observer correlates native abort or forced stop, session
  settlement, parent exit and any owned descendants. SDK abort and CLI forced
  termination have different meanings. The stand-in shows targeted child
  exit and HTTP disconnect. Native settlement and descendant cleanup remain
  open.

**Disposition — preflight evidence ready for review.** The candidate scope
remains six native starts, six loopback model requests per case, 60 seconds
per case and eight minutes total, with zero retries. Native execution
requires review and approval of the final runner-specific packet.
