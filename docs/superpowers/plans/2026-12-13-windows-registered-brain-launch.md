---
type: Implementation Plan
title: Qualify the registered Windows Brain launcher
description: Drive the real Brain request and settlement path using a harmless registered executable on packaged Windows x64.
tags: [orkworks, windows, taskmaster, packaging]
status: draft
---

# Qualify the registered Windows Brain launcher

[Task claim](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7676855629) ·
[Decision](../../adr/0138-windows-registered-brain-qualification.md) ·
[Settlement design](../specs/2026-12-12-brain-worker-settlement-design.md)

1. Reuse the prepared invocation to build the native launch description.
   Check exact program, arguments, working directory and scrubbed
   environment, including non-ASCII and space-containing paths. Preserve
   the current test fixtures and the ordinary release routing.
2. Use the native owner on the real registered Brain trigger only in an
   opt-in qualification sidecar. Exercise real review, approval, request
   admission and final executable verification with the harmless executable.
   Refuse missing review or unsupported selection before report writes.
3. Extend the packaged witness to observe successful settlement after
   a descendant holds a pipe, cancellation after resume, and a Job query
   failure that blocks adoption and shutdown. Prove final process and
   stream results with the owner and use the existing package readiness
   and shutdown checks. Confirm release artifacts exclude the fixture.
4. Run focused and full repository checks, hosted optimized Windows tests,
   packaged qualification and independent current-diff review.

## Review disposition

Ready for qualification implementation. Dependencies 3 and blast radius 2
because the qualification mode crosses the admission, native launch and
package harness boundaries while ordinary routing stays gated. State change
1 and reversibility 1 because all fixture data is disposable and the change
can be reverted locally. Native package execution remains the key uncertainty.
