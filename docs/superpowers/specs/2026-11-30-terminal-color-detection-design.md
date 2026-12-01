---
type: Design
title: Terminal color detection for qualified harnesses
description: Proposed launch color hints and replay-safe OSC color replies for embedded terminals.
tags: [orkworks, terminal, appearance, harness]
status: draft
---

# Terminal color detection for qualified harnesses

[Issue #2348](https://github.com/Rambolarsen/orkworks/issues/2348) follows the
[appearance settings change](https://github.com/Rambolarsen/orkworks/pull/2350).
The launch-hint delivery is accepted under
[ADR 0127](../../adr/0127-runtime-terminal-launch-color.md). The fixed OSC
reply exception is accepted under
[ADR 0128](../../adr/0128-live-pty-color-reply-ownership.md). OSC implementation
and the first production qualification remain open.

## Evidence

The pinned xterm.js 6.0.0 browser terminal already answers OSC 10 and 11 from
its current theme service. Its replies use the same `onData` interface as
keystrokes. An isolated native Electron fixture using the renderer at
`ee8a02b3edc9a8540330d62df07c1342b7a893d1` and a simulated WebSocket emitted
zero replies during startup, two exact Phosphor Light replies once interactive,
and two more after reattach replayed the query. A separate local Shell PTY
fixture returned both reply pairs to the same process when the query was
replayed. These tests used supplied color values or the appearance-branch
palette and did not exercise a production sidecar or coding harness.

The sixteen default palette pairs at that head measured at least 7.06:1
foreground-to-background contrast. Explicit dark Phosphor foreground RGB
against light Phosphor background measured 1.49:1. Default palette contrast
alone cannot qualify a harness's truecolor output.

The PTY environment forwards inherited `COLORFGBG` today. The shared terminal
overrides set `TERM` and `COLORTERM`, but they have no embedded palette input.
The [MVP terminal contract](../../../specs/orkworks-mvp.md#session-lifetime)
and [live recovery ADR](../../adr/0121-live-terminal-output-recovery.md)
allow retained output to arrive on both attachment and catch-up. A replay
marker describes transport history. It cannot tell whether the process
already received a reply.

## Launch-hint delivery

Use a launch hint only for harness versions and platforms that demonstrate
that they read it and render readable light output. Start with an empty
qualification list. Preserve the existing manual opt-in and dark default
for other sessions. Leave coding-tool settings alone.

Resolve one effective terminal mode for an eligible launch before the PTY
spawns. Bind it to that runtime generation and use the same mode for its
launch environment, initial xterm palette and reattachment. For a qualified
runtime using the launch hint, apply a later appearance-mode change on its
next launch or resume. Switching selection, reattaching or recovering output
cannot change the mode of the existing process. Sessions outside the
launch-hint path retain the appearance change's manual controls.

Treat `COLORFGBG` as a coarse foreground/background hint for a proven reader.
Use `0;15` for light and `15;0` for dark only where the exact consumer
interprets those values as intended. Replace any inherited value for
qualified launches so it cannot contradict the selected mode. Unknown
versions, custom launch overrides, missing mode data, and known or possible
conflicts with an explicit coding-tool theme receive neither new hint.
Automatic mode stays dark in those cases and the existing environment
policy still applies. Qualify a harness only if the applicable theme
configuration can be established from documented, read-only evidence at
launch, or if the tested supported configurations all honor the hint.
Reject ambiguous configuration and let users keep their explicit theme.

Carry the requested mode through the existing authenticated create and resume
paths as a closed light/dark value. The sidecar validates it against the
resolved launch identity and qualification record before injecting a hint.
Keep the accepted mode with the live runtime. Each successful attachment
returns it in the existing replay-start control message, before the first
output frame, so the same mode is available after desktop restart. Apply it
only to the terminal handle for the socket that received it. A stale or
disposed handle cannot update a replacement. Missing, unsupported or
rejected mode data falls back to dark in automatic mode. The manual opt-in
remains available on the legacy path.

An older desktop sends no mode. A newer desktop confirms sidecar support
before requesting it. Remove runtime-scoped mode data when its runtime ends.
Historical replay keeps using its presentation settings.

## OSC-dependent harnesses

Leave automatic light mode disabled for OSC-dependent harnesses until the
reply path is qualified. Keep xterm's built-in replies on the legacy path.

For the separately reviewed OSC delivery, give one owner per managed runtime
the ability to answer fresh, exact OSC 10/11 queries. The proposed owner is the
sidecar's PTY runtime. It can see queries before the first WebSocket attaches.
Recognize only complete queries in the original live output stream, including
a sequence split across reads and either supported terminator. Enqueue a
bounded reply through the existing serialized PTY writer with runtime identity
and generation checks. Hold no session lock across a write. A stale, ended,
overloaded or failed runtime drops the reply. After an ambiguous write,
avoid a retry that could give the process a second reply. Each new query
from the live process gets its own reply opportunity, even when successive
queries are byte-identical.

For a managed runtime, suppress xterm's OSC 10/11 query replies at the parser
for all renderer input, including replay, recovery and historical data. Let
other OSC behavior continue through xterm. Gate the managed runtime on a
renderer and sidecar that both support the new ownership contract. A mixed or
unknown pair stays on the legacy path with automatic light mode disabled.
The fresh-stream owner must never parse a WebSocket replay or replay checkpoint
as a new request, and renderer suppression must be active before the first
output frame for a managed runtime.

Color-setting and color-reset OSC commands can change the values a query
should return. An OSC implementation plan must specify how the runtime
tracks those commands consistently with xterm, including after gaps, or how
it disables managed replies when the effective colors become unknown.
Readers must never receive a guessed palette from the sidecar. Bound parser
carry-over, queued reply bytes and reply rate. Preserve all original output
bytes, replay cursors and existing recovery behavior. Retain the current
human-input gate.

The owner accepted the narrow terminal-protocol reply exception to the
[MVP input boundary](../../../specs/orkworks-mvp.md#control-boundary).
[ADR 0128](../../adr/0128-live-pty-color-reply-ownership.md) records the
matching live PTY's authority, renderer suppression, and the conditions
for dropping a reply. Production qualification remains empty.

## Qualification and acceptance

For the launch-hint delivery, exercise the real child environment and
renderer attachment with a test-only qualified Shell. Cover both modes,
inherited values, rejected requests, stale sockets, resume, and both
mixed-version directions. Confirm that the production list is empty until
the first harness qualifies. The legacy OSC path stays in service during
this delivery, including the observed replay behavior.

For OSC delivery, use Shell first to exercise exact reply bytes under dark
and light. Emit the query before first attach and during an interactive
attachment. Check both terminators, chunk splits, process exit, stale runtime,
malformed queries, writer backpressure, old-client compatibility, and
close/reopen with retained and evicted output. One original query must
produce at most one reply. Replaying it must produce zero additional replies.

Before enabling a harness in either delivery:
- Record exact harness version, executable, OS, initial theme setting,
  launch or resume path, observed detection mechanism, and readable prompt,
  diff and code output. Vary the launch hint independently of the OSC replies
  to determine which input the harness actually uses. Verify one fixed-theme
  configuration as a negative control. Include Codex, Claude Code, OpenCode,
  Antigravity and Shell. Gemini CLI is retired and remains historical only.
  Other harnesses require their own positive evidence before eligibility.
- Verify dark fallback, existing manual opt-in, display across startup and
  reattach, and palette contrast. Do not infer truecolor readability from
  the configured default foreground. A passing Shell fixture establishes
  transport behavior. It does not qualify a coding harness.
- Update the harness integration contract with each qualified combination
  and the corresponding evidence before enabling it.
