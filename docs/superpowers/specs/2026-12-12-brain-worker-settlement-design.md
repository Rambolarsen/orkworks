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

## Windows x86-64 production decision

Approve a supervised launch candidate for the registered Codex Brain route on
Windows x86-64. Keep the candidate behind a test entry until the packaged
Windows evidence, same-path adoption fence and shutdown disposition below
are reviewed. The first
implementation would exercise the production code paths with an owned
harmless fixture. The scope is based on the Windows x64 release target,
the existing registered Codex image check and the native spawn witness
from [#3351](https://github.com/Rambolarsen/orkworks/pull/3351).
[Scoped claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7659677383)

### Ownership and start decision

- Use a native invocation supervisor, following the existing short-probe
  pattern of a bounded owner and cleanup independent of the awaiting task.
  Keep a separate nonwaiting, one-owner limit for this Brain candidate.
  Reserve it and initialize the supervisor before charging background usage
  or writing the running report. If either step fails, release the
  reservation and return the existing unavailable outcome. The bound covers
  unsettled runs of retired workspaces.
- Move the registered run guard and workspace lease to a dedicated owner
  thread before submitting any start. The owner keeps the launch inputs,
  native handles and pending I/O. The caller may drop its result receiver. Receiver closure and the existing
  cancellation signal request cleanup. Keep the child in the supervisor's
  owned state outside the fallible start body from creation through
  cleanup. Contain candidate start panics inside the held admission
  closures so they return a denied outcome without unwinding shared
  route guards. The owner settles any handles already installed. Send output and the guard back to the
  run task only after settlement. If delivery fails, the supervisor
  releases the settled guard. After successful delivery, the run task
  uses the existing blocking publisher and its authorization checks.
  This keeps the already-reviewed ownership boundary for a submitted
  publisher.
- Add a candidate-specific native creation boundary. Use an immutable
  launch description for the pinned executable, arguments, working
  directory, environment and stdio. Create it suspended with
  `CreateProcessW` and take ownership of both handles returned in
  `PROCESS_INFORMATION` before any fallible follow-up step. Use an
  explicit standard-handle allowlist. Verify quoting, Unicode paths,
  environment behavior and leaking inherited handles into concurrent
  unrelated launches before activation.
  [Windows process creation](https://learn.microsoft.com/en-us/windows/win32/procthread/creating-processes)
- Reuse the exact registered Codex executable checks and the existing
  Taskmaster privacy receipt. Resolve outside authority locks as today.
  Define the locked start transition as the existing projection, route
  and grant admission fences followed by run control. Under those fences
  check cancellation and the absolute deadline before creation. Create
  the suspended child, record its process handle in the owner, assign
  the private Job and verify the exact pinned image. Sample current
  registered selection as part of the final gate. The external installed
  selection can change independently of OrkWorks locks. Check the
  absolute deadline and receiver closure again immediately before resume.
  Hold run control through the actual resume call. Keep the initial process and thread handles alive across that
  operation. Change or extend the Job helper so the guard encloses resume
  itself. Resume the initial thread that native creation returned.
  Confirm that no path waits for
  run control while holding the workspace mutex. Release start fences
  before waiting for cleanup or reading streams.
- Cancellation that obtains run control first prevents execution, as does
  a closed receiver observed at the final gate. If the receiver closes
  after that gate, the owner treats it as cancellation after resume.
  Once resume wins, cancellation signals the supervisor. The supervisor owns
  termination through the retained handles. On assignment failure,
  terminate and wait on the exact suspended process handle even if the Job
  was empty. On failure after assignment, retain both handles and drive the
  owned Job to settlement. Rejection cannot launch through the old path.
  Cancellation and retirement signal the owner under run control, then
  wait outside it. They keep their bounded settlement wait after the
  native start lock is released. Measure lock-hold behavior separately
  from drain time. Exercise stalls both before admission and while the
  suspended image is verified with the start fences held. The elapsed
  operation deadline must prevent resume in either case.

### Positive settlement and bounded failure

Reuse the unnamed, non-inheritable Job with kill-on-close and both breakaway
options disabled. Keep assignment private to the supervisor and close it
after the initial assignment. This covers ordinary descendants that the
kernel places in the Job. Brokered processes outside it and processes
that use external services need separate evidence.
[Windows Job ownership](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects)

Use owner-side overlapped pipes with explicit operation completion. Retain
each operation's storage and buffer until completion is observed, including
after requesting cancellation with `CancelIoEx`. On leader exit, bound
output drain by the existing deadline and terminate remaining Job members
without waiting indefinitely for EOF. Preserve successful output only if
the existing capture checks complete. Confirm all pending I/O completions
before releasing the pipe handles.
[Windows I/O cancellation](https://learn.microsoft.com/windows/win32/api/ioapiset/nf-ioapiset-cancelioex)

Record the leader's exit from its owned handle and close the process and
thread references the supervisor holds. Require a successful
`QueryInformationJobObject` on the retained Job with zero
`ActiveProcesses` before releasing the Job, permit and lease. Use the
zero count only after assignment is closed and the leader's wait has
completed. Termination acknowledgment and pipe EOF provide separate
evidence. Failed queries or retained process references can delay
confirmation.
[Job query](https://learn.microsoft.com/en-us/windows/win32/api/jobapi2/nf-jobapi2-queryinformationjobobject)
[Job accounting](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-jobobject_basic_accounting_information)

Use the existing Brain operation timeout from submission and the existing
foreground retirement wait. A deadline or cleanup error irreversibly
suppresses publication for the invocation. A provisional incomplete
status stays internal to the test entry while the supervisor retains the
guard. The existing report stays Running during cleanup. A terminal
failure follows only a settled handoff with the original run ID and
workspace checked under the write fence. With a lost receiver, the
existing status projection presents the now-unregistered run as
interrupted after settlement. That projection performs no repair write.
Retry cleanup on the same owner and permit, and keep both registry and
lease while settlement is unconfirmed. Avoid eviction by age and reconstructed PID authority.

Require a separate same-path adoption fence before activation. The
existing open path can clone the selected lease, so retaining its Arc
alone does not prevent re-entry through recovery. Refuse conflicting
adoption before those effects. Also decide how sidecar shutdown closes
admission, waits for retired owners and handles forced exit or uncertain
reopening. This slice has no durable record or cross-restart custody.

### Implementation sequence and evidence

1. After approval, amend ADR 0052 for the owned supervisor lifetime and
   record the Windows qualification limits next to the provider process
   contract. Implement the private candidate and its fixture entry before
   wiring a shipped route. Reuse executable identity checks and Job
   mechanics around the new creation boundary. Qualify native argument
   and environment parity, I/O completion and restricted inheritance
   with the harmless registered fixture. Real Codex execution and
   product route wiring require separate approval.
   Pin the scope to the registered Codex route on the shipped Windows
   x86-64 target and reuse the current route for other platforms and
   harnesses while their evidence is open.
2. Run Windows fixture cases at both witnessed spawn boundaries. On the
   cancel-first case, verify zero execution markers and no publication.
   On resume-first, pause with a real owned child, cancel and retire the
   workspace, then abort the waiter. Check real advisory lock contention
   and registry exclusion until the exact child and Job have settled.
   Cover ordinary descendants both with closed pipes and with pending
   reads or writes, a breakaway refusal, and an unrelated sentinel that
   stays alive. Exercise concurrent unrelated process creation with the
   candidate's standard handles prepared. Use independent fixture
   handles and release them before asserting accounting reaches zero.
3. Inject assignment, image verification, resume, wait and Job query
   failures at their actual boundaries. Exercise a panic after native
   creation and verify that unrelated privacy and workspace operations
   can still acquire their locks. Verify that the original
   suspended child is accounted for even on failure before assignment,
   stream teardown settles, unresolved cleanup retains its permit, and a
   saturated candidate rejects admission before usage or report effects.
   Include successful publication with the same authorized selection and
   stale selection before the final image check. For the revocation-first
   case, commit revocation before entering the tested admission fence.
   In a separate resume-first case, let resume win and then verify that
   revocation prevents later publication. Check exact report bytes after
   retirement or identity mismatch. For a current run that is refused,
   verify only the allowed terminal transition and no snapshot or graph
   change.
4. Run the focused Windows native suite and repository verifier. Execute
   the fixture in a non-distributable variant using the same candidate
   implementation, authenticated harmless executable and release-equivalent
   Windows x64 host and Job nesting. Verify that ordinary release artifacts
   have no reachable fixture entry. Record exact returned Job counts and
   process and stream outcomes for the current code head. Activation
   depends on the reviewed Windows, adoption and shutdown evidence. Unix descendant
   containment, unqualified launch profiles and report expiry retain
   their separate qualification steps.

### Review disposition

Ready for approval of the gated Windows candidate. The written plan has
a single launch profile, accounts for the leader even if assignment
fails, and requires confirmed Job emptiness. Independent review added
immediate process and thread custody, native I/O completion, provisional
timeout handling, the final start deadline check, and a same-path
adoption gate. Candidate rollback is a source
revert before activation. Runtime and privacy integration affect a
shared component. Platform reliability and operational recovery remain
unverified until the native and shutdown checks run.

### Approved fixture implementation

The owner approved the isolated Windows x64 candidate. Its entry compiles
only in sidecar test binaries. The fixture registers the test executable
as the reviewed image and exercises the Brain receipt and publication
path with temporary state. The debug and optimized Windows jobs run the
qualification suite. Ordinary release and packaged sidecars compile
without the candidate entry.
[Scoped claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7659914053)

The native handle allowlist restricts what the suspended fixture inherits.
An unrelated launch in the same parent can still inherit temporary child
pipe ends if that launch allows broad handle inheritance. Serial fixture
runs bound the current testing environment. Activation still needs an
isolation design and positive evidence for concurrent unrelated launches.
[Windows handle inheritance discussion](https://devblogs.microsoft.com/oldnewthing/20200306-00/?p=103538)

### Concurrent handle inheritance witness

The isolated Windows x64 suite compares two unrelated launches during the
candidate's inheritable pipe setup window. It uses the candidate's real
`NativePipes` and the same harmless test binary in both cases. The sentinel
writes a readiness marker and waits for a release file with a deadline.
Neither sentinel receives candidate data. After the sentinel starts, the
test closes the original local child endpoints and checks the overlapped
stdout and stderr reads.

- An ordinary Rust `Command` launch with its own null standard streams
  can inherit the unrelated candidate pipe writers. The witness requires
  both reads to remain pending while the sentinel is live and to complete
  with empty output after it exits.
- The control uses a separate set of standard handles and the candidate's
  exact allowlist. The watched pipes reach EOF while the sentinel remains
  live. The test then waits for the original owned leader and confirms
  the control Job is empty.

Run the paired witness in the isolated Windows debug and optimized
suites. This baseline qualifies the effect of the inheritable setup
window. Production activation requires a separate isolation decision for
unrestricted launches in the same parent and a positive test of that
decision. The fixture leaves the shipped route outside this experiment.
[Scoped claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7667474807)
[Windows handle inheritance discussion](https://devblogs.microsoft.com/oldnewthing/20200306-00/?p=103538)

### Approved Windows launch isolation fixture

The owner approved test-only Windows x64 qualification of a suspended
helper for each Brain launch. All original pipe handles in the sidecar
are non-inheritable. Only the suspended helper holds temporary
inheritable copies. The sidecar creates the worker with the helper as
its Windows parent and an exact three-handle allowlist. This preserves
isolation even when another sidecar launch uses broad inheritance. The
alternative, routing every launch through explicit allowlists, would
also require control over dependency launch sites.

The sidecar owns one private kill-on-close Job. The helper enters it at
creation and never resumes. A worker starts suspended with verified Job
membership. The owner terminates the helper through its original kernel
handle and observes its exit before resuming the worker. A partial launch
retains the Job, all original process handles, and stream state until
settlement. Runtime activation, adoption and normal application shutdown
remain separately gated.

Qualify EOF during an unrelated live launch, the existing candidate
failure and publication cases, and abrupt shutdown of a disposable test
owner. [Implementation plan](../plans/2026-12-13-brain-windows-launch-isolation.md)
· [Scoped claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7668277526)
