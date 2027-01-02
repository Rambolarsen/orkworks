---
type: Implementation Plan
title: Drive the isolated Codex research qualification
description: How the isolated Codex test checks report delivery to the original parent and verifies clean shutdown.
tags: [orkworks, taskmaster, codex, validation]
status: stable
workflow_status: approved
---

# Drive the isolated Codex research qualification

For [#610](https://github.com/Rambolarsen/orkworks/issues/610), build a test-only
driver that can distinguish delivery to the original parent from a replayed
answer. The owner approved building this driver on 2026-12-21. That decision
covered the driver alone. Each native trial required separate approval.
The [January 2 trial](#native-transport-passed-on-2027-01-02) verified delivery
and clean shutdown with a scripted provider. It grants no authority to
allocate ordinary tasks or enable production orchestration.
The [milestone](../../../specs/taskmaster.md#first-milestone--one-codex-research-round-trip)
and [one-file trial conditions](2026-12-21-codex-research-round-trip.md)
remain separate.

## Approved dynamic tool revision

The owner approved switching this fixture to App Server dynamic tools on
2026-12-21. [PR #3833](https://github.com/Rambolarsen/orkworks/pull/3833)
tested the earlier MCP design. Its tool allowlist applied to the server only.
The pinned [planner](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/tools/spec_plan.rs#L1234-L1254)
also registers three resource tools when MCP servers are present.
Preserve the strict provider catalog and remove the MCP transport.

## Design and implementation

1. In `docs/validation/research-runner/`, give an external owner the two
   role configurations and consume App Server streams. The owner retains
   process, binary, approval, lifetime and cleanup responsibility.
   Use private synthetic homes, local scripted Responses
   and separate unguessable loopback routes. Preserve the existing parent-only
   [0.173.0 fixture](../../validation/codex-173-orchestrator-qualification.md).
2. Restrict the child dynamic catalog to a no-argument challenge read and context,
   submit and receipt operations. Bind the fresh challenge to a held private
   directory and file, check identity and digest, and deny substitution.
   Disable shell, patching and delegation. Reject extra tools. Keep the
   parent's event operation separate. Never supply the answer in a prompt.
3. Require the same thread and turn, correlated successful dynamic calls and
   matching Responses outputs. Deliver a versioned event only after the child
   finishes. Require the original parent to return the event value. On a gap,
   mismatch, timeout or extra operation, stop the experiment without retry.
   Retain fixed categories only. Close streams and listener and remove roots.
4. Exercise the driver with simulated peers through the real local transports.
   Run `node --test docs/validation/research-runner.test.mjs` and repository
   Rust and docs checks. Include replay, privilege widening, wrong parent,
   missing evidence, content drift and failure cleanup. Never infer native
   success from these tests.

## Review and disposition

Dependencies 3/5 (experimental App Server types and Responses), blast radius 1/5
(test fixture only), state 2/5 (temporary files and sockets), reversibility
1/5 (remove the fixture), uncertainty 5/5 (no native messages observed
at design review). The offline tests alone cannot establish tool naming,
output framing, effective permissions or lifecycle cleanup on a native build.
A future owner must separately seal the executable and fixture, enforce
one-shot approval, budgets, process-group cleanup and the exact UI grant
before any real child admission. No fixture receipt establishes those facts.

## Runner contract and offline result

The driver in `docs/validation/research-runner/runner.py`
takes an asynchronous `connect(role, home, cwd)` function that supplies a dedicated
App Server reader and writer. Default tests use simulated peers. The separate
process owner below requires a newly sealed packet and explicit native
approval. The caller must own the streams' processes, isolate their
environment, honor cancellation and arrange
shutdown before temporary storage is removed. Do not connect an ordinary user
session. Neither directory permissions nor loopback URLs isolate a hostile
process running under the same user.

The parent requests `wait_for_run_event` before the child connects. The child
uses the following plain function names only in this fixture.

| Wire name | Synthetic operation |
| --- | --- |
| `context_read` | Get the fresh assignment generation |
| `challenge_read` | Read the pinned file with no arguments |
| `report_submit` | Match the generation and file value, stage the event and return the accepted report head |
| `receipt_read` | Return the same canonical receipt bytes |

A version number alone was identical across runs. The [script](../../validation/research-runner/research.py)
now builds the one-file report descriptor from the checked value, the digest
of the 33-byte file and the launch generation. The remaining labels come
from the [synthetic assignment](../../validation/fixtures/research-file-request.json).
Only the schema version, report ID, report version and content digest go
into the [child receipt](../../validation/fixtures/research-file-receipt.json).
The process owner's separate `receipt.json` records the trial outcome.

The [peer tests](../../validation/research-runner/test_runner.py) compare
both replies with the public example used by [Rust](2026-12-27-research-challenge.md#private-implementation)
and [Node](../../validation/research-file.test.mjs). Changing only the
generation changes the receipt. Substituting another run's receipt in
either tool completion or either provider output stops the exchange
before the waiting parent receives the event. The scripted tools still
take synthetic inputs. They exercise no live report route or durable write.

The helper releases the staged event only after all child tool completions and
the completed turn match. The parent's provider input must contain the exact
event for its issued call before the script can derive the final answer. The
driver checks the completed answer and unchanged challenge. The two return
categories are `transport-joined` and `stopped`. Neither confers authority.

The exchange has a 30-second deadline, 32 loopback connections, at most six
concurrent handlers, 8 MiB aggregate request bodies and a 1 MiB per-request
limit. Each App Server stream permits 128 frames and 4 MiB total. These are
fixture limits. Process resources and storage require separate bounds.

## Verification and recovery

Enable the experimental capability only on the isolated streams and declare
non-deferred functions in [thread/start](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server-protocol/src/protocol/v2/thread.rs#L154-L160).
Check the effective configuration and every provider catalog. Allow no MCP
servers or resource tools. Require the [start, request, response and completion](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/tests/suite/v2/dynamic_tools.rs#L448-L536)
to agree on thread, turn, call, plain tool name and arguments. Reply to the
original RPC ID once. Require successful matching text in both the completion
and the subsequent provider input. Stop on foreign, missing, widened or
replayed evidence. Keep only the Responses endpoint on loopback.

In offline tests, exercise both roles, the former MCP endpoint,
catalog and event drift, timeout and cleanup with synthetic peers. The POSIX
fixture skips Windows. Roll back by reverting the fixture revision. Never
fall back to the MCP route on rejection. Check native delivery, actual catalog
contents and process cleanup in a separately approved trial.

### Offline evidence on 2026-12-21

The simulated peers joined all five calls. All 38 rejection cases reached
their intended fault and stopped. A second parent request while the child
was starting stopped the exchange before the challenge read. The tests
also covered timeout and socket cleanup. For provider history the driver
accepts plain text or one structured text item and checks optional
[generated item IDs](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/thread-context-ids/src/lib.rs#L25-L29)
separately from the required call ID. No native process ran.

## Test-only process owner approved 2026-12-21

Build the launcher for the isolated transport check. The [previous input
seal](https://github.com/Rambolarsen/orkworks/issues/610#issuecomment-7911150574)
has zero launch authority. This change neither approves an invocation nor
allocates an ordinary OrkWorks child. The latter still requires the exact UI
grant and [milestone gates](../../../specs/taskmaster.md#first-milestone--one-codex-research-round-trip).

1. In `launcher.py`, prepare a new private packet for the pinned macOS arm64
   binary and isolated Python interpreter. Bind the complete driver and
   process owner, location, budgets and expiry. Reject wrong owners, unsafe
   permissions, aliases, changed or extra files, stale decisions and retries.
   Only a separately supplied exact decision may cross the exclusive spent
   marker before opening sockets or starting processes. Never mint approval.
2. In `owner.py`, run the existing exchange with fixed stdio arguments, one
   process group per role and isolated environment, working and temporary
   directories. Bound the stream, filesystem observations and shutdown.
   Abort on a failed check. Close stdin, wait, escalate within owned groups
   and verify disappearance before removing raw state. Preserve uncertain
   roots for manual recovery. Record only fixed categories and counts.
3. Use disposable executable stand-ins for admission, real pipe exchange,
   failed spawn, stuck processes, cancellation, limit and cleanup controls.
   Run the research runner Node entry and Rust and docs verification.
   Native execution remains separately gated even after all tests pass.

The design review cleared offline verification. Dependencies 3/5
(pinned Python and Codex, POSIX groups), blast radius 2/5 (test-only local
processes), state 2/5 (private packet and temporary roots), reversibility
2/5 (revert code, retain spent evidence), uncertainty 5/5 (native behavior
untested at the time). An approval file records a trusted operator decision.
Neither a file nor process-group checks defend against a hostile same-user process.
Never retry a partial attempt or infer cleanup after a supervisor crash.

### Preparation and recovery

From a trusted checkout, use the pinned macOS arm64 interpreter with
`-I -B` and the fixture's `launcher.py prepare DIRECTORY BINARY`. Use a fresh
absolute directory directly under `/private/tmp` named `ork610-research.*`.
Preparation verifies the binary and interpreter, creates a private directory,
copies five source files and the binary, and prints the SHA-256 of
`seal.json`. The seal binds the directory identity and expires after 24 hours.
Preparation never creates a decision or opens the provider.

An independent check must compare the complete inventory and executable
identities with the reviewed revision. Only after an explicit decision for
that exact digest may the trusted operator supply the private, single-link
`approval.json` (mode 0400, canonical JSON with `decision` equal to
`approve-once` and `packet` equal to the digest). The trusted checkout's
`run DIRECTORY DIGEST` action checks the packet again. Exclusive creation of
`spent` consumes the decision even on failure. The launcher checks the seal
and approval again before the listener and each process. No operator
decision or launch is part of repository verification.

The owner uses fixed App Server stdio arguments with strict configuration.
Each role has a private temporary directory containing its Codex home,
a separate user home, working directory and process group. The owner allows
256 KiB of discarded stderr and
4 MiB of stdout per process. The work tree is sampled every 50 ms with
limits of 1,024 entries, 8 MiB per file and 32 MiB total. Sampling is not
a disk quota. Shutdown allows two seconds each for EOF, TERM and KILL.
Forced shutdown fails the trial. If group disappearance or directory
ownership is uncertain, preserve the work tree. Never delete a foreign
directory. Investigate a missing receipt or unresolved cleanup manually.
`receipt.json` records the packet digest, outcome, process count, group
disappearance and removal status. A new attempt needs a fresh packet.

The 2026-12-21 native trial stopped after one process. The group exited and
the owner removed the work tree. The receipt did not identify the cause.
An offline peer that creates a Codex-style helper symlink triggers the
storage guard. This reproduces a possible cause. All symlinks remain blocked.

New stopped receipts add `stopReason` for the first observed failure.
The owner uses `storage-symlink` for any symlink, `storage` for other scan
failures, `validation` for packet checks, `spawn` for process creation,
`assignment` for an invalid phase or changed input at admission or shutdown,
`output` for stream failures or limits, `timeout` for the exchange deadline,
`interrupted` for a stop signal, `cleanup` for shutdown or removal failures
and `unknown` otherwise. No path, exception text or stream content is saved.
Treat a missing reason on an older stopped receipt as unknown.

On 2026-12-21 the 20 launcher tests used synthetic packets and disposable
Python peers, including a two-process stdio exchange. No native process
was authorized. A successful transport receipt alone cannot satisfy the
ordinary-child milestone.

### One-child transport checks on 2026-12-27

The pinned release [declines to create helper aliases under its temporary
directory](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/arg0/src/lib.rs#L319-L337)
and [continues after warning](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/arg0/src/lib.rs#L150-L166).
Place each `CODEX_HOME` one level below that role's `TMPDIR`. Both directories
use mode 0700. Reject any link the process still creates. This change leaves
the cause of the December 21 stop unresolved.

The runner follows one ordered assignment. A fresh root uses its
[thread ID as its session ID](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/session/session.rs#L991-L1015).
Check that it is idle, uses the configured model and has
[no saved path](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/tests/suite/v2/thread_start.rs#L1282-L1316),
project or attachment. Bind the [turn reply](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/request_processors/turn_processor.rs#L778-L809)
and [turn notification](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/bespoke_event_handling.rs#L174-L201)
to the same ID in either order. A live parent must be waiting before child
admission. Refuse a reused parent thread before requesting a child turn.
Check the streamed answer and any final summary against the same result.
Require clean end of output after each turn. The original directory and file
stay open through shutdown so a same-byte replacement fails the last check.

On a stop, `lastVerified` records the last successful check, or `none` before
fixture creation. It distinguishes startup, the parent wait, the file read,
the staged report, the receipt read, child completion, delivery to the
parent's provider and the parent's completed turn. A completed turn can
still fail final input or cleanup checks. Older receipts omit this field.
Successful receipts stay unchanged.

Run `node --test docs/validation/research-runner.test.mjs` with Node 22.
Two simulated assignments returned distinct values to their original parents.
Neither prompt contained the value. A third assignment rejected the first
report before receipt or delivery. Offline peers also exercised both message
orders and rejected conflicting turns, changed files, mismatched IDs and
requests after completion. No simulated exchange enables the runtime.

### Native transport stopped during cleanup

On 2026-12-27 the owner approved one sealed test of Codex 0.173.0 on macOS
arm64, separately from the [private Rust decisions](2026-12-27-research-orchestrator.md).
The two App Server processes used the local scripted provider. The child read
the fresh file, staged its report and read the receipt. The original waiting
parent returned the matching version and value. Both output streams ended.

The launcher exited with status 1. The receipt records `outcome=stopped`,
`lastVerified=parent-completed`, `stopReason=cleanup`, `processes=2`,
`groupsGone=true` and `rootsRemoved=true`. The work directory was absent
on inspection. An offline check of `Owner.cleanup` reproduced those same
fields for three separate simulated outcomes. A nonzero process exit, forced
shutdown and an overdue reader were indistinguishable. A clean control passed.
The native cause remains unknown. Keep the strict cleanup check and distinguish
these cases offline before seeking another trial.

| Evidence | SHA-256 |
| --- | --- |
| Spent packet | `723f6a5e7c86dccf3423361559a4fd3df707feb7a0a485da14821b8971cd8c6f` |
| Receipt | `4c12a3a230d459a6155906e391298f5c018bc4c7c8b4ea1f06e0c52deefab004` |

This stopped trial counts as zero ordinary-child runs. The approval is spent.
Any further native attempt needs a fresh sealed packet and explicit approval.

### Reading shutdown failures

New stopped receipts include `cleanupFailures` only when a process or reader
failed to shut down cleanly. The first `stopReason` and the `lastVerified`
step still describe the trial. A denied child can leave the waiting parent
with a nonzero exit, for example. The original admission failure stays first.

| Key | Value | What the owner observed |
| --- | --- | --- |
| `parent` or `child` | `nonzero-exit` | The peer returned an error before escalation. |
| `parent` or `child` | `signal-exit` | A signal ended the peer before escalation. |
| `parent` or `child` | `forced-shutdown` | The initial grace period elapsed. The group disappeared after escalation, even if the peer then exited successfully. |
| `parent` or `child` | `group-unconfirmed` | The owner could not confirm shutdown. It preserved the work directory. |
| `readers` | `timeout` | At least one output reader missed the drain deadline. |

The [offline controls](../../validation/research-runner/test_launcher.py)
use disposable Python peers. They check simultaneous failures, an overdue
reader in a spent packet and a forced stop after the matching parent answer.
Successful receipts stay unchanged. These diagnostics omit raw exit codes,
signal numbers, identifiers and stream content. They cannot recover the
cause of the earlier native stop.

### Recovering when the receipt is missing

Treat a missing receipt as an unknown outcome. Keep the packet and any
remaining work directory for inspection. Never remove `spent` or repeat the
command. Even a matching parent answer cannot establish clean shutdown.

On 2026-12-30 two [offline controls](../../validation/research-runner/test_launcher.py)
tested this rule with disposable packets. When syncing `spent` failed, the
launcher stopped before starting the supervisor. The second control blocked
receipt creation after a clean two-peer exchange. In both cases the command
printed only `stopped` and exited with status 1. Both packets retained
`spent` and rejected replay before supervision.
These checks cover the running host. They cannot establish what survives
a power loss or what happened in a native trial.

### Native transport passed on 2027-01-02

The owner approved one fresh packet for the [runner at `47eeaecc`](https://github.com/Rambolarsen/orkworks/tree/47eeaecc33f4208a9bffa675fb1e540dfc915650/docs/validation/research-runner).
An independent check matched the five source files, interpreter, Codex binary
and directory identity to the seal before launch. Two Codex 0.173.0 App Server
processes on macOS arm64 each ran one turn against the local scripted provider.

The parent waited while the child read the fresh file, submitted its report
and read back the matching receipt. After the child completed, the original
parent received the event and returned the matching version and value.
The challenge file still matched after both processes exited without
escalation.

The launcher exited with status 0. Its receipt recorded
`outcome=transport-joined`, `processes=2`, `groupsGone=true` and
`rootsRemoved=true`. An independent check matched the receipt and spent
marker to the packet and confirmed that the work directory was absent.

| Evidence | SHA-256 |
| --- | --- |
| Spent packet | `d1e7cf24a0c43a49276ce1570cb0a86423466c95fab8e17a1c1b4aa6e5e1cb12` |
| Receipt | `e420fdbf13d715e4654655ec6084d9588b86f7dbda51897ccf187eee50546a7e` |

This result leaves the [December shutdown failure](#native-transport-stopped-during-cleanup)
unexplained. The approval is spent. The test used no hosted model and
launched no ordinary OrkWorks child. Both [live runs](2026-12-21-codex-research-round-trip.md#conditions-for-a-later-live-trial)
still require separate approvals.
