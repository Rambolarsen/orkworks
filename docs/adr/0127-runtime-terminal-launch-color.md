---
type: Architecture Decision
title: Bind terminal launch color to the live runtime
description: Negotiate a launch color hint and replay the accepted mode with the runtime that received it.
tags: [orkworks, architecture, terminal, appearance]
status: stable
---

# Bind terminal launch color to the live runtime

- Status: accepted
- Deciders: project owner
- Date: 2026-11-30

## Context

Applications that select their own truecolor scheme can render low-contrast text when the embedded terminal changes its background. [Issue #2348](https://github.com/Rambolarsen/orkworks/issues/2348) tracks qualification and automatic switching. This decision covers the [launch-hint delivery](../superpowers/specs/2026-11-30-terminal-color-detection-design.md#launch-hint-delivery).

## Decision

- The authenticated harness list advertises `terminalColorHintVersion: 1`. A supporting desktop can send the committed effective appearance as an optional `terminalColorMode` of `light` or `dark` in create and resume. An older sidecar receives the legacy request shape.
- The sidecar resolves eligibility before publishing a runtime that can attach. The only accepted command in this delivery is an exact, test-only direct Shell fixture. Production eligibility is empty. A future launch adapter must prove the identity of the final executable before it can qualify. If its decision needs to happen after runtime admission, the attachment must process the initial resize while waiting and deliver the mode before its first output frame.
- The accepted mode replaces an inherited `COLORFGBG` for the matching PTY generation. Initial `replay-start` carries that mode before binary output. The current terminal handle uses that mode for the whole live run. Resume resolves a fresh mode, and historical replay retains its presentation settings.
- Existing manual appearance applies when the mode is absent. Any later production qualification requires release and downgrade evidence, including old renderers reconnecting to retained runtimes.

## Consequences

The process environment and its embedded terminal agree even when the desktop reconnects or changes its appearance. The empty production allowlist keeps the legacy launch and presentation path in service until actual readers qualify. [Live replay recovery](0121-live-terminal-output-recovery.md) and [listener access](0117-authenticated-sidecar-listener.md) retain their existing ownership.

## Amendment on 2026-11-30

[ADR 0128](0128-live-pty-color-reply-ownership.md) records the separate owner decision for managed OSC replies. The launch-hint contract and its qualification gate remain in effect.
