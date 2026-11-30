---
type: "Design"
title: "Session startup attention grace design"
description: "Design history: Session startup attention grace design."
tags: ["orkworks", "design"]
---

# Session startup attention grace design

## Problem

Every live session currently becomes `working` when its PTY emits any visible
output. Harnesses normally print banners, prompts, or other startup text, so a
newly launched session is briefly reported as Working even when it has not yet
begun work.

## Decision

Add a two-second, per-session startup grace period in the sidecar runtime.
During that period, generic terminal output remains fully persisted, replayed,
and visible, but does not update inferred attention from Idle to Working.
Once the deadline passes, visible terminal output follows the existing
process-inference behavior.

## Scope and behavior

- The grace period begins when a new session runtime is launched.
- It applies to all harnesses because it protects the shared terminal-output
  inference path rather than recognising individual banners.
- Existing explicit signals, including agent/harness-reported attention such as
  `waiting_for_input` and `blocked`, are not delayed or suppressed.
- Idle timing still records startup output normally, so a quiet session becomes
  idle through the existing timeout path.
- The deadline is runtime-only state; it is not persisted and does not apply to
  restored historical sessions.

## Alternatives considered

1. Suppress only the first output chunk. Rejected because startup banners can
   arrive in multiple chunks.
2. Filter known harness banners. Rejected because it is fragile and requires
   harness-specific maintenance.
3. Apply a two-second shared startup grace period. Chosen because it is small,
   harness-neutral, and preserves genuine output handling immediately after
   launch.

## Verification

Add runtime tests proving that visible output during the grace period does not
mark a new live session Working, while output after the deadline does. Run the
targeted Rust tests and the full Rust test suite.

## Codex terminal status during startup

The two-second grace applies to inferred Working from generic terminal output.
For a Codex runtime, the live PTY reader applies recognized OSC 7501 program
states in arrival order before checking the generic output path. A recognized
Working state can update attention during grace. Done returns it to Idle.
The runtime still checks session generation and preserves explicit user and
agent attention. The frames provide best-effort evidence of displayed UI
state. Prompt acknowledgement and native turn identity require separate
evidence.
[PTY output handler](https://github.com/Rambolarsen/orkworks/blob/522529d75007900ce6816000c3d499b06b1742b0/crates/orkworksd/src/runtime/session_runtime.rs#L3664)
· [ADR 0093](../../adr/0093-codex-terminal-program-status.md)

For hookless runtimes without a recognized status frame, plain PTY bytes
inside grace remain visible and replayable. Prompt echo trims the pending
echo buffer. Other visible startup output leaves the armed work signal
available for a later qualifying chunk. A banner that straddles the deadline
can still qualify on its post-grace portion. Successful PTY delivery cannot
distinguish a complete fast reply from a redraw with the same bytes.
[Generic promotion and echo filter](https://github.com/Rambolarsen/orkworks/blob/522529d75007900ce6816000c3d499b06b1742b0/crates/orkworksd/src/runtime/session_runtime.rs#L270)
· [OpenCode startup reproduction](2026-11-30-opencode-hookless-turn-observation-design.md#evidence-and-limits)

Ten focused sidecar tests passed on macOS arm64 using the build from
`843415ce573bf344182489e00bdf24ec67b850ab` and byte-identical sidecar
source at `522529d75007900ce6816000c3d499b06b1742b0`. They covered banner
grace, prompt echo, later promotion, synthetic Codex state sequences and
structured frames through a real PTY. The fixture supplies its own frames.
Installed-tool emission timing and Working visibility during a
sub-two-second turn remain unverified.
[Grace and replay test](https://github.com/Rambolarsen/orkworks/blob/522529d75007900ce6816000c3d499b06b1742b0/crates/orkworksd/src/runtime/session_runtime.rs#L7426)
· [Status trace test](https://github.com/Rambolarsen/orkworks/blob/522529d75007900ce6816000c3d499b06b1742b0/crates/orkworksd/src/session_application.rs#L13842)
· [Real PTY test](https://github.com/Rambolarsen/orkworks/blob/522529d75007900ce6816000c3d499b06b1742b0/crates/orkworksd/src/session_application.rs#L14310)

The generic fallback remains tracked in
[#884](https://github.com/Rambolarsen/orkworks/issues/884).
