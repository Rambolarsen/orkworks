---
type: Design and Implementation Plan
title: Qualify a longer Windows uncommitted Changes capture budget
description: Proposed Windows-only cooperative deadline, authority boundaries, and qualification for ordinary worktrees that exceed the current capture budget.
tags: [orkworks, git, windows, performance, implementation]
status: draft
workflow_status: accepted
---

# Qualify a longer Windows uncommitted Changes capture budget

**Owner accepted the scoped policy on 2026-12-05.** See the [approval and implementation claim](https://github.com/Rambolarsen/orkworks/issues/2989#issuecomment-7436697354). The proposal was originally prepared for [#2989](https://github.com/Rambolarsen/orkworks/issues/2989), refining the [reported Windows measurements and proposed decision](https://github.com/Rambolarsen/orkworks/issues/2989#issuecomment-7435816695). The [accepted Changes specification](../../../specs/session-git-changes.md#retrieval-and-bounded-authority) and [ADR 0091](../../adr/0091-read-only-session-git-changes.md) were unchanged in the proposal-only PR. The later owner approval covers the scoped source implementation; native Windows execution and qualification remain separate gates.

## Outcome and evidence

Enable a complete, accurate Uncommitted changes inspection of an ordinary Windows worktree that currently runs out of time, retaining the same bounded read authority. A failed or incomplete inspection remains explicitly unavailable or partial, not clean.

The issue records debug and optimized Windows source probes reaching the five-second traversal budget before the candidate limit. In one optimized instrumented run, 2,284 pinned opens consumed 3.417 seconds cumulatively, with 1,736 visited leaves before expiry. This supports examining the time ceiling rather than enlarging file/count limits or removing pinned opens; it is not a qualification of the complete app, a prediction that 20 seconds will suffice, or a hard-deadline measurement. Source routing was inspected at `0ebbea28` on macOS; no new Windows probe ran.

## Accepted decision

| Operation | Cooperative time policy |
| --- | --- |
| Windows Uncommitted capture | One **20-second** elapsed-time ceiling from entry to `capture_commit`, before repository discovery, shared by its capture stages and worktree traversal/streamed equality reads. |
| Unix Uncommitted capture | Preserve the current five-second policy and behavior. |
| Branch/single-commit comparison and base/commit enumeration, all platforms | Preserve current five-second policy and behavior. |
| Branch-document inspection and standalone bounded content/control reads | Preserve current policies; the shared walker retains its existing default for those callers. |

The Windows-only duration is a code-owned constant selected from the actual host platform and existing comparison kind. It is not a new setting, query argument, environment override, retry policy or authority token. The capture deadline is monotonic and never reset at traversal start, per directory, per file, per hashing pass, or at patch rendering. Existing handler subject resolution, serialization and final source-identity checking surround the capture; a twenty-second cooperative ceiling is not a twenty-second end-to-end response SLA or hard preemption of a blocking library/OS call. Check before/after potentially blocking capture stages and before publishing a complete result. Never turn deadline expiry into an empty clean diff; use the existing explicit unavailable outcome when the captured membership or identity is incomplete and the existing partial/unknown outcome only when the captured subset is authoritative. An expired capture must not reach the handler as a complete result; the existing final workspace/subject and ref checks continue to reject stale publication.

Preserve all count, file-size, aggregate I/O, patch, control-copy and snapshot limits, scratch-only computation, read-only access, symlink/reparse-point/no-follow containment, tracked/ignored/index and CRLF semantics, no external filters or commands, session/effective-root/HEAD/base checks, and exact authenticated read routes. No filesystem optimization that widens read authority is in scope.

## Why this boundary

- Current `git_changes::capture_commit_inner` starts an elapsed timer before repository open, but `git_changes_fs::walk` owns a separate traversal start and hashing checks. Changing a global five-second constant would also change branch-document scans; only the Windows Uncommitted caller should supply the longer shared deadline. Preserve the default walker and content-read entry behavior for other callers. One private capture budget value is preferable to multiple independent timers or caller-configurable durations.
- The current authenticated handler admits one capture with a busy guard held by the blocking worker through completion. Electron `workspaceRuntime.runReady` fences workspace generation and aborts its fetch on replacement; an abandoned renderer selection ignores the late result but does not interrupt blocking Rust work. A longer capture can therefore hold the same admission slot longer, including after a user navigates away. Preserve retryable busy, stale-response rejection, explicit Refresh and generation/root checks; do not queue, auto-retry or introduce a second worker. No fixed Electron request timeout was found in the Changes transport. Native UI responsiveness and busy recovery remain qualification gates.
- Keep five seconds and return explicit failure is safer operationally but does not improve the reported successful-capture rate. Removing pinned opens, relying on unchecked paths, or increasing candidate/byte limits would change the accepted authority and is out of scope. A measured longer cap with unchanged authority is the proposed constrained alternative; if representative worktrees still fail or the longer busy interval is unacceptable, retain the existing policy and come back with evidence instead of increasing again.

## Implementation and qualification plan (after approval)

1. **Contract and policy.** Amend the relevant accepted spec and ADR 0091 to record the approved Windows Uncommitted-only exception, shared budget start and busy/cancellation caveat. Add deterministic policy-selection and aged/injected-start tests in `git_changes.rs` before implementation: only Windows Uncommitted selects 20 seconds; all other comparisons and platform/default walker callers keep existing five-second behavior. Preserve existing test diagnostics, failure stages and fixed budget-reason labels.
2. **Propagate the budget through the existing capture.** Keep `git_changes.rs` as the comparison-policy owner and `git_changes_fs.rs` as the anchored filesystem traversal/streaming-read owner. Pass the same immutable elapsed deadline through the Windows Uncommitted path: open/baseline/tree setup, scratch/control preparation, candidate walk, equality reads, late tracked comparison, rendering and final complete-capture/identity check. Use the existing shared walker default for branch documents and standalone reads; add a narrowly scoped entry only where needed. No change to native open flags, path resolution, scratch controls or authorization. Deterministic reduced/aged-budget tests must prove expiry in an early phase consumes remaining traversal budget, capture cannot reset a deadline, streamed reads stop cooperatively, and incomplete work cannot report clean or publish a complete snapshot. Preserve candidate/byte caps and existing mode/EOL/ignore/no-follow/ref-change, branch-document and committed comparison regression tests.
3. **Verify the existing UI/worker contract.** Through the real handler and desktop bridge tests, hold a capture and exercise concurrent request busy, workspace/source replacement, selection/comparison change and explicit Refresh after worker release. Check the longer path still has exactly one admitted capture and no stale result; no new UI or IPC configuration, automatic retry, deadlines for unrelated requests or destructive action. Keep existing error and partial messages clear. A user leaving the panel can ignore a result but must not imply hard cancellation; a stale request cannot become current or satisfy the refreshed panel.
4. **Native Windows qualification before enabling/merge.** Owner-authorized Windows x64 local fixed-storage fixture only; use disposable representative ordinary worktrees, not the owner's active working copies. Record exact source, build architecture, debug and optimized configurations. Compare paired five-/twenty-second candidate builds with identical clean and controlled staged/unstaged/new/ignored fixtures, under the same bounded candidate/byte conditions; confirm complete clean only when all inspected, exact expected deltas for modified case, and explicit incomplete outcome when intentionally exhausted. Retain only counts, stage durations, completion/partial category, and process timing; no file contents or credentials in evidence. Verify user-visible Changes loading/Refresh and busy/cancellation recovery without claiming hard preemption. A representative ordinary workload that failed the five-second control must complete correctly with the proposed cap in debug and release. If it fails again, or introduces unacceptable blocking, stop and retain the five-second policy; do not increase again or qualify by synthetic timing alone. No native Windows launch or execution is authorized by this plan.
5. **Verification and integration.** Run focused Rust Git Changes/branch-document/handler and relevant desktop transport/selection tests; full `bash scripts/verify-repo.sh`, documentation checks and current-diff review, required CI, and native Windows qualification evidence. Any source decision that changes the proposed authority, count/byte policy or deadline requires review before implementation. Treat a candidate that passes only macOS/hosted compilation or synthetic tests as unqualified for the Windows behavior. Revert the scoped duration/deadline change on failed qualification; there is no durable migration or data conversion.

## Plan review

Scope, clarity, coverage and verification: the proposal binds one observed failure mode to one comparison/platform, retains the accepted read authority and isolates the shared walker default. Every required outcome has a check in steps 1–5. Review found a material risk in treating Electron abort as Rust cancellation; the proposed contract explicitly retains the admitted worker and busy/retry behavior, with native recovery evidence required. A single shared deadline must be demonstrably non-resetting and cannot silently expire into a complete result. No other budget or application architecture change is needed.

| Risk dimension | Rating | Rationale |
| --- | ---: | --- |
| Dependencies | 4 | Rust capture and shared walker, existing desktop bridge; independent native Windows evidence required. |
| Blast radius | 3 | Shared filesystem helper; unchanged default wrapper and platform/comparison tests constrain it. |
| State changes | 2 | Ephemeral capture only; no storage/API/schema changes. |
| Reversibility | 1 | Revert scoped duration/deadline source and spec; no durable state migration. |
| Uncertainty | 4 | Native 5-second failure proven, 20-second completion and busy usability not yet proven. |
| Total | 14 | Readiness is not approval. |

**Disposition: Ready for the accepted source implementation; native Windows qualification remains gated.** The owner approved the longer Windows-only deadline and potentially longer single-worker busy interval. Native Windows execution and evidence remain separate from macOS source implementation. Do not enable or merge the runtime exception before the required native evidence.
