---
type: Implementation Plan
title: Drive the isolated Codex research qualification
description: Approved test runner scope, transport joins and failure checks before any native execution decision.
tags: [orkworks, taskmaster, codex, validation]
status: stable
workflow_status: approved
---

# Drive the isolated Codex research qualification

For [#610](https://github.com/Rambolarsen/orkworks/issues/610), build a test-only
driver that can distinguish delivery to the original parent from a replayed
answer. The owner approved building this driver on 2026-12-21. No native
execution, grant, ordinary task allocation or production authority is approved.
The [milestone](../../../specs/taskmaster.md#first-milestone-one-codex-research-round-trip)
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
   process, binary, approval, lifetime and cleanup responsibility. Provide
   no launch command. Use private synthetic homes, local scripted Responses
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
1/5 (remove the fixture), uncertainty 5/5 (native wire shapes unobserved).
The offline scope and rollback are bounded. Exact tool naming, output framing,
effective permissions and lifecycle cleanup still need native evidence.
A future owner must separately seal the executable and fixture, enforce
one-shot approval, budgets, process-group cleanup and the exact UI grant
before any real child admission. No fixture receipt establishes those facts.

## Runner contract and offline result

**Ready for offline regression testing. Investigate native dynamic tool compatibility
before preparing a launch packet.** The driver in `docs/validation/research-runner/runner.py`
takes an asynchronous `connect(role, home, cwd)` function that supplies a dedicated
App Server reader and writer. Its only shipped implementation uses simulated
peers over socket pairs. There is no native launcher. The caller must own the
streams' processes, isolate their environment, honor cancellation and arrange
shutdown before temporary storage is removed. Do not connect an ordinary user
session. Neither directory permissions nor loopback URLs isolate a hostile
process running under the same user.

The parent requests `wait_for_run_event` before the child connects. The child
uses the following plain function names only in this fixture.

| Wire name | Synthetic operation |
| --- | --- |
| `context_read` | Get the fresh assignment generation |
| `challenge_read` | Read the pinned file with no arguments |
| `report_submit` | Match generation and value, then stage version 1 |
| `receipt_read` | Check that version 1 is staged |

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

Ready for offline testing. Exercise both roles, the former MCP endpoint,
catalog and event drift, timeout and cleanup with synthetic peers. The POSIX
fixture skips Windows. Roll back by reverting the fixture revision. Never
fall back to the MCP route on rejection. Native delivery, actual catalog
contents and process cleanup remain unverified.

### Offline evidence on 2026-12-21

The simulated peers joined all five calls. All 38 rejection cases reached
their intended fault and stopped. A second parent request while the child
was starting stopped the exchange before the challenge read. The tests
also covered timeout and socket cleanup. For provider history the driver
accepts plain text or one structured text item and checks optional
[generated item IDs](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/thread-context-ids/src/lib.rs#L25-L29)
separately from the required call ID. No native process ran.
