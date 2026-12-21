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

## Design and implementation

1. In `docs/validation/research-runner/`, give an external owner the two
   role configurations and consume App Server streams. The owner retains
   process, binary, approval, lifetime and cleanup responsibility. Provide
   no launch command. Use private synthetic homes, local scripted Responses
   and separate unguessable loopback routes. Preserve the existing parent-only
   [0.173.0 fixture](../../validation/codex-173-orchestrator-qualification.md).
2. Restrict the child MCP catalog to a no-argument challenge read and context,
   submit and receipt operations. Bind the fresh challenge to a held private
   directory and file, check identity and digest, and deny substitution.
   Disable shell, patching and delegation. Reject extra tools. Keep the
   parent's event operation separate. Never supply the answer in a prompt.
3. Require the same thread and turn, correlated successful MCP calls and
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

Dependencies 3/5 (pinned App Server, MCP and Responses), blast radius 1/5
(test fixture only), state 2/5 (temporary files and sockets), reversibility
1/5 (remove the fixture), uncertainty 5/5 (native wire shapes unobserved).
The offline scope and rollback are bounded. Exact tool naming, output framing,
effective permissions and lifecycle cleanup still need native evidence.
A future owner must separately seal the executable and fixture, enforce
one-shot approval, budgets, process-group cleanup and the exact UI grant
before any real child admission. No fixture receipt establishes those facts.

## Runner contract and offline result

**Ready for offline regression testing. Investigate native catalog compatibility
before preparing a launch packet.** The driver in `docs/validation/research-runner/runner.py`
takes an asynchronous `connect(role, home, cwd)` function that supplies a dedicated
App Server reader and writer. Its only shipped implementation uses simulated
peers over socket pairs. There is no native launcher. The caller must own the
streams' processes, isolate their environment, honor cancellation and arrange
shutdown before temporary storage is removed. Do not connect an ordinary user
session. Neither directory permissions nor loopback URLs isolate a hostile
process running under the same user.

The parent requests `wait_for_run_event` before the child connects. The child
uses the following short MCP names only in this fixture.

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

Tests exercised a successful transport join, 21 rejection cases and a timeout
with the parent waiting. They check closed streams, listener shutdown and
temporary directory removal. The POSIX fixture skips Windows. No native
process was started.

The pinned [Codex tool planner](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/tools/spec_plan.rs#L1234-L1254)
registers resource discovery and reading when MCP servers are present.
The [host tool policy](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/ext/extension-api/src/tool_policy.rs)
defaults to no allowlist. The server's own four-tool list cannot establish the
full provider catalog. An extra resource tool stops the fixture. Verify a
supported way to restrict the native catalog before spending a trial approval.
