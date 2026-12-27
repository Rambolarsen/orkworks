---
type: Implementation Plan
title: Decide the next step for one research child
description: A private Rust decision model for a single research proposal, its original attempt and the parent result, with no launch authority.
tags: [orkworks, taskmaster, research, orchestration]
status: stable
workflow_status: approved
---

# Decide the next step for one research child

For [#610](https://github.com/Rambolarsen/orkworks/issues/610) and
[#738](https://github.com/Rambolarsen/orkworks/issues/738), make the
[first milestone](../../../specs/taskmaster.md#first-milestone-one-codex-research-round-trip)
testable in the sidecar. Given a single research task and a live-child limit
of one, the decision model must reproduce the sequence from proposal through
explicit research-only finish. A stale approval, duplicated reservation or
replayed report must never advance the run.

## Boundary

On 2026-12-27 the owner approved this private, data-only Rust component
under [#4002](https://github.com/Rambolarsen/orkworks/issues/4002). No process,
filesystem operation, storage reader or writer, network route, credential,
desktop control or change to ordinary session behavior. Its decisions carry
no authority. Keep the [storage opener](../../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs)
closed. The [ordinary bridge](../../../crates/orkworksd/src/session_application/research_bridge.rs)
checks a live session at a point in time. A stored approval, an isolated
[transport result](2026-12-21-codex-research-runner.md) and a bridge check
cannot stand in for a fresh grant. Keep the runner separate from product code.

Use the [accepted lifecycle](../specs/2026-10-04-orchestrator-preparation-design.md#logical-lifecycle-acceptance--2026-11-08),
[original attempt](../specs/2026-11-12-research-input-control-prefix-design.md#proposed-normal-version-trace-and-local-effect-contract)
and [coordination rules](../specs/2026-11-15-research-continuation-design.md#parent-coordination-request-and-original-receipt-proposed).
Reject unsupported multi-task, replacement and execution paths. Avoid a second
serialized plan or ledger. The existing generic coordinator lacks the research
bindings, so do not convert its recommendations into approvals.

## Implementation and checks

1. After scope approval, track this component separately under #610. Register
   private `taskmaster/orchestration.rs` in `taskmaster/mod.rs` and put tests
   in `taskmaster/orchestration/tests.rs`. Start with a test for the full
   accepted sequence. Use typed immutable bindings for the original run,
   workspace and repository, parent generation, plan revision, inputs,
   configuration, task and destination. Decisions consume supplied evidence.
   No external caller can issue a grant through this module.
2. Implement `ResearchRun::apply(&mut self, event: Event) -> Result<Decision, Refusal>`.
   Distinguish current parent planning, exact UI approval and current grant
   evidence. Require the matching review, unchanged inputs and a free slot
   before reservation. Track reservation, allocation intent and result,
   attachment, spawn intent and actual attachment separately. Consume the
   slot at reservation. Retain it through unknown outcomes and live results.
   Preserve frozen assignment versions separately from bounded live versions.
3. Check report generation and live version before accepting a report.
   Keep report, turn readiness and explicit parent result separate. Preserve
   the first valid readiness source. Require a matching report and readiness
   for success. A blocked or failed result stops further admission. Research
   completion ends the grant. Only exact, current UI finish or cancellation
   ends the run here. Losing the parent or workspace fences authority. No
   implicit restore, retry, worktree removal or execution-plan approval.
4. Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd taskmaster::orchestration`,
   then the sidecar checks and `bash scripts/verify-repo.sh --rust`. Test
   exact retry versus conflicting bytes, admission twice, capacity, stale
   versions and generations, denial at every irreversible boundary, report
   before readiness and the reverse, terminal exit without success,
   ambiguous spawn, overflow, cancellation and finish. Assert unchanged
   state on rejection. Reverting the private module needs no migration.

## Review

The [decision model](../../../crates/orkworksd/src/taskmaster/orchestration.rs)
accepts one original reservation, first report, first summary and explicit
research-only finish or cancellation. The [tests](../../../crates/orkworksd/src/taskmaster/orchestration/tests.rs)
use supplied identities and evidence. They check that the live task version
advances independently of the frozen assignment and that exact retries return
the original receipt without changing the run. The trusted UI can read its
closure receipt after parent and child authority ends. No caller can use this
module to launch a process or restore a grant.

Dependencies 3/5 for
accepted contracts and supplied evidence, blast radius 1/5 for a private
module without callers, state 1/5 for in-memory decisions, reversibility
1/5 for removing the module, uncertainty 3/5 for unqualified live evidence.
The [remaining qualification gates](../../validation/first-report-producer-contract.md#remaining-gates-transferred-unchanged)
still apply. A real transaction must recheck authority and commit its effects
before allocation or spawn. No in-memory decision can prove that happened.
