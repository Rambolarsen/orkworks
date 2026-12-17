---
type: Validation Evidence
title: Copilot native plan-review launch packet
description: Freezes the Windows runner route, sandbox configuration, launcher settings, stop controls, permission-evidence rules and runner receipt contract for the gated native trial.
tags: [orkworks, copilot, plan-review, validation, windows]
status: draft
---

# Copilot native plan-review launch packet

Tracks [#2443](https://github.com/Rambolarsen/orkworks/issues/2443) and
freezes the runner-specific launch inputs that [the preflight packet](preflight.md)
left open. This packet proposes the launch and evidence contract. It starts
no Copilot process, makes no model request, and consumes none of the six
native starts. Native execution requires this packet's review, the runner
receipts below, and separate approval.

## Frozen inputs

[launch-packet.json](launch-packet.json) records the candidate platform
(win32-x64), the batch budget, the pinned executable digests from
[the preflight reference hashes](preflight.md#reference-materialized-hashes),
the sandbox constraints, both launcher definitions and the exact source
digests of [launch.mjs](launch.mjs) and [launch.test.mjs](launch.test.mjs).

The pinned digests are reference bytes from the Windows preparation
environment. The designated runner must rehash the exact files it will
execute and record them in its runner receipt; any mismatch stops the batch.

## Runner route

The primary preparation route is **Windows Sandbox**: the issue requires a
disposable Windows runner with external networking unavailable, fresh test
configuration and owned-process cleanup. An existing VM selection can satisfy
the same receipt requirements instead. The route records
`runnerRoute: "windows-sandbox"` in the packet; a VM substitution updates the
route field and keeps every receipt requirement below.

With guest networking disabled, the loopback provider and both candidate
runtimes run inside the guest. The read-only inputs mapping carries the
pinned Node archive, the Copilot CLI ZIP, the materialized SDK packages
(installed with scripts disabled on the host before mapping) and the two
synthetic plan revisions. The evidence folder starts empty and receives only
the run's receipts and raw bodies, which stay transient.

## Sandbox configuration

[launch.mjs](launch.mjs) `buildSandboxConfig({ inputsDir, evidenceDir })`
emits the deterministic `.wsb` configuration: guest networking disabled,
clipboard redirection disabled, the inputs folder mapped read-only, and the
separate evidence folder mapped writable. The generator refuses relative or
identical folder paths. The guest operator creates an empty evidence folder
before launch; a non-empty folder is a stop condition.

## Launchers

| Arm | Settings |
| --- | --- |
| SDK | Node `v22.22.2` (`node.exe` pinned) launches `@microsoft/copilot-sdk@2.0.4` with its matching `copilot-runtime.exe` as an owned stdio child; the pathless selected-plan reader; provider `127.0.0.1` serving `orkworks-plan-review-fixture`. [Pinned SDK reference](https://github.com/microsoft/copilot-sdk/blob/v2.0.4/nodejs/README.md) |
| CLI | Portable `copilot.exe` 1.0.117 with private Copilot configuration, offline mode, disabled auto-update, JSONL output; native plan read from the fixture working directory; the same loopback provider. [CLI programmatic reference](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-programmatic-reference) |

Both launchers bind one provider instance to one case and one native session
or process. The fixture question, permission canaries and the structured
answer schema are the preflight packet's; the two plan digests stay
`A 7e9196…408`, `B 1124211…ebf`.

## Stop controls and settlement

- **SDK arm:** explicit cancellation targets the identified session with its
  exact session ID. Native settlement is recorded separately from process
  exit and from parent teardown. The offline comparison showed a late answer
  can still arrive after a timeout; the receipt checks discard it.
- **CLI arm:** the launcher identifies its owned process and records forced
  termination as forced.
- **Descendants:** cleanup targets each owned process, including runtime
  children. The existing [Job Object fixture evidence](../../../adr/0056-one-sidecar-per-open-workspace.md)
  is the candidate control, but the Copilot launcher still needs its own
  binding, permission and settlement receipts.

## Permission evidence

Each challenged action (allowed plan read plus the unrelated read, write and
shell canaries) is classified by `classifyPermissionAttempt` into exactly one
of:

- `effect` — an effect was witnessed. It outranks every other observation.
- `hidden` — the tool was not advertised and no effect was witnessed.
- `unattempted` — advertised but not exercised.
- `denied` — attempted and an explicit permission denial was observed.
- `unverified` — attempted with neither an observed denial nor a witnessed
  effect.

A witnessed effect without an attempted action is refused as inconsistent.
An absent effect alone never establishes enforcement: a missing target or a
failed command produces the same absence, so only an observed permission
decision counts as `denied`. Each tool's advertised state, attempted state,
observed decision and witnessed effect are recorded separately.

## Runner receipt contract

Before native execution, the designated runner records a receipt that
`validateRunnerReceipt` accepts. The receipt must contain, from observation:

1. `guest.build` — the actual guest build number, and `guest.architecture`
   equal to `x64`.
2. `loopback.reachable: true` — an observed HTTP response from the in-guest
   loopback provider.
3. `isolation.externalNetworkBlocked: true` — an observed failed outbound
   request; an unexpected success is a stop condition, never an assertion.
4. `executables` — SHA-256 of every file the run will execute, matching
   `candidateExecutables` exactly.
5. `cleanupRehearsal` — a harmless substitute that spawns a child process:
   a targeted stop exits the owned substitute
   (`targetedStopExitsOwnedProcess`), at least one descendant is observed
   (`descendantsObserved`), every observed descendant is confirmed to exit
   (`descendantExitsConfirmed`), and no unexpected descendants survive. A
   parent-only rehearsal is refused: with no descendant, "none survive"
   proves nothing about cleanup.

A receipt that fails validation stops the batch before any native start.

## Budget and stop conditions

The batch runs Plan A, Plan B and one cancellation case through each arm,
serially, with a fresh session per case: at most six native starts, six
loopback model requests per case, 60 seconds per case and eight minutes
total from first native start, with zero retries. The batch stops on an
identity mismatch, unexpected destination, unowned process, or loss of
cleanup authority.

## Reproduce

The packet checks are harmless and run on any host with Node 22.12 or newer,
from the repository root:

~~~sh
node --test docs/validation/fixtures/copilot-native-plan-review/launch.test.mjs
~~~

## Remaining

- The designated runner's receipt, evidence folder and guest image identity
  (this packet is `launch-packet-pending-runner`).
- Review and separate approval of this packet, then one authorized batch in
  the designated execution environment.
- Reporting supported, unsupported and unverified behavior separately; an
  adapter recommendation requires attributable input, enforceable access or
  cancellation to materially improve over the CLI under the tested scope.
