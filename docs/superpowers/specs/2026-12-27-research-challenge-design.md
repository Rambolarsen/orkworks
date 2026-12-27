---
type: Design
title: Verify the file read in a Codex research round trip
description: Which observations tie a fresh challenge to the original assignment, the first report and the same parent's result.
tags: [orkworks, research, codex, orchestration]
status: stable
workflow_status: accepted
---

# Verify the file read in a Codex research round trip

On 2026-12-27 the owner accepted [ADR 0162](../../adr/0162-one-file-research-qualification.md)
and this qualification path for the first milestone in the
[orchestration extension](../../../specs/taskmaster.md#proposed-ordinary-child-orchestration-extension)
under [#610](https://github.com/Rambolarsen/orkworks/issues/610). The
[private reader plan](../plans/2026-12-27-research-challenge.md) covers
only the read and decision checks below, using supplied authority and
temporary files. All live steps remain gated.

## Approaches

The [retained-file contract](2026-11-12-research-source-codecs-design.md)
requires all approved captures at startup. Withholding a capture would break
that contract. The [sidecar verifier](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/approval.rs)
accepts only its original plan kind. Keep that rejection and the
[startup tests](https://github.com/Rambolarsen/orkworks/blob/main/docs/validation/research-startup-components.test.mjs).
A general filesystem tool would also grant more access than needed.

Use a distinct profile with the three existing research report operations
and one argument-free read of `challenge.txt`. The [Node test](../plans/2026-12-21-codex-research-round-trip.md#offline-first-report-on-2026-12-27)
checks a full report with supplied identities. The [scripted transport](../plans/2026-12-21-codex-research-runner.md#native-transport-stopped-during-cleanup)
uses the name `challenge_read` and reached a matching parent answer before
cleanup failed. Neither is an ordinary child or a qualified adapter.

## Before a live read

A fixture preparer creates a clean disposable base before proposal. Its
tracked file contains 16 fresh random bytes encoded as 32 lowercase hex
digits followed by LF. Check the blob at that revision. Show the full
revision, exact path, length and SHA-256 of the 33 bytes. Exclude the answer
from both prompts, automatic startup content and scripted replies. Stop
if delivery cannot be checked.

Bind the distinct profile, question, tools and source details to the exact
reviewed revision alongside the [required plan fields](../../../specs/taskmaster.md#run-and-plan-authority).
Show the pinned Codex build, provider, model, approved instructions and
effective permissions. The research role may read only that file through
the host. No shell, editing, other files, external access or delegation.
Disclose residual ordinary-user access under the [role rules](2026-11-02-native-role-guardrails-design.md).
Unknown required tool mapping or content delivery blocks launch.

Require one task, one group and a run and plan limit of one. Electron main
approves the exact revision before creation of any plan branch, worktree
or child. Revalidate the server grant, lease, workspace, repository family,
source worktree, base, clean state and destination at admission. Preserve
durable reservation, allocation and spawn ordering. The allocator supplies
the original directory under the selected workspace owner. Never accept
a child-supplied path or choose a directory by matching contents.

## Bind the file and the answer

Keep the allocated directory and its single regular file open by handle
before spawn. Tie them to the original reservation, allocation, attachment
and proposed generation. Only the matching observed running child may read
once. Check current assignment and read authority independently of report
credentials. An approval receipt, a grant to launch or a parent request
cannot supply that authority.

Recheck the current destination against the held directory. Reopen only
the fixed name relative to it. Compare the open object with the original
handle, reject links or drift and verify the exact line before disclosing
its 32 digits. Recheck the directory, file and bytes before first publication.
These observations cannot detect every intervening edit or prove Git
ownership. The live owner separately verifies unchanged worktree contents.

Require a [first child report](../../validation/first-report-producer-contract.md#exact-first-report-request-and-acceptance-order)
for this assignment and generation at its current task version. Require one
established answer for the question. Its reference must identify the approved
file and revision, `bytes:0-33` and the original digest. Compare the answer
to the 32 digits actually read. Recheck current authority before exact receipt
lookup. A duplicate cannot reopen the file or advance the event cursor.

## Completion and failure

Require the original parent to receive the event through a verified channel,
refresh on a gap and return the matching answer in its version-bound result
after readiness. Verify child lineage and matching result in OrkWorks.
Finish through the exact-version research-only UI action. Repeat with
a new value, approval and child. Preserve ordinary sessions and worktrees
for manual management.

On loss of authority, ambiguous identity, failure or restart, close the
handles and stop at the last verified step. Never reconstruct a read from
a path or report, relaunch, release an uncertain slot or remove a worktree.
Preserve [ordinary recovery](../../adr/0077-taskmaster-orchestrated-child-sessions.md)
and existing receipt rules. Keep raw values out of diagnostics. The live
report and result would contain the answer and require bounded retention
and deletion controls.

## Remaining gates

The [ordinary bridge](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/session_application/research_bridge.rs)
cannot yet obtain the required durable preparation proof. The
[storage opener](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs)
rejects unqualified profiles. Separate review must cover the distinct source,
configuration, approval and custody records, the live read and report owners,
[atomic cutoff](2026-11-30-first-research-report-cutoff-design.md#qualification-route-preflight),
native tool and event evidence, recovery and the [runtime units](../plans/2026-09-26-taskmaster-orchestrated-child-sessions.md#runtime-planning-boundaries).
This design issues no credentials or native budget.
