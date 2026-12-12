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

## Native dispatch proposal for owner review

The next implementation decision is the lifetime of the native invocation
between submission and confirmed process and stream cleanup. This proposal
uses source at `d38091c13e451876a3c556b70405ed40f342560a`.
[Scoped claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7658205702)

### Source findings

- `execute_cli_invocation` submits privacy-controlled spawn to a blocking
  worker after a cancellation check. The worker returns a bare child to
  the outer task. Registration of the Unix group or Windows Job happens
  afterward. Losing the join can lose that registration and drop the
  outer task's lease guard while the spawn worker is still entering the
  existing authorization fences.
- On Windows, `ProcessJob::attach_and_resume_raw` assigns the suspended
  process, runs its callback, and calls `ResumeThread` after the callback
  returns. The callback's run-control lock therefore ends before resume.
  A replacement design needs a cancellation decision spanning actual
  resume, with retained process and Job handles on attachment failure.
- `kill_and_reap_child` and `abort_cli_stream_tasks` discard cleanup errors
  and elapsed waits. Success waits for the leader and inherited streams.
  Descendants can close or redirect their descriptors and remain alive.
  On Unix, the current process group is a signal target. The inspected
  launch path establishes no containment for descendants that leave it.

### Proposed ownership and outcomes

- Start a supervisor for the admitted invocation. The run's guard and
  lease travel with the supervisor, and cancellation of an awaiting caller
  does not abort that supervisor. Register the owner before any spawn is
  queued. The spawn worker retains a share of custody until the supervisor
  accepts the owned child and streams. If the result is refused or the
  receiver closes, cleanup stays with the registered spawn owner. The
  supervisor passes custody to the existing publication worker after
  verified native settlement.
- Keep executable resolution outside the send fence where current code
  does. Use the existing taskmaster admission receipt for route and grant
  authority around the actual start. Inside admission acquire run control
  for the final cancellation check and start decision. On Unix hold it
  across spawn and recording the owned child. On Windows retain the
  suspended child before attachment and hold the same run-control decision
  across identity check and resume. A cancel that wins prevents start.
  If start wins, the supervisor observes cancellation and drives cleanup
  of the exact owned process. Release authority and control before
  waiting, reading streams, or reaping.
- Track no child, live child, and settled child explicitly. Reap the leader
  with the retained child handle, settle or close all owned streams, and
  confirm the applicable containment unit is empty. A timeout or
  failed termination request can return an incomplete foreground result
  while a supervised cleanup owner still holds custody. When positive
  settlement cannot be established, leave the invocation unavailable for
  expiry and re-admission of its retired root. Define the recovery and
  shutdown disposition before enabling that behavior in production.
- Qualify platforms independently. Windows must prove actual Job emptiness
  with the retained Job handle, including a leader that exits first and a
  child that failed before Job assignment. macOS and Linux need separate
  evidence for the supported ownership boundary, including a descendant
  that redirects pipes and one that leaves the original group. A leader
  wait or group signal alone leaves tree settlement unqualified. Retain
  current platform behavior while the relevant ownership evidence is open.

### First qualification and implementation gates

1. Add a test-only witness at actual privacy-controlled spawn on the
   harmless registered CLI fixture. Pause the worker before admission and
   abort its real waiter. Measure whether the admitted run and lease are
   still held. Run cancellation while the instance remains selected so
   route change cannot mask late launch. Test retirement separately with
   the workspace removed and its lease dropped while the worker is paused.
   Capture a launch marker, and give the test its own cleanup handle and
   deadline for the harmless child in case the implementation loses it.
2. Test a second pause after the child exists but before handoff, with the
   child and cleanup owner witnessed independently. Check both cancellation
   orders, exact report and graph preservation on refusal, registry and
   real lease contention during cleanup, and release after settlement.
   Include an ordinary success case through publication.
3. Before production adoption, review the demonstrated platform boundary
   and amend ADR 0052 for the supervisor's lease lifetime. Repeat under
   attachment, resume, wait, stream and containment failures. Re-run the
   focused privacy dispatch tests and full repository verifier. Require an
   explicit owner decision on a platform-specific native implementation
   based on that evidence. Coordinated shutdown, same-path adoption, and
   cancellation report persistence still have their own gates.

### Plan disposition

Ready for owner review of the test-only native qualification. Source
inspection establishes the handoff and resume boundaries. Recovery from
runtime shutdown and reliable Unix descendant ownership are still open,
so the production decision remains pending. The fixture is confined to
temporary synthetic processes and state. A production supervisor would
affect runtime and privacy dispatch, and its rollback and recovery cannot
be rated until platform qualification runs.

## Native spawn witness results

The test-only witnesses used the real privacy admission receipt, blocking
spawn worker and run task on Darwin arm64 at base
`7370220bf5cdfb47a6c18ee60d469748cc0d129b`. The shell fixture reported its
own PID and waited on its piped input under an independent deadline. The
test seam held the exact child before handoff, checked it was alive at
the end of the pause and explicitly killed and reaped it.
[Scoped claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7658771498)

- Cancel while selected, before the worker enters admission. The current
  run records cancellation. After its caller is aborted, the worker
  still admits and starts the fixture. Its PID marker confirms execution.
- Retire before admission. The run holds the advisory lease after the
  workspace's own lease reference is dropped. Aborting the caller releases
  the registry and lease while the worker remains paused. Once resumed,
  privacy admission refuses the changed workspace and the fixture never
  starts.
- Cancel and retire after spawn, before handoff. A competing lease open
  returns `WouldBlock` before abort. It succeeds after abort, and the
  retention preview registry predicate shows no unsettled run. The
  exact fixture child is still live when the spawn worker resumes.
- All three cases preserve the observed report bytes and empty
  recommendation graph through cleanup. After settlement, the original
  lease can be acquired again. The existing successful privacy dispatch
  and publication cases passed in the same 11-test run.

The checked result is a process-local Unix baseline of the current behavior.
These witnesses characterize the ownership gaps that the production tests
must reverse. Test-owned cleanup establishes the fixture's outcome.
Production child and descendant cleanup, Windows resume and Job settlement,
and runtime shutdown recovery still require positive evidence.

Independent review found and resolved two test coverage gaps around actual
lease contention and child liveness. The final Rust diff SHA-256 is
`edbd7d8e68a5cf145c21518952bbc8f7024643e62189db66f747f854428999c5`.
