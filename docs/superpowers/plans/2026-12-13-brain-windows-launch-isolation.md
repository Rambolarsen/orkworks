---
type: Implementation Plan
title: Brain Windows launch isolation qualification
description: Qualify a suspended Windows helper that confines inheritable Brain pipe handles to each invocation.
tags: [orkworks, taskmaster, windows, process, privacy]
status: draft
---

# Brain Windows launch isolation qualification

Implement the [approved test-only fixture](../specs/2026-12-12-brain-worker-settlement-design.md#approved-windows-launch-isolation-fixture)
for [#2173](https://github.com/Rambolarsen/orkworks/issues/2173). The
production route and packaged runtime behavior stay outside this qualification.

- Extend the candidate native process owner to acquire the helper in a
  private kill-on-close Job at creation. Reuse the existing process owner
  for the worker and preserve its original thread and process handles.
  Keep all sidecar pipe endpoints non-inheritable. Use the helper only
  to hold the three inheritable streams and as the Windows parent.
- Verify worker Job membership before resume. Reap the exact suspended
  helper before resuming the worker. Track any partially created helper
  and worker through existing native settlement. Preserve admission,
  image validation, revocation and publication ordering.
- Keep the old broad-inheritance witness as a sensitivity control.
  Exercise the new path with an unrelated ordinary launch held alive
  from the exact setup window until both streams reach EOF. Use the same
  harmless test executable and verify exact exit and empty Job. Inject
  setup failure after real handle duplication and check exact cleanup.
- Abruptly terminate a disposable owner while the helper and worker
  are suspended. Hold both exact process handles across owner exit.
  Verify both children exit within a deadline and the unrelated sentinel
  stays alive. The direct-owner tests observe pipe EOF.
- Require discovery and execution of the witnesses in debug and
  optimized Windows x64 CI. Keep ordinary release builds free of the
  candidate entry. Run the full repository verifier and review the
  current diff before merge.

The test blast radius and revert are local. No persistent state changes.
Success depends on Windows creation-time Job assignment and inherited
Job membership under the supported hosted runner nesting. Microsoft
documents these attributes, and the actual combinations remain subject
to native qualification. If setup cannot establish membership, fail the
fixture without fallback or resume. [Windows attribute contract](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute)

Plan review disposition is Ready for test-only implementation. Nested
Job behavior still requires native execution. The failure checks cover
membership refusal and cleanup.
