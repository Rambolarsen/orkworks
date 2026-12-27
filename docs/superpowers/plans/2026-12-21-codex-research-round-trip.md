---
type: Implementation Plan
title: Qualify one Codex research round trip
description: Verified offline controls for one assignment-bound file read and evidence needed for a real child report to reach the same parent.
tags: [orkworks, taskmaster, codex, validation]
status: stable
workflow_status: adopted-for-offline-preparation
---

# Qualify one Codex research round trip

The [scripted parent turn](../../validation/codex-173-orchestrator-qualification.md#scripted-parent-turn-completed-2026-12-21)
passed. The next [#610 milestone](../../../specs/taskmaster.md#first-milestone-one-codex-research-round-trip)
requires a child to discover a fresh value in its assigned worktree. A fixed
reply could pass a test that puts the answer in the prompt.

## Approved offline scope

The owner approved an **offline experiment only** with a separate fixture profile. Give
the child one argument-free OrkWorks tool that reads only `challenge.txt` from
its assigned worktree. Keep the three existing report tools. Exclude shell,
other filesystem access, editing and delegation. No native process, provider,
production capability, new persistent state or launch grant is in scope.

The [research role](../specs/2026-10-04-agent-role-configuration-design.md)
allows declared sources. The narrower [retained-file contract](../specs/2026-11-12-research-source-codecs-design.md)
supplies bytes at startup and rejects live paths. It cannot demonstrate this
read. Preserve its codecs and rejection tests. A production tool or change to
that contract needs separate design review.

## Offline implementation

1. In `docs/validation/`, add a self-contained Node test alongside
   `research-startup-components.test.mjs`. Use two temporary fixture roots
   and independent random 128-bit values encoded as 32 lowercase hex digits
   plus LF. Bind each expected digest to its root, assignment, plan revision
   and launch generation. Keep contents out of both prompts, startup data,
   scripted responses, diagnostics and receipts. Check this before reading.
2. Test the proposed reader against a held root directory and fixed basename.
   Reject arguments, wrong authority, substitution, links, nonregular files,
   unexpected size or syntax and digest mismatch. Check the opened object
   before returning bytes. Fail closed where safe opening cannot be shown.
   Do not treat a path string comparison as confinement.
3. In a test double, deny approval and count zero launch requests. With a
   simulated grant, require the read before accepting the assignment's report.
   Replay the first report under the second generation, including a retry
   with its original key. Assert that the current result version and event
   cursor stay unchanged. Check an exact duplicate cannot advance twice.
4. Run the new test and the baseline below. Retain counts and fixed failure
   categories only. Delete temporary roots on every exit and fail on cleanup
   uncertainty. Remove the isolated test to roll back. No data migration.

## Existing evidence and gaps

On 2026-12-21 all 355 baseline tests passed with Node 22 from the repository root.

```bash
node --test docs/validation/research-{startup,chain,authorization,stage-report,post-report,continuation,completion}-components.test.mjs
```

These tests reject a live read path, wrong original approval, foreign parent
generation, revoked authority and stale task version. They exercise supplied
records. They do not count actual launches or prove delivery. The older
[parent continuation witness](../../validation/parent-codex-continuation.md)
cannot establish those properties for the pinned build.

## Offline result on 2026-12-21

Run `node --test docs/validation/research-file.test.mjs` alongside the baseline.
All 13 new tests passed on macOS with Node 22 (368 combined). Denied approval
produced zero simulated launch requests. Each accepted report advanced the
simulated result version and event cursor once. A stale report, including
one with the original retry key, could advance neither.

The test uses private temporary directories and synchronous relative opens
in an isolated test process. It checks directory and file identity against
held descriptors, rejects links and validates the bounded bytes. The reader
is enabled only on macOS and Linux. Other platforms deny admission and skip
the POSIX cases. The disabled-reader case runs everywhere. This experiment
does not qualify a concurrent runtime, Git isolation or a native tool channel.
No provider or child was started.

## Offline first report on 2026-12-27

The one-file test now submits the full `submitResearchReport` request to the
[captured report checker](../../validation/r2-report-components.mjs). This
fixture expects one finding marked `established`. Its answer must match the
32 hexadecimal digits from the file. The evidence digest covers all 33 bytes,
including the trailing LF. The fixture rechecks the original directory,
file and bytes before it publishes the first report in memory.

The simulated context supplies task version 7 in the
[normal trace](../specs/2026-11-12-research-input-control-prefix-design.md#proposed-normal-version-trace-and-local-effect-contract).
When readiness comes first, the fixture supplies version 8. In that case
the initial version 1, frozen reservation version 2 and earlier version 7
all fail. The report version starts at 1 in both cases.

All 21 file tests passed on macOS with Node 22. A substituted file or root
between read and submission left the report version and simulated event
cursor at zero. An exact retry returned the same report head. A changed
report with a fresh digest under the same key, a stale task version and
the previous launch generation all failed without advancing either counter.

The fixture supplies synthetic assignment and revision identities. It proves
no Git provenance, live authority, parent delivery or task completion.
The [retained-file startup checks](../../validation/research-startup-components.test.mjs)
still reject live paths.

## Conditions for a later live trial

Keep the [runtime units](2026-09-26-taskmaster-orchestrated-child-sessions.md#runtime-planning-boundaries)
gated. First qualify native tool restrictions and same-parent events, review
the runtime design and recovery path, and pin the build, provider and model
identities. The offline test cannot authorize a trial.

- Create a disposable clean fixture base with a fresh challenge before plan
  review. Show its digest. The parent proposes one task with a live-child
  ceiling of one. Require Electron-main approval of the exact immutable
  revision before creating any plan branch, worktree or child. Recheck the
  server grant, repository and source worktree identities, lease, base,
  clean state and unique destination at admission.
- Launch one ordinary child. Verify the read, authenticate the report against
  the current assignment and generation, then observe delivery to the same
  parent through the machine-readable channel. On a gap require authoritative
  refresh. Compare the parent's version-bound result with the fixture.
  Neither a report alone nor terminal text proves synthesis.
- Verify unchanged worktree contents and matching child lineage and result in
  the UI. Finish research at the exact version. Verify revocation and cleanup.
  Stop on failure with the last verified step and no automatic retry. Require
  two successful runs with independent approvals and different values.

## Plan review

For the offline slice, dependencies are 2/5 (Node and local filesystem),
blast radius 1/5 (isolated tests), state 2/5 (temporary files), reversal
difficulty 1/5 (remove fixture), and uncertainty 4/5 (safe file opening across
platforms). Scope and pass criteria are bounded. Coverage ends at simulated
delivery. The owner accepted this scope on 2026-12-21. Native isolation and
recovery remain open investigations.
