---
type: Qualification Plan
title: Qualify dormant Codex executable custody and isolation evidence
description: Stage 4A plan for proving executable identity at launch, qualifying bounded probes, and joining live custody to dormant Codex capture.
tags: [orkworks, taskmaster, review, codex, custody, qualification]
status: draft
workflow_status: proposed
---

# Qualify dormant Codex executable custody and isolation evidence

Deliver the dormant Stage 4A prerequisite tracked in
[#2353](https://github.com/Rambolarsen/orkworks/issues/2353) under
[#1899](https://github.com/Rambolarsen/orkworks/issues/1899). A controlled native
macOS arm64 fixture must produce version and isolation evidence from the exact
retained executable, then pass the real Stage 3 capture and status join five
consecutive times. An unqualified launch or custody mechanism keeps the slice
unavailable.

Use the [Taskmaster contract](../../../specs/taskmaster.md), the
[isolation evidence contract](../specs/2026-11-20-review-codex-isolation-design.md#future-source-owned-evidence-before-pure-capture),
the [capture design](../specs/2026-11-22-review-codex-capture-design.md), and the
[Stage 3 plan](2026-11-29-review-codex-typed-join-publication.md).
The source audit used base `a4d3cd25`, including merged
[Stage 2 enrollment](https://github.com/Rambolarsen/orkworks/pull/2324) and
[Stage 3 capture](https://github.com/Rambolarsen/orkworks/pull/2343).

## Scope and approval

The owner accepted [ADR 0132](../../adr/0132-protected-codex-review-executable.md)
for fixture qualification. It selects the protected boot-volume pathname
instead of the unresolved descriptor launch or suspended-image checks below.
Use the [protected installation design](../specs/2026-11-30-review-codex-protected-executable-design.md)
for the replacement native step. The rest of this plan still governs the
dormant probe and capture joins after the installation proof. The first native
fixture exercised marker binaries and recorded filesystem denials without
elevation. The [hosted Standard worker run](../specs/2026-11-30-review-codex-protected-executable-design.md#hosted-protected-marker-result)
also confirmed the exact marker launch, seven mutation denials, and
post-exit account removal. The
[hosted stock probe](../specs/2026-11-30-review-codex-protected-executable-design.md#hosted-in-limit-stock-probe-result)
also confirmed the bounded version and help observations for the in-limit
0.160.0 artifact under a Standard worker. Native Stage 4A capture and
status joins remain open. The [proposed native startup isolation check](../specs/2026-11-30-review-codex-protected-executable-design.md#proposed-native-startup-isolation-check)
uses a live fixture-owned local server as its control and stops at the
post-account sign-in screen. The hosted account fixture exposes this check
through its `--startup` mode. Its portable observer and receipt tests cover
late accepts, lost endpoint identity and stale terminal rows. Native
execution awaits approval of the exact fixture commit.

The isolation fixture depends on the pinned stock transport and native
PTY (3). Its blast radius is isolated (1) and its state is fixture-local
(2) under the Standard account. Reversibility is bounded (2) by removing
only owned processes and paths. The remaining uncertainty is native
startup timing and observation (4). The control, receipt, and cleanup
criteria make missing evidence fail closed.

Keep this operation private to the Rust sidecar and callable only by controlled
qualification fixtures in this slice. Production routes, UI, startup, manual
`isolate_session`, prepared Start, durable admission, and `main.rs` / `build.rs`
are outside this plan. A Mach-O header, version string, or help advertisement
supplies no native profile, model, or SessionStart qualification. The end-to-end
fixture supplies separately constructed test-only profile and context inputs.
Production eligibility continues to require their independent owners.

Owner approval of this plan authorizes only the bounded fixture investigation
below. Record the exact launch mechanism and its pre-execution identity proof
for review and obtain scoped approval before implementing the runner or
changing Stage 3 to consume it. If the mechanism changes the accepted custody
architecture or protocol, record the ADR decision before dependent code.

## 1. Establish a launch mechanism on macOS arm64

Retain a read-only executable descriptor opened with
`O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC`. Require an unambiguous
absolute canonical target, compare the opened file with the owner-selected
directory entry, and reject symlinks in the accepted route before canonicalization
can hide them. Require an executable regular file and a bounded Mach-O header
check for a native arm64 executable. The initial fixture profile is thin arm64.
Supporting universal images would require checking the selected slice and
documenting that platform evidence separately. Record device, inode, mode,
size, and full-resolution modification and change timestamps from the opened
object. Revalidate the descriptor and directory entry before and after each
probe and before publishing any witness. Reject scripts, wrapper symlinks,
FIFOs, malformed headers, and wrong architectures before launch.

**Decision to investigate.** Prefer a supported launch primitive that consumes
the opened object. If the SDK supplies only a pathname launch for this route,
evaluate a kernel-supported pre-execution loaded-object check that can bind the
image to the retained descriptor before any candidate code runs.
[Apple's secure launch guidance](https://developer.apple.com/library/archive/documentation/Security/Conceptual/SecureCodingGuide/DesigningSecureHelpers/DesigningSecureHelpers.html)
supports explicit paths and a controlled environment. Neither that guidance
nor the existing pathname-based probe runner establishes object identity. A
pathname lookup bracketed by metadata reads, a second pathname lookup through
the child PID, or a file copy alone fails this gate. Before running the method,
record the exact SDK, OS, primitive and identity source. If the SDK offers
neither proof, record **Investigate** and end the slice. Any different trust
boundary, such as owning installation of a protected executable, needs its
own reviewed design.

Use two locally compiled, harmless fixture binaries with distinct test
markers. Limit the investigation to a baseline launch, a barrier-controlled
replacement between descriptor validation and image selection, and restoration
of the original directory entry before the final check. Run each case once,
with at most one candidate launch per case and no retries. Require the baseline
to execute the pinned image, and every adversarial case either to execute that
same pinned image or to deny before any replacement code runs. Retain the
identity comparison and coarse result only. The fixture oracle does not replace
the kernel/API proof. Use no ambient Codex, credentials, vendor calls, or
installed configuration.

## 2. Produce bounded, source-owned evidence

Add `crates/orkworksd/src/taskmaster/codex_native_custody.rs` and its focused
tests, with a private declaration in `taskmaster/mod.rs`. Add the narrow
Stage 3 binding in `codex_capture_producer.rs` and
`configuration_capture_owner.rs`. Limit any shared runner changes to the
launch seam required by the accepted mechanism. The existing
`probe_process.rs` contract is the reference for invocation-owned output,
timeout, cancellation and cleanup. Reuse that machinery only where it can
consume the qualified launch identity and provide confirmed cleanup.

- [ ] Admit at most one in-flight attempt and retain at most one qualified
  executable descriptor per capture owner. Reject another attempt as busy
  while execution or cleanup is unresolved. Check the current owner,
  environment, workspace generation and availability before admission. For an
  explicit replacement, withdraw the old pair and advance the checked epoch,
  invalidating its previews. Then reserve the new attempt and take its snapshot
  in the same fence acquisition. Use the same availability checks as
  `ConfigurationCaptureOwner::snapshot_if_available_matching_env`. Epoch
  exhaustion denies admission. Dispose of withdrawn custody outside the fence.
- [ ] Bind the new attempt to the live owner, checked epoch, workspace generation
  and canonical root, build, stock Codex tool ID, explicit model, and
  independently supplied profile evidence identity and revision. Recheck the
  admitted attempt and snapshot before both launches and at final publication.
  Only the matching attempt may settle its reservation. A stale failure or
  cleanup result leaves later attempts and registrations intact. Use fixed
  probe flags and no retry.
- [ ] Run one literal `--version` and, only after success, one literal
  `--help`, each with a three-second probe deadline, null stdin, and a
  64 KiB inclusive cap on each of stdout and stderr, preserving the accepted
  help probe limit. Use the exact approved
  executable and workspace directory, an empty inherited environment and a
  fixed, explicitly reviewed subset of the existing filtered probe context.
  Fixture runs use no environment variables. Require successful exit and
  confirmed child and stream disposition. Timeout, cancellation, overflow,
  loss of identity or uncertain cleanup denies publication.
- [ ] Parse exactly one stock Codex version record with a bare numeric
  major.minor.patch version at least 0.114.0. Reject suffixes, ambiguity,
  non-UTF-8 and numeric overflow. Reuse the pure
  `codex_launch::isolation_advertisement` and
  `render_isolated_arguments`. Require `Advertised`. Verify stock base
  argv `["--model", model]`, final argv `["--no-daemon", "--model", model]`,
  and identical canonical program and cwd. Apply both existing argv limits
  (64 entries, 1,024 UTF-8 bytes per entry) and the existing encoded leaf and
  configuration bounds without truncation or widening.
- [ ] Drop transient probe streams and environment values before publication.
  Retain parsed version, classification, bounded command and scope bindings,
  and live custody only. Error and Debug output use fixed categories and
  exclude raw streams, environment, credentials and capabilities. A partially
  completed attempt yields no evidence.

## 3. Join liveness to dormant capture and status

- [ ] Keep the ownable evidence record and original descriptor together. The
  pair of `EvidenceOwnerToken` values identifies this record and custody
  instance. Stage 3 currently compares cloned identities. Add a same-owner
  registration under the existing fence and check live registration before
  accepting a cloned pair. Revoke before disposing of the registered custody,
  and reject withdrawn, replaced or dropped owners. Failed replacement leaves
  the registration empty. Keep the registration bounded and in memory.
- [ ] Thread live native custody through `capture_codex_configuration` and
  `PublishedCodexCapture::status_revalidate`. Observe descriptor/path
  currentness outside application locks before capture or status acceptance.
  Recheck the same registered pair, owner, epoch and workspace generation at
  final fenced publication or verification. A detected external mismatch
  withdraws the pair and invalidates the capture, even if the old path returns.
  Apply withdrawal and the epoch advance only if the observed pair and its
  epoch still match the registration under the fence. A stale observation
  invalidates its own capture without withdrawing newer evidence.
  Stage 3 continues releasing invalid captures and retaining the original
  30-second expiry. Neither path runs a probe. The accepted residual boundary
  for external changes between observations remains in force for later status.
- [ ] Keep `ConfigurationCaptureOwner::fence` a leaf lock. Its guarded work is
  bounded in-memory comparison, registration and withdrawal. Descriptor I/O,
  process waits and cleanup, destructors that can close custody, and other
  locks stay outside. Test changes between initial snapshot, the two probes,
  custody observation and final publication. Record where each failure is
  detected and that it cannot publish or preserve usable evidence.

## Verification and recovery

- [ ] Start focused Rust checks red at the appropriate fixture or seam, then
  verify the minimal correction. Cover valid thresholds and exact argv;
  below-minimum, suffixed and ambiguous versions; wrong binary type,
  architecture, link, replacement, mode and timestamps; absent isolation
  advertisement; timeout and unconfirmed cleanup; output at both stream caps
  and one byte over on either stream; old and foreign tokens; replacement
  admission with the new epoch; late old failure or observation after a new
  registration; epoch/workspace/environment drift;
  delayed probes; lock contention; secret markers absent from results, Debug
  and captured diagnostics. Assert both refusal and the absence of published
  evidence on each failure. Prove a valid later explicit attempt can succeed
  after confirmed cleanup.
- [ ] Extend the existing native Stage 3 end-to-end test setup using a real
  five-resource `LeasePool`, temporary roots, the actual strict projector and
  real capture and status entry points. Replace the synthetic native-isolation
  witness with the new runner's live evidence. Assert two probe launches at
  qualification and zero during capture/status, both after success and after
  invalidation. Exercise owner drop while cloned tokens remain, replacement,
  status without expiry extension, and descriptor, child and slot cleanup.
  Record five consecutive successful passes on native macOS arm64 with the
  same source, OS and SDK and zero retries of a failing run. Other platforms
  cover pure denial and policy tests only.
- [ ] Run `cargo test --manifest-path crates/orkworksd/Cargo.toml codex_native_custody`
  and `cargo test --manifest-path crates/orkworksd/Cargo.toml codex_capture_producer`
  and record the actual test counts. Run `bash scripts/verify-repo.sh`, the
  applicable required CI, and independent `/code-review medium` on the current
  Rust diff. Review the activation diff for production callers, routes,
  persistence, manual startup, and startup/build wiring. Recovery is removal of
  the dormant changes by revert. A failed or inconclusive native run leaves
  Stage 4A unavailable and records the failing condition and cleanup disposition.

## Source investigation

Apple's [public libc declarations](https://github.com/apple-oss-distributions/Libc/blob/main/include/unistd.h)
and [XNU system call table](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/syscalls.master)
did not identify an executable launch by descriptor. The candidate for native
validation is Darwin's
[`POSIX_SPAWN_START_SUSPENDED`](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/spawn.h):
the [XNU exec path](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_exec.c)
activates the image and suspends the task before it runs. That gives a point
at which to query the loaded executable object if the target SDK exposes a
suitable supported API.

[`PROC_PIDREGIONPATHINFO`](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/proc_info.c)
returns the vnode of a VM region. Before using it, demonstrate how to select
the main executable's region from authoritative kernel data with dyld also
mapped. A matching vnode in an arbitrary executable region is insufficient.
The same source shows that `proc_pidpath` returns a pathname derived from
the executable vnode. Reopening that pathname introduces a new lookup.
[`TASK_DYLD_INFO`](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/mach_loader.c)
gets its all-image-info address from the dynamic linker mapping. That address
alone does not identify the main executable's vnode.

Apple also exposes an execution authorization event through
[Endpoint Security](https://developer.apple.com/documentation/endpointsecurity/es_event_type_auth_exec).
Even the [descendant-only client](https://developer.apple.com/documentation/endpointsecurity/es_new_descendants_client(_:_:))
requires an Apple-granted entitlement. Adding that entitlement and a new
authorization owner falls outside the approved fixture investigation.

The Windows x64 planning host cannot complete this test. The repository's
macOS listener-proof workflow runs existing listener and probe tests only.
A native run needs the supported SDK interface confirmed on arm64, then the
three cases in step 1 on a named host or dedicated fixture job. Until that
evidence is available, no launch mechanism is qualified.

## Plan review

**Investigate.** The source review confirmed that Stage 3's tokens carry
identity, its fence serializes controlled changes, and its lookups cannot prove
descriptor liveness. The version and help classifier can be reused once launch
custody is proven. The owner must review the fixture investigation and the
subsequent mechanism decision. The plan covers every #2353 condition, with native
execution and the independent context/profile qualification explicitly gated.

| Dimension | Rating | Reason |
| --- | --- | --- |
| Dependencies | 4 | Capture owner, native launcher, probe cleanup and native macOS runner |
| Blast radius | 3 | Shared dormant Stage 3 capture and status joins |
| State changes | 2 | Bounded volatile custody and invalidation |
| Reversibility | 1 | Revert of dormant source and fixtures, no persistent format |
| Uncertainty | 5 | Supported executable identity at image selection is unverified |
