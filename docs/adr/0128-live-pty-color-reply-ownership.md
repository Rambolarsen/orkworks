---
type: Architecture Decision
title: Give the live PTY sole ownership of managed color replies
description: Bound automatic OSC 10 and 11 replies to qualified runtimes, original PTY output and matching renderer suppression.
tags: [orkworks, architecture, terminal, replay]
status: stable
---

# Give the live PTY sole ownership of managed color replies

- Status: accepted
- Deciders: project owner
- Date: 2026-11-30

## Context

[Issue #2348](https://github.com/Rambolarsen/orkworks/issues/2348) tracks terminal theme detection. [ADR 0127](0127-runtime-terminal-launch-color.md) binds a launch hint to the live runtime. Some harnesses use OSC 10 or 11 replies and can override that hint. The legacy xterm.js renderer can miss a startup query before attachment or repeat a reply when it parses retained output during reconnect.

The pinned xterm.js 6.0.0 renderer emits color replies through the same `onData` interface as keystrokes. In a native Electron fixture, handlers for an exact `?` payload stopped standalone replies. Stacked and mixed query/set sequences still produced replies. A color setter changed the next reply. OSC 111 restored the configured background, and the terminal reset used during recovery left the changed color in place.

A second fixture observed one renderer reply for a split introducer and two for identical fresh queries. CAN and SUB cancelled the query. The renderer also replied to an OSC with a leading-zero selector, ignored C0 bytes, UTF-8 C1 controls, a bare ESC after a query, and an apparent OSC following a DCS introducer. These cases require renderer suppression at the individual report event. They do not expand the driver's reply grammar.

A local macOS arm64 Shell PTY fixture showed that a reply sent while canonical input and echo were enabled echoed and became part of the next input line. With both disabled, the child received the exact bytes immediately. Reading the PTY master's line discipline observed both states. The program can change its line discipline between that observation and the write.

## Decision

- The exception to the [MVP input boundary](../../specs/orkworks-mvp.md#control-boundary) gives the matching live PTY driver sole authority to send fixed-format foreground or background replies. Match the exact seven-bit byte forms `ESC ] 10 ; ?` and `ESC ] 11 ; ?` at ground level, immediately terminated by BEL or `ESC` followed by a backslash. Use the latter terminator for replies. Each fresh occurrence offers one reply opportunity. Replay, catch-up, checkpoints, cancelled strings and ambiguous sequences offer zero. Pass the original bytes through to the renderer in order.
- Negotiate a supported renderer and sidecar before admitting a managed runtime. Bind a code-owned palette and mode before spawn and use the same palette through reattachment. Replay starts with the agreed identity before any output. Older pairs continue on the legacy path. A renderer without suppression support receives an attachment refusal if it connects to an already-managed runtime. The PTY remains live.
- Suppress xterm foreground and background report events for the managed runtime before the first output frame, including stacked queries and queries in mixed setter payloads. Keep the terminal's setter, reset and other OSC behavior in service. Stop answering on the sidecar once a color setter, reset, or an ambiguous sequence could invalidate its foreground or background. Detecting potential mutations must account for the renderer's broader syntax. A candidate scanner without proof that it recognized a potentially color-changing sequence loses color certainty. The first slice stays silent for the rest of that runtime after losing color certainty.
- Serialize replies through the runtime's existing PTY writer with their own internal provenance, bounded admission and finite write lifetime. The request side supplies neither arbitrary bytes nor user-input authority. Before dispatch, check runtime identity, stop state, and the required line discipline. Drop if the check is unavailable or the runtime is no longer eligible. Never retry an ambiguous write. Reply completion cannot advance startup prompts, record accepted user input or alter labels, attention or input history.
- Launch with an empty production qualification list. Start with synthetic Shell fixtures. A later harness/platform combination requires live evidence that it owns a raw query reader for the reply lifetime, preserves startup and resume readability, and handles losses or unsupported queries. Record mixed-version and retained-runtime downgrade evidence before activation.

## Consequences

Managed color replies can precede desktop attachment and retain a single live source across reconnect. Legacy terminals keep xterm's existing reply behavior. The exception changes neither Peon's observer role nor the explicit approval required for session-plan review prompts. The [qualification matrix](../superpowers/specs/2026-11-30-terminal-color-detection-design.md#qualification-and-acceptance) tracks verification and release gates.
