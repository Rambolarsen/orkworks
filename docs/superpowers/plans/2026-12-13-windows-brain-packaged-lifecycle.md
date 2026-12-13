---
type: Implementation Plan
title: Qualify packaged Windows Brain adoption and shutdown
description: Verify adoption, coordinated shutdown, timeout and reopen around the native Brain candidate in a disposable Windows package.
tags: [orkworks, taskmaster, windows, runtime, packaging]
status: draft
---

# Qualify packaged Windows Brain adoption and shutdown

The owner approved the non-distributable Windows x64 qualification for
[#2173](https://github.com/Rambolarsen/orkworks/issues/2173).
[Scoped claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7668794727)
· [Architecture decision](../../adr/0136-windows-brain-lifecycle-qualification.md)
· [Settlement design](../specs/2026-12-12-brain-worker-settlement-design.md)

1. Reserve adoption against exact Brain path or metadata-root custody using
   the existing registry. Hold it through preflight and recovery. Test
   both admission orders, retired runs, an unrelated root and refusal
   before persistent effects. Close the registry to both owners at shutdown.
2. Carry the shutdown deadline across cancellation, owner settlement and
   the Electron acknowledgement and exit. Preserve ordinary release
   behavior. In the qualification build the existing desktop credential
   authorizes the stop request. An unrelated exit or a timed-out drain
   must remain unresolved and prohibit replacement.
3. Using a separate Windows release-profile build in the disposable
   unpacked app layout, launch the native fixture under its original Job
   owner. Hold it during same-root adoption and verify report bytes, exact
   process, actual pipe and Job settlement, successful reopen, and timeout
   behavior. Run the compiled Electron lifecycle from the package with the
   existing Electron qualification mechanism. Assert the ordinary packaged
   sidecar lacks fixture routes before substituting the qualification binary.
   Upload only the result, not the qualification binary.

There is no persistent schema change. An in-process reservation avoids a
second lock order and lets already admitted adoption finish under a single
deadline. The timeout test must withhold settlement deterministically, so
transient Windows scheduling cannot turn it into a success. Existing
packaged proofs cover the ordinary listener and profile setup only.
Platform and lifecycle evidence remain pending. Rollback is removing the
qualification build and the unused test-only capability.


## Review disposition

Ready for qualification implementation. Dependencies and blast radius are
bounded to the existing registry, workspace owner, desktop lifecycle and
private CI build. State changes are process-local. Rollback is local.
Native process and package behavior remain unknown until the hosted
witness passes. A package timeout uses a held Job query, not a sleep as
evidence, and a missing acknowledgement can never authorize replacement.
