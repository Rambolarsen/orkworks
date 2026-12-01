---
type: Implementation Plan
title: Managed terminal color replies for a Shell fixture
description: Scoped handoff for live PTY ownership of OSC 10 and 11 replies with replay-safe renderer suppression.
tags: [orkworks, terminal, appearance, plan]
status: draft
---

# Managed terminal color replies for a Shell fixture

## Outcome and authority

Deliver the first managed OSC 10/11 reply path for a test-only Shell runtime.
One fresh, exact query from that runtime receives at most one fixed reply;
replaying or recovering the same output sends none. The renderer still applies
color-setting and reset commands, and ordinary user input keeps its existing
owner. No coding harness becomes eligible for automatic Light mode.

This plan is a proposed implementation handoff for [#2348](https://github.com/Rambolarsen/orkworks/issues/2348).
The [color design](../specs/2026-11-30-terminal-color-detection-design.md),
[ADR 0128](../../adr/0128-live-pty-color-reply-ownership.md),
[ADR 0127](../../adr/0127-runtime-terminal-launch-color.md), and
[ADR 0075](../../adr/0075-responsive-pty-input-delivery.md) supply the
accepted behavior and input ownership. The current launch-hint path and empty
production qualification list are already in source. This plan adds no
implementation approval or production eligibility.

## Boundary and dependency

Start with an exact test-only Shell command and fixed Phosphor foreground and
background values. Keep every other runtime on the existing xterm reply path.
Qualify a Unix PTY first, where line-discipline inspection can be tested with
the Shell fixture. Windows remains on the legacy path until an equivalent
native PTY check and fixture pass. Do not turn on a production harness based on
transport tests.

The pinned xterm.js 6.0.0 public `registerOscHandler` can consume a standalone
query. Its built-in OSC 10/11 handler processes stacked query/set payloads
within one handler and emits color reports through an internal event. A
standalone `?` hook therefore does not suppress every report, while consuming
the whole mixed payload would also skip a color setter. The public `onData`
event merges terminal replies with user input; filtering reply-shaped bytes
there would risk discarding a user's identical input.

**Decision before implementation:** Review a minimal patch to the pinned
xterm package that exposes suppression at the individual foreground/background
report event while leaving setters and resets in the original handler, or use
a verified upstream API with the same semantics. Prefer the narrowly tested
patch if the public API remains unchanged. Record its exact package version,
patch bytes, upgrade check and rollback before editing product code. If neither
path can preserve setters and human input, stop this slice at investigation.

The first dependency patch targets `@xterm/xterm@6.0.0` and adds an opt-in
`suppressForegroundBackgroundReports` option at the report event in the
terminal source, both shipped bundles, and the typings. The
[`@xterm__xterm@6.0.0.patch`](../../../apps/desktop/patches/@xterm__xterm@6.0.0.patch)
has SHA-256 `37f97c942138dfbe2ebc25d485a64a84005222921dc34ded4790470c168c5577`.
The desktop installer lock pins the same hash. The option defaults to false.
The desktop application will enable it when managed reply negotiation lands.
Before upgrading xterm, rerun `terminalColorReports.test.mjs` against both
installed bundles and verify that the patch still targets only OSC 10/11
reports. To roll back this dependency-only change, restore the prior xterm
patch and installer lock together. The prior patch includes the existing
alternate-buffer wheel fix.

## Delivery units and checks

1. **Prove renderer suppression.** In the desktop terminal fixture, exercise
   standalone, stacked and mixed query/set OSC 10/11 sequences, including both
   terminators, split writes, replay, a setter followed by a query, and reset.
   Add the reviewed report-event suppression only for a negotiated managed
   runtime in `apps/desktop/src/terminalStore.ts` and the pinned xterm patch.
   The test must observe zero renderer-origin replies for managed data while
   colors still change as xterm would; the legacy path must still reply.
   Human input, including reply-shaped pasted text, must be delivered.
2. **Bind a managed runtime.** Extend the existing authenticated desktop and
   sidecar create/resume negotiation with a separate closed reply capability.
   Bind mode and a code-owned palette identity before Shell spawn; carry that
   identity in `replay-start` before any output. Reject an older renderer's
   attachment to an already managed runtime without ending its PTY. A newer
   renderer talking to an older sidecar, a missing capability, or an
   unqualified command keeps the legacy path. Check the renderer and Rust
   protocol fixtures in both compatibility directions. Compare the exact
   foreground/background bytes used by Rust with the pinned renderer palette
   so a future palette edit cannot silently make the two owners disagree.
3. **Recognize original live queries.** Add a bounded scanner beside
   `crates/orkworksd/src/runtime/terminal_color.rs` and feed it only from the
   original `DriverEvent::Output` path in `session_runtime.rs`, before the
   replay buffer publishes those same bytes. Accept only ADR 0128's exact
   seven-bit ground-level forms with BEL or ST. Pass all output bytes through
   unchanged. Cancelled, malformed, nested and oversized sequences offer no
   reply. A color setter, reset or unclassified sequence that could change a
   reported color permanently disables managed replies for that runtime.
   Unit tests must prove chunk-boundary invariance, bounded carry and that
   replay/catch-up cannot feed the scanner.
4. **Write one bounded internal reply.** Give the matching live runtime an
   internal color-reply command distinct from human `RuntimeCommand::Input`.
   Before the serialized PTY writer accepts it, check generation, stop state,
   a bounded queue and the platform's line discipline. A failed or uncertain
   check drops it. Do not hold the session lock across the write, retry an
   ambiguous write, or perform input bookkeeping, label or attention effects.
   Tests cover input/resize ordering, writer backpressure, stop, stale runtime,
   and a child that changes line discipline before dispatch.
5. **Verify the Shell path end to end.** In an isolated native Shell fixture,
   query before first attachment and while attached under both modes. Confirm
   exact fixed-format bytes, one reply per fresh query, none from replay after
   close/reopen or output-gap recovery, and no reply after exit or uncertainty.
   Compare a legacy session and mixed-version client. Run the focused desktop
   and Rust tests, then `bash scripts/verify-repo.sh`, applicable CI and the
   current-head `/code-review low` gate. Update the
   [harness contract](../../agents/harness-integration-contracts.md) with the
   test-only result and explicit absence of production qualification.

## Plan review

**Disposition: Investigate before execution.** The pinned renderer has no
verified public per-report suppression API, and the sidecar's PTY abstraction
has not yet proved the required line-discipline check on the selected Unix
platform. Resolve both with the bounded first-unit fixtures and review the
dependency choice before product code changes. The remaining units trace to
ADR 0128's ownership, compatibility, color-certainty and replay gates; the
separate harness matrix stays under #2348.

| Risk dimension | Rating and reason |
| --- | --- |
| Dependencies | 4 — xterm, renderer and sidecar must agree before spawn and attach. |
| Blast radius | 4 — terminal parser and writer paths serve every session, though eligibility starts test-only. |
| State changes | 2 — mode, palette certainty and reply ownership live only with one runtime. |
| Reversibility | Unknown — a pinned dependency patch has not been selected or rollback-tested. |
| Uncertainty | 5 — exact suppression and native line-discipline inspection remain unproved. |

No aggregate score is assigned while reversibility is unknown. The first
implementation PR must resolve the two investigation gates and rerun this
review only if its scope, interfaces or acceptance checks change materially.
