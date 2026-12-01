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

[Windows mode evidence](../../validation/windows-conpty-input-mode.md) shows
that the native host pipe handles cannot read the attached child's console
mode through GetConsoleMode. Windows dispatch-time mode and bounded writer
qualification remain tracked in [#2599](https://github.com/Rambolarsen/orkworks/issues/2599).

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
   Use `terminalColorReplyVersion: 1` in the authenticated harness capability
   response and launch/resume body. Send `terminalColorReplyVersion=1` on the
   authenticated terminal WebSocket URL. Check it under the attachment lock
   before claiming the runtime. Prepend the bound mode and
   `terminalColorReplyPalette: "phosphor-v1"` to the replay frame. Keep that
   palette for the lifetime of the renderer attachment, including application
   appearance changes. Unknown managed identities and output before
   `replay-start` refuse the stream. Existing sidecars already send that
   marker before output. The exact Unix Shell fixture exercises negotiation
   and queries while attached. Production command qualification stays empty.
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
   The native write proof sets nonblocking mode once on an isolated Unix PTY.
   Master descriptor clones share their status flags, so the runtime must
   prepare the master before starting I/O and keep its reader and human
   writer compatible with nonblocking operation. At dispatch the proof checks
   for a nonblocking master, observes raw input without echo, and checks
   eligibility again. It writes a code-owned 25-byte sequence in one call.
   A short write, interruption, or full queue offers no retry. The proof is
   built only in tests. The fixture driver observes the original read
   timestamp and carries at most four queued queries for 250 milliseconds.
   It admits at most 16 per one-second window. The driver checks pending
   controls and human writes first and revalidates runtime ownership and
   stop state immediately before the native attempt. Losing color certainty
   or the output reader clears the queue. Stop and child exit checks are
   point-in-time observations. The reply never enters the human
   write-completion path.
   The Shell fixtures explicitly disable extended input processing with
   `-iexten` and newline echo with `-echonl` when entering raw mode.
5. **Verify the Shell path end to end.** In an isolated native Shell fixture,
   query before first attachment and while attached under both modes. Confirm
   exact fixed-format bytes, one reply per fresh query, none from replay after
   close/reopen or output-gap recovery, and no reply after exit or uncertainty.
   Compare a legacy session and mixed-version client. Run the focused desktop
   and Rust tests, then `bash scripts/verify-repo.sh`, applicable CI and the
   current-head `/code-review low` gate. Update the
   [harness contract](../../agents/harness-integration-contracts.md) with the
   test-only result and explicit absence of production qualification.
   The native sidecar fixture forces eviction through original Shell output,
   then recovers its checkpoint and a retained foreground query while the Shell
   is still reading raw input. The WebSocket fixture checks the gap frame and
   the unmodified query bytes. The native Electron fixture checks that restoring
   the checkpoint and drawing the retained output produce no renderer reply
   and preserve subsequent human input.

## Plan review

**Disposition: Ready for the test-only live driver.** The native Electron fixture proves
per-report suppression in the pinned renderer. A macOS PTY experiment read
the child line discipline from the master and distinguished canonical echo
from immediate raw input. The native write fixture passed on macOS and Linux
and exercises the one-attempt operation, mode changes, and saturation.
Verify serialization and unchanged replay bytes against the live Shell
fixture. Production qualification stays empty.

| Risk dimension | Rating and reason |
| --- | --- |
| Dependencies | 4 — xterm, renderer and sidecar must agree before spawn and attach. |
| Blast radius | 4 — terminal parser and writer paths serve every session, though eligibility starts test-only. |
| State changes | 2 — mode, palette certainty and reply ownership live only with one runtime. |
| Reversibility | 3 — downgrade legacy pairs by omitting the capability. A retained managed runtime requires a compatible renderer until it exits. |
| Uncertainty | 4 — suppression and line-discipline inspection have native evidence. The bounded writer and end-to-end fixture remain open. |

The negotiation review covers both version directions, retained-runtime
refusal before attachment, and the bound palette. The remaining units trace
to ADR 0128's writer, color-certainty and replay gates.

## Fixture verification

The test-only Unix Shell driver sends fresh fixed-format replies under the
negotiated palette. The follow-up fixtures verify eviction and recovery,
legacy renderer ownership, observed child exit with the PTY held open,
and exact legacy client bytes delivered over the authenticated WebSocket.
[Live driver](https://github.com/Rambolarsen/orkworks/pull/2615)
[Replay recovery](https://github.com/Rambolarsen/orkworks/pull/2622)
[Legacy Electron replies](https://github.com/Rambolarsen/orkworks/pull/2643)
[Observed Shell exit](https://github.com/Rambolarsen/orkworks/pull/2664)
[Legacy WebSocket replies](https://github.com/Rambolarsen/orkworks/pull/2671)

The [first live qualification candidate](../specs/2026-11-30-terminal-color-detection-design.md#first-candidate-for-live-qualification)
defines the evidence required for an exact Codex CLI build. The Shell fixtures
establish the transport baseline. Production qualification remains empty.
