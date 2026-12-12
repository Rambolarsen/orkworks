---
type: Implementation Plan
title: Brain report run-admission coordination prerequisite
description: Dormant process-local run-side reservation witness and staged coordination boundary for #2173, with no live expiry reservation or deletion.
tags: [orkworks, taskmaster, retention, privacy, admission, storage]
status: draft
workflow_status: registry-witness-implemented-review-gated
---

# Brain report run-admission coordination prerequisite

Tracking [#2173](https://github.com/Rambolarsen/orkworks/issues/2173) and the
[scoped claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7620448536).
The owner said “Lets keep going” to the next non-destructive coordination
prerequisite after #3266. Use the [accepted prerequisite-only design](../specs/2026-12-11-brain-report-expiry-recovery-design.md)
and [source custody map](2026-12-11-brain-expiry-custody.md). Nothing here grants
live reservation, receipt/enrollment, deletion, setting changes, migration,
backup rotation, Windows support or activation.

## Admission contract for later integration

Source inspected at `08c23227c151462ea2e3d4a39beda084062ca038`, including the
actual `taskmaster/brain_analysis.rs`, recommendation `store/operation.rs`,
`taskmaster/assessment_access.rs`, `session_application.rs`,
`session_application/recommendation_delivery.rs`, `runtime/retention.rs`,
`runtime/workspace_gc.rs` and privacy dispatch/settings owner boundaries.
The earlier reserved-reader witness established a process-local owner that can
hold strict read custody, but would refuse ordinary competing graph writes.
Do **not** simply hold that graph owner until a future commit.

Use existing logical operation owners rather than a global mutex around file
I/O. At the eventual qualified account owner, reserve one account transaction
slot, selected adopted lease/instance/root, run-side lane and graph/evidence
admission before claiming the strict graph operation. Begin all-or-none:
nonblocking claims, release partial reservations on failure, and revalidate
selected owner and complete inventory after admission. A memory permit travels
with the actual worker until I/O settles; no application mutex/PTY/privacy
persistence guard crosses I/O waits or client cancellation. Claims must be
nonblocking under existing lock order; never wait while holding a partial
reservation to acquire another. Retain lease independently of workspace
selection; switch/cancel/revoke invalidate pre-effect authorization, and once
future authorization has linearized, preserve immediate privacy denial while
settling truthful outcome. Account/process serialization, identity and
receipt/restore proof remain unimplemented prerequisites, not properties of a
local run lane. No new lock hierarchy or general-purpose reservation API is
exposed by this first witness. Existing lock ordering is not changed; any
future admission must capture identity outside the registry lock and never
enter that lock while holding the workspace/graph/privacy guards.

| Logical operation | Required later admission boundary and safe contention behavior |
| --- | --- |
| Manual/background Brain run | Actual `admit_run_internal` holds `RunRegistry` then revalidates selected workspace, evaluates background guardrails, reserves usage, persists `Running`, inserts active and in-flight, and spawns. Check reservation in the same registry lock before any report read under this admission, usage reservation, `save_run`, provider launch or registration. Existing preflight config/knowledge/privacy receipt is not provider dispatch. A refused attempt is transient unavailable with no run ID/terminal record; background returns `Blocked` rather than latching `Started`/`UpToDate`. An admitted run wins through the existing registry lifetime, including cancellation removing active before in-flight drains. This is not proof of physical settlement: `ActiveRunGuard` belongs to the outer Tokio task, which awaits separate blocking publication and privacy-spawn workers that can outlive outer-task drop; child reap and stream abort are bounded. A future worker-owned custody permit must travel into every native/blocking worker until settlement, including runtime shutdown. Do not hold graph owner against an admitted run. |
| Graph read/recovery/write and recommendation delivery | `RecommendationStore::open/list/get` may recover or migrate; every ordinary mutation uses `Owner::claim`. A future app-level logical permit must span complete workflows (prepare/accept, PTY delivery acknowledgement, completion/rollback, evaluator list plus write, orphan cleanup) rather than only individual graph calls. Retry/defer before first effect, outside workspace/session guards. `settle_recommendation_delivery` already waits on Busy outside workspace lock, preserving original delivery guard; do not interrupt a delivered action or introduce terminal Busy failures. Readers that can mutate count as writers. |
| Privacy revocation and settings reconciliation | Inference authority's `locally_denied`, current admission and publication checks are independent. Do not treat inference consent as deletion consent or wait for expiry to deny new dispatch. Revoke/selection/trust change invalidates confirmation before effect; later reconciliation may remain pending, never falsely report a durable settings update. `reconcile_settings` under persistence/workspace guards opens other workspace roots via `reconcile_known_workspaces` without acquiring those roots' leases. Future admission must resolve qualified inactive-root/account ownership before mutations, retry after guards release, and preserve current privacy denial; selected-root lease and an in-process `Owner` do not protect another process. No changes here. |
| Ordinary retention and Forget | In `runtime/retention.rs::delete_session_evidence`, observations/events/last-active and session record removal precede final recommendation cleanup; two immediate attempts at graph cleanup can fail with `record_removed=true`. Admit or defer at the outer operation before **any** existing destructive effect, not at late graph call; retain through all effects and settlement, preserve existing failure semantics and unrelated session/PTY availability. SQL cutover/journal ownership is separate, unsupported for expiry. |
| Workspace adoption, re-adoption, GC and projections | `preflight_workspace_stores`, orphan scrub/recovery and settings reconciliation are graph effects; switch/shutdown request cancellation and wait only for a bounded drain; the caller drops the retired lease even on timeout. GC acquires lease through removal. Fence these before effects without waiting under workspace lock. Old lease/instance and pending worker remain bound, not retargeted or force-cancelled. Status currently defaults failed loads; future pending/authority state must fail closed, invalidate stale projection results with workspace instance/generation and reject stale cache responses. This witness does not change status/preview/UI. |

Later delivery units must prove each logical caller participates, including races
with another sidecar, newly adopted root, privacy revoke, session cleanup,
settings persistence, action delivery, timeout and restore. Only then combine
run and graph lanes and qualify durable receipt and checked native replacement.
The first process-local run seam below is independently reviewable and leaves
all other owners and existing product preview behavior unchanged.

## First synthetic-only run-lane witness

`RunRegistry` already owns `active` and `in_flight` and a monotonic optimistic
preview generation. Implement a narrowly private reservation identity for one
synthetic worker per manager, storing the selected path and metadata root. The
registry retains a `Weak` reference, the actual held work retains its strong
`Arc`; expiry reservation release is just dropping that last strong owner (no
mutex acquisition/IO in Drop). Test-only admission uses `runs.try_lock()` once,
refuses if another reservation exists or any active/in-flight run matches
selected path **or** metadata root, and publishes the weak reference under the
same lock as actual run admission. Root/path are captured from a known fixture,
not evidence of canonical/native identity. Do not accept caller-supplied
paths at a future product boundary. One reservation per manager is not proof
of one account slot across processes.

Actual `admit_run_internal` checks whether the held reservation matches the
captured selected workspace path or report root under the registry lock,
before background guardrail/report read, budget reservation and `save_run`.
Return `unavailable` with fixed busy reason and no run ID, `Blocked` for
background; do not persist `Failed`, consume usage or latch an observed input.
Outside tests no reservation can be minted; default weak is empty. No product
caller, route, schedule, settings/authority change, or persisted field.
Existing optimistic preview generation and normal run/list/finalize/cancel
remain unchanged when there is no live reservation. This is **not** the final
expiry confirmation invalidation, projection generation, or physical settlement
protocol. The existing `test_state` fixture has no adopted native identity or
workspace lease and no attached privacy authority; it exercises the real
registry/admission/ordinary synthetic publisher, not the guarded dispatch or
lease-release/cross-process paths.

- [x] TDD: add a test-only provisional reservation helper; first red test uses
  the actual manual/background admission on a fully configured temp signed
  knowledge/CLI fixture. The stub is an explicitly registered harmless local
  script emitting synthetic valid JSON; no installed harness or provider.
  Use a successful synthetic manual run to seed a valid nonempty report and
  graph, backdate beyond cooldown and change HEAD. With a held reservation,
  manual result must be transient unavailable, no run ID; background admission
  and same-HEAD observation must be blocked and not latched. Check unchanged
  registry/generation, exact report and graph bytes, usage JSON and lock
  absence (before calling any helper that creates the usage lock), stub launch
  count, no new terminal run. Prove a background run on that same HEAD starts
  and succeeds after release with exactly one usage count, and a subsequent
  manual retry succeeds.
  For red, same fixture must actually be admissible, failure caused by missing
  run fence, not invalid setup. Any red-started task stays synthetic and is
  cancelled/drained safely before failing. Hold a clone as worker owner and
  drop the caller; still refuse until final owner drops. No time-based race
  sleeps as correctness proof.
- [x] Run-first witness: actual admitted run prevents a reservation through
  active and cancelled-but-draining registry lifetime matching path or root,
  then allows after ordinary guard release. Independently vary same path /
  different root, different path / same root, and both different; prove only
  equality of captured paths, not alias/native identity. Use the current-thread runtime and controlled yield to
  pin active removal vs in-flight retention; no long-lived real child. A second
  reservation and contended registry refuse immediately; unrelated path/root
  must not be considered a match. Verify report and budget after refusal.
- [x] Minimal source seam in `taskmaster/brain_analysis.rs` only: private
  identity, weak slot in `RunRegistry`, matching rule and real admission
  check; test-only mint. Reuse the strict idle path/root check underlying
  preview generation if appropriate without changing preview observable
  behavior; do not introduce dormant APIs outside this module or new shared
  locks. Use tightly scoped fixtures and existing test helpers.
- [x] Verify focused native run/preview tests, complete repository verifier and
  independent exact-diff review. Record actual results and new open
  gates; no activation. Source test runs on macOS/Linux only; Windows stays
  unsupported. Preserve all other graph and privacy routes and user docs.
- [ ] Verify hosted CI and exact head; satisfy required `/code-review low`
  or explicitly authorized equivalent before merge.

## Review and risk

The eventual whole-fence design has dependencies 5/5 (multiple custody and
process owners), blast radius 5/5 (session/graph/privacy/Brain flows), state
change 5/5 (future removal), reversibility Unknown and uncertainty 5/5 (account
and restore not proven). Incomplete total; not an activation gate. The first
source witness has dependencies 2/5, blast radius 2/5 (one run admission),
state change 1/5 (no persisted changes outside synthetic fixture), reversibility
1/5 (local source revert) and uncertainty 2/5 (actual tests/CI needed). If the
witness demonstrates a failure, do not add product reservation or bypass;
report the boundary and keep deletion gated. Independent fresh-context source review: **Ready for the isolated witness**
after revisions clarifying outer task versus blocking worker settlement,
bounded switch/shutdown drain and lease release, actual nonempty and
background-admissible fixture, independently varied path/root pairs and usage
lock side effects. Corrections integrated above; no full-fence approval or
native settlement claim.

## Focused evidence

Darwin arm64 RED executed the real fixture: initial manual run succeeded,
then the optimistic-only provisional reservation admitted the second manual
run (`started` instead of `unavailable`). The synthetic attempted run was
cancelled and drained before assertion failure. GREEN: both run-lane tests and
all 15 existing retention-preview tests passed. The three conflicting
reservation pairs refused actual manual admission; unrelated pair permitted
a real synthetic run. Manual and background attempts under the worker-held
lane changed neither registry/generation, report/graph bytes, budget
files nor stub count. Same-HEAD background retry succeeded, charged one
usage count, and a later manual retry succeeded without charging again.
Active and cancelled-but-draining entries refused each matching key, registry
contention returned without waiting, and ordinary task guard release allowed
a reservation. This is a registry-lifetime source witness only.

Independent low-scope source code review verified base
`08c23227c151462ea2e3d4a39beda084062ca038`, exact Rust diff SHA-256
`85f213efef80d35475e30380e1b9484399774ad340dbf7cca6f9982250e2c917`, and
found no must/should-fix or actionable findings. No tests executed by the
reviewer. This is not itself a completed `/code-review low` gate.

Full local `scripts/verify-repo.sh` passed with Node 22, four Cargo jobs
and four Rust test threads: 3,916 Rust unit tests (36 ignored) plus
integration tests, 59 OpenCode reporter tests, desktop type-check and native
ABI test, 2,093 desktop tests (five skipped), desktop build, 2,365 docs tests
and VitePress build, diff/documentation/worktree checks. The generic user-doc
drift suggestion needs no user guide change: no runtime lane mint, new
product action or user-visible behavior was enabled. Foreign worktree
warnings are outside this task.

## Follow-up

The [Brain worker settlement design](../specs/2026-12-12-brain-worker-settlement-design.md)
traces the blocking-worker, native process and retirement boundaries and
qualifies the first lifetime case with a synthetic registry and advisory lease.
