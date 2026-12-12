---
type: Design Proposal
title: Brain worker settlement and workspace custody
description: Proposed lifetime contract for Brain workers and the workspace lease, with production publication evidence for report expiry prerequisites.
tags: [orkworks, taskmaster, retention, runtime, storage]
status: draft
workflow_status: publication-slice-approved
---

# Brain worker settlement and workspace custody

Tracking [#2173](https://github.com/Rambolarsen/orkworks/issues/2173) and
the [scoped claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7648417818).
This slice continues the [expiry recovery design](2026-12-11-brain-report-expiry-recovery-design.md)
and [run admission work](../plans/2026-12-11-brain-run-admission.md) with
a proposed ownership contract and a synthetic test. Production changes
to lease lifetime require owner approval under the repository architecture
procedure and an amendment to [ADR 0052](../../adr/0052-single-writer-workspace-lease.md).

## Source baseline

Source inspected at `889c062dd4fa3db7e61ece7c33b997582ee37406`.

| Path | What can outlive the caller |
| --- | --- |
| `brain_analysis.rs::admit_run_internal`, `run_brain_analysis_task` | Admission registers a run before spawning its Tokio task. The task creates `ActiveRunGuard` on first poll, so dropping an unpolled task skips guard construction. Once constructed, dropping the outer task unregisters the run and signals finished even if a blocking closure still runs. |
| `run_brain_analysis_task`, `finalize_completed_brain_analysis` | Blocking publication captures the run and workspace data, while the outer task owns the registry guard. Current privacy, cancellation and selected-instance checks protect the graph and report writes. Registry idle alone cannot establish that those checks or writes have settled. |
| `execute_cli_invocation` | The privacy-authorized spawn runs in a blocking closure. The child transfers back through its result before the run registers its process group or Job Object. Dropping the awaiting task can lose that handoff. The cancellation check before submitting the closure leaves a window before the actual spawn. Child kill-on-drop, group/job termination requests, and bounded drain waits do not independently prove reap, stream completion, or descendant quiescence. |
| `cancel_and_drain`, `session_application.rs::RetiredWorkspace`, `main.rs::run_sidecar` | Cancellation removes foreground tracking while retaining in-flight entries until guard drop. Retirement first takes the run control mutex, potentially waiting for publication I/O, then uses a three-second condition-variable wait per matching run. It drops the workspace afterward even on timeout. Shutdown drains only the selected instance and the main runtime uses zero shutdown wait after the sidecar future returns. |

## Proposed settlement contract

1. **Create custody at successful registration.** Bind the registered run
   to the exact adopted workspace instance, metadata root and existing
   advisory lease. Capture the lease with the selected instance and recheck
   both at admission before report writes, usage charge or provider dispatch.
   Construct the run's owning guard before returning or queuing the task so
   an unpolled future still releases its registration. The registry tracks
   the run and settlement without itself owning a guard that owns the
   registry. This avoids a reference cycle.
2. **Retain custody in each effect owner.** Move a reference into a blocking
   worker before submission. Keep it through all potentially mutating work
   and result disposal, including panic unwinding and abandonment of a join.
   Give native dispatch a retained owner from successful spawn through
   attachment, cancellation, termination and observed settlement. Closing
   the async caller cannot abandon the spawned child or the cleanup owner.
   Retain the lease while the selected workspace retires. Contending
   re-adoption of that root remains retryable until custody has settled.
   Same-path adoption can clone the selected lease and then replace the
   workspace instance. Serialize its preflight, recovery and instance
   exchange against matching run admission through a shared reservation.
   Defer before any effect if custody is held. A successful lease clone
   does not establish idle custody. Preserve unrelated workspace adoption.
3. **Separate cancellation from settlement.** Cancellation revokes new
   effects when it wins admission, while the existing effect owners settle
   under their original identity. Keep current publication and privacy
   revalidation. Cancellation itself can write a terminal report after
   removing the active entry. Claim custody for that write before exposing
   removal, defer matching admission until the writer settles, and verify
   the persisted run ID under the write fence before updating it. A canceled
   UI result or an elapsed wait may coexist with outstanding worker
   custody. Resolve the registry and notify waiters after the last
   applicable owner settles and relinquishes custody. Drop the worker-held
   lease reference before removing tracking and signaling finished. The
   selected workspace has its own lease reference. Keep settlement waits
   outside shared workspace, registry and privacy guards.
   Preserve the original authorization fences around protected effects.
4. **Qualify native settlement separately.** Register the cleanup owner
   before an asynchronous handoff can be lost. Check and linearize actual
   spawn or resume against run cancellation under the existing privacy
   admission contract and a reviewed lock order. Test cancellation between
   worker submission and spawn. Require a checked child wait/reap and
   owned stream settlement. Qualify descendant containment,
   initial attachment failure and kill/reap errors for each supported
   launch profile. Include a successful leader exit whose descendant has
   already closed or redirected the inherited pipes. Preserve the exact
   native handle or qualified process ownership through cleanup. An unverified PID lookup, accepted kill signal
   or dropped Tokio handle cannot authorize reuse. The short
   [probe supervisor](2026-11-07-probe-process-ownership-design.md) offers
   patterns for lifetime and bounded admission. Its shutdown deadline and
   supported launch profiles require separate qualification for Brain.
5. **Define shutdown before enabling expiry.** Close Brain admission under
   the same fence that registers a new run. Snapshot and cancel all admitted
   owners, including owners of previously retired workspaces, then wait
   against one shutdown deadline. A bounded foreground wait can report an
   outstanding worker. A workspace-open request can already be executing
   in a blocking worker when shutdown begins. Fence late adoption if
   coordinated shutdown depends on the selected workspace remaining stable.
   Process exit releases the OS lock regardless of surviving native
   work. Across forced exit, custody requires an independent recovery
   mechanism.
   Resolve the desktop shutdown budget alongside the sidecar and specify
   how reopening refuses uncertain ownership or validates recovery.
   Desktop currently treats an exit during an expected stop as successful,
   including signaled or nonzero exits. Require positive settlement evidence
   or verified recovery on replacement instead of using that label. The
   qualified expiry path requires a proven graceful shutdown or independently
   verified restart recovery. Existing receipt and restore gates still apply.

## Delivery and verification

- Add a macOS/Linux synthetic test using current registry entry and guard,
  `spawn_blocking`, and the actual workspace lease. Pause the worker
  behind a channel, abort and join its outer task, then take, drain and
  drop the selected workspace using the shutdown retirement order. With
  today's outer-only registration guard, the registry and lease both
  become available while the worker is still held. With a worker-owned
  guard and lease, both remain unavailable until the worker releases.
  Check the real advisory lock through a competing acquisition and the
  real preview-generation predicate through the registry. This predicate
  is one input to preview admission. With no selected workspace, the full
  preview already returns unavailable. Synchronize on
  worker start and completion, and use timeouts only to bound the test.
- Keep the witness synthetic. It exercises the outer-task boundary and
  an actual OS lock, while product spawn, publication, report mutation
  and shutdown behavior are outside the test. The existing native launch
  and preview regression tests remain useful independent checks.
- After owner approval of the production contract, qualify the narrow
  blocking publication handoff first using the actual dispatch site,
  including abort before first poll and publication revalidation after
  retirement. Add guarded spawn, child/pipe reaping and shutdown fixtures
  as separate gates before combining with graph custody. Verify that
  registry progress, worker completion and lock release match the real
  effects, including failure and timeout paths.

The production change has high coordination and lifecycle impact. Shutdown
recovery and native descendant settlement remain unknown. The initial
witness is process-local, changes only tests and documentation, and is
reversible without any storage or settings changes.

## Design review

The independent source review identified same-path lease reuse, cancellation
persistence, native spawn admission, control-lock wait time, late adoption,
and shutdown of retired runs as separate lifetime concerns. The proposal
above incorporates those findings. Native descendant and restart outcomes
require their own evidence before expiry can rely on the ownership contract.

## Synthetic evidence

Both witnesses passed on Darwin arm64. After outer-task abort and workspace
retirement, the outer-only case reported a finished run, exposed the preview
generation, and allowed an independent open of the lease while the worker
remained blocked. In the worker-owned case, the actual drain returned with
the run canceled and unfinished. The registry refused the preview generation
and the lease contender returned `WouldBlock`. The worker explicitly
released its lease reference and registry guard, acknowledged completion,
and both checks then succeeded. This qualifies the in-process ownership
mechanism in a synthetic fixture. Native child settlement, real publication
handoff, desktop shutdown and cross-restart recovery each need separate
qualification.

An independent low-scope review of the Rust test diff found no actionable
issues. Its SHA-256 was
`c8b30c20915d5d1d9c8d21b0c0e9d1a9fd6c89d7d76f8c78b785d4cd082037a5`.

## Approved publication implementation

The owner replied “go ahead” to approval of the first production step after
#3320. This plan covers the blocking publisher and its run registration.
[Scoped claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7649139893)

- Capture a weak identity for the selected lease during preflight. Under
  existing registry and workspace admission locks, revalidate the workspace
  path, instance, metadata root and exact lease before usage or report effects.
  The registered run guard takes the selected lease reference and moves into
  the queued task. Registry entries own the run state while the task owns
  the guard.
- Move that guard into the actual blocking publication closure before
  awaiting it. The closure keeps it through publication and unwinding.
  Release the guard's lease reference before removing its registry entry
  and notifying retirement waiters. Preserve route authorization and
  cancellation checks, and revalidate the exact admitted workspace before
  publication and terminal report writes. Keep the native process path and
  workspace adoption protocol within their existing boundaries.
- Use the existing signed fixture with a harmless stub and a real temporary
  workspace lease. A test observer receives the actual task handle and can
  pause the publisher before it reaches its effect checks. Abort before
  first poll and verify registry release and absence of a stub launch.
  Abort after the worker starts, retire the selected workspace, and verify
  genuine lease contention and blocked preview generation until completion.
  Exercise a real cancel-and-drain. In a separate synthetic replacement,
  change the selected lease alone while retaining path, instance and root,
  and resume the worker without cancellation. Verify exact report and graph
  preservation in both cases. Confirm publication succeeds with the original
  lease and include focused privacy regressions in verification.
- Run the focused tests, full repository verifier, independent review of
  the Rust diff and hosted CI. Native spawn and shutdown recovery still
  need separate production proofs before expiry can rely on this slice.

The independent plan review checked the handoff and lock ordering. It
identified the need to exercise currentness separately from cancellation,
check identity on terminal error writes, and construct the guard outside
the registry and workspace locks. Those requirements are included above.

### Publication verification

On Darwin arm64, the four tests dispatch the real Brain runner with a
harmless CLI fixture and a temporary OS advisory lease. Before the change,
abort before first poll left the run registered, retirement exposed the
preview generation while publication remained paused, and a lease-only
replacement allowed stale publication. Ordinary publication succeeded.

With the guard handoff, early abort released registration before any CLI
launch. Retirement returned while the publisher owned registry and lease
custody. An independent open returned `WouldBlock`. Lease-only
replacement refused publication without cancellation. In both paused
cases, the report and recommendation graph were byte-identical after
settlement and the original lease could be acquired again. Ordinary
publication with the selected lease succeeded. All eight privacy dispatch
tests and 30 focused retention tests passed.

Independent source review found no actionable issue in Rust diff SHA-256
`ca9356da545d7f8658dd8dd57d12cf3097345fb77edbddbac8e662de27cf55b7`.
