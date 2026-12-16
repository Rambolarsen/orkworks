---
type: Fixture Evidence
title: Continuation handover and terminal-exit qualification
description: Bounded offline fixtures and sanitized per-adapter capability evidence for digest-bound ContinuationHandoverV1 initial delivery and terminal process/PTY exit observation under #740 and ADR 0146.
tags: [orchestration, continuation, capabilities, qualification, fixtures]
status: stable
workflow_status: offline-fixture-implemented
---

# Continuation handover and terminal-exit qualification

- Date: 2026-12-16
- Tracking: [#3533](https://github.com/Rambolarsen/orkworks/issues/3533) (follow-up 4 of 5 from [#3509](https://github.com/Rambolarsen/orkworks/issues/3509), under [#610](https://github.com/Rambolarsen/orkworks/issues/610), [#738](https://github.com/Rambolarsen/orkworks/issues/738), and [#740](https://github.com/Rambolarsen/orkworks/issues/740))
- Contracts: [ADR 0146](../adr/0146-bounded-fresh-session-continuation.md), [bounded fresh-session continuation design](../superpowers/specs/2026-12-16-bounded-fresh-session-continuation-design.md), [capability evidence register](agent-role-capabilities.md)
- Status: **offline source audit and deterministic qualification fixtures only** — no live coding-tool launches, no model turns, no production runtime activation, and no relaxation of `#740` role-profile guardrails.

## Scope and boundary

[ADR 0146](../adr/0146-bounded-fresh-session-continuation.md) requires version- and platform-specific `#740` capability evidence before any coding tool may enable orchestrated `auto_on_terminal_checkpoint` rotation:

1. Reliable delivery of a framed, digest-bound `ContinuationHandoverV1` initial context to a fresh native conversation without raw transcript injection or blind global `SessionStart` hooks.
2. Reliable observation of terminal process/PTY exit for that coding tool on the target platform, with explicit disclosure that direct-child process exit is a coding-tool boundary rather than OS proof of zero detached descendants.
3. Fail-closed admission: unqualified adapters remain restricted to ordinary manual Start (`#3530`) or blocked for orchestrated `auto_on_terminal_checkpoint`, with **no silent fallback**.

This record inspects the current source-owned launch, initial-prompt, and PTY-exit seams in `crates/orkworksd/` and adds a bounded offline qualification fixture suite wired into `pnpm --dir docs docs:check`. Because no owner-authorized live native tool batch ran in this slice, **all six coding-tool adapters remain unqualified and blocked for orchestrated `auto_on_terminal_checkpoint`**, and `generic-shell` is permanently disqualified.

## Inspected source seams

| Seam | Source location | Observed current behavior |
| --- | --- | --- |
| Built-in harness catalog | [harnesses-v2.json](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/resources/harnesses-v2.json) | Defines 7 active non-retired harnesses (`claude-code`, `opencode`, `codex`, `antigravity`, `aider`, `copilot`, `generic-shell`) and 1 retired harness (`gemini`). |
| Initial-prompt launch prep | [session_application.rs (`prepare_initial_prompt`)](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/session_application.rs#L7451-L7468) | Only stock `antigravity` launches move `initial_prompt` to argv (`--prompt-interactive={prompt}`); all other ordinary text-only launches forward `initial_prompt` to the PTY runtime. |
| Interactive PTY editor delivery | [session_runtime.rs (`InitialEditorPrompt`)](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/runtime/session_runtime.rs#L2646-L2945) | Enabled only for `codex`, `opencode`, and `claude-code` (`has_initial_editor`). Waits for bracketed paste (`\x1b[?2004h`), settles (`200 ms` Codex; `1500 ms` OpenCode v2.0.32 and Claude Code 2.1.292), pastes `\x1b[200~...\x1b[201~`, waits `200 ms`, then sends `\r`. Falls back to raw `{prompt}\r` after `10 s` if paste mode never enables; holds indefinitely on Claude Code's trust chooser (`itrustthisfolder`). |
| Immediate raw PTY write | [session_runtime.rs (`has_initial_editor == false`)](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/runtime/session_runtime.rs#L3758-L3785) | `copilot`, `aider`, and `generic-shell` queue raw `{prompt}\r` directly at spawn without waiting for TUI readiness or bracketed paste. |
| Argv prompt precedent & Windows ceiling | [image_context.rs (`apply_delivery`)](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/image_context.rs#L619-L725) | Image-attached launches already document version-gated argv prompt routes on macOS arm64 (and Windows x64 for Codex/Antigravity) plus the conservative `32,767` UTF-16 `CreateProcess` command-line ceiling (`WINDOWS_COMMAND_LINE_LIMIT`). None are wired or verified for `ContinuationHandoverV1`. |
| Terminal process/PTY exit observation | [session_runtime.rs (`child_exit_rx`, drain, finalization)](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/runtime/session_runtime.rs#L4021-L4371) | Direct child `wait()` closes `TaskRevocationGuard` immediately, closes `control_rx`, cancels pending writes, drains PTY output up to `READER_EXIT_DRAIN_GRACE` (`1 s`; plus `WINDOWS_READER_CANCEL_GRACE` `500 ms` on Windows ConPTY) so inherited slave FDs from detached descendants cannot hang exit, waits for queued `driver_rx` events (`should_finalize_driver_exit`), and classifies outcomes into `ended`, `killed`, or `error` (`pty_wait_failed`, `initial_prompt_delivery_failed`, `codex_native_server_exited`, `pty_child_exit_failed`). |

## Sanitized per-tool capability evidence register

Target platforms evaluated: `macos/aarch64`, `windows/x86_64`, `linux/x86_64`.

| Harness ID | Current ordinary initial-context seam | Source-observed delivery risks for `ContinuationHandoverV1` | Terminal exit observation status | Orchestrated `auto_on_terminal_checkpoint` disposition | Ordinary manual Start (`#3530`) |
| --- | --- | --- | --- | --- | --- |
| `codex` | PTY `InitialEditorPrompt` (`200 ms` settle); argv prompt only in `image_context.rs` | 10 s timeout falls back to raw `{prompt}\r`; no digest-bound handover framing or model-facing receipt; untrusted payload must reject `\x1b[201~`/control bytes; live native version not exercised | Generic runtime `child.wait()` + `1 s` drain verified in source/fixture; per-version native exit & app-server teardown unverified | **Unqualified / Blocked** (no silent fallback) | Allowed (manual Start only) |
| `claude-code` | PTY `InitialEditorPrompt` (`1500 ms` settle + trust hold); macOS argv `-- <prompt>` only in `image_context.rs` | First-run trust chooser (`itrustthisfolder`) holds indefinitely, blocking unattended rotation; 10 s timeout raw-PTY fallback; no native handover receipt; live native version not exercised | Generic runtime `child.wait()` + drain verified in source/fixture; per-version native exit unverified | **Unqualified / Blocked** (no silent fallback) | Allowed (manual Start only) |
| `opencode` | PTY `InitialEditorPrompt` (`1500 ms` settle); macOS argv `--prompt=<prompt>` only in `image_context.rs` | Startup dead window (`~1.1 s` measured on v2.0.32) drops early input; 10 s timeout raw-PTY fallback; no native handover receipt; live native version not exercised | Generic runtime `child.wait()` + drain verified in source/fixture; per-version native exit unverified | **Unqualified / Blocked** (no silent fallback) | Allowed (manual Start only) |
| `antigravity` | Stock argv `--prompt-interactive={prompt}` (`session_application.rs`) | Avoids PTY paste races, but lacks `ContinuationHandoverV1` framing, digest revalidation, and live native delivery receipt; Windows ConPTY must enforce `32,767` UTF-16 `CreateProcess` ceiling | Generic runtime `child.wait()` + drain verified in source/fixture; per-version native exit unverified | **Unqualified / Blocked** (no silent fallback) | Allowed (manual Start only) |
| `copilot` | Immediate raw PTY `{prompt}\r` (`has_initial_editor = false`) | No editor-readiness gate, no bracketed paste, no interactive argv prompt route; multiline handover risks silent drop or split turns; live native version not exercised | Generic runtime `child.wait()` + drain verified in source/fixture; per-version native exit unverified; `#740` role profiles remain unverified/no-go | **Unqualified / Blocked** (no silent fallback) | Allowed (manual Start only) |
| `aider` | Immediate raw PTY `{prompt}\r` (`has_initial_editor = false`) | No editor-readiness gate, no bracketed paste, no interactive argv prompt route, and no exact native resume; live native version not exercised | Generic runtime `child.wait()` + drain verified in source/fixture; per-version native exit unverified | **Unqualified / Blocked** (no silent fallback) | Allowed (manual Start only) |
| `generic-shell` | Platform login shell (`has_initial_editor = false`) | Writing handover text to a shell PTY executes it as shell commands; unsafe by construction | Not applicable for orchestrated continuation | **Disqualified** (hard-blocked; no silent fallback) | Blocked for continuation pre-fill/auto-delivery |

### Explicit security and quiescence findings

1. **No raw PTY fallback for orchestrated handovers.** While ordinary manual prompts allow `InitialEditorPrompt` to fall back to raw `{prompt}\r` after `10 s`, orchestrated continuation handover delivery must fail closed if a qualified channel is unavailable.
2. **Control-sequence and framing isolation.** Untrusted handover fields must reject ESC/C0/C1 control bytes (preventing `\x1b[201~` bracketed-paste breakout) and serialize inside single-line canonical JSON so embedded delimiter strings cannot spoof the `--- END UNTRUSTED CONTINUATION HANDOVER ---` boundary.
3. **Only `status == "ended"` satisfies the exit gate.** Nonzero exit (`pty_child_exit_failed`), wait failure (`pty_wait_failed`), failed prompt delivery (`initial_prompt_delivery_failed`), Codex native-server crash (`codex_native_server_exited`), user/orchestrator cancellation (`killed`), live children, and un-drained driver events all fail closed (`eligibleForAutoCheckpointGate = false`).
4. **Coding-tool exit boundary disclosure.** `READER_EXIT_DRAIN_GRACE` (`1 s`) and `WINDOWS_READER_CANCEL_GRACE` (`500 ms`) bound PTY finalization when a detached descendant inherits the PTY slave FD. That confirms `ADR 0146`'s explicit disclosure: observed process exit proves the coding tool exited and `TaskRevocationGuard` closed, not OS proof of zero background descendants touching the worktree.

## Bounded offline qualification fixtures

- Fixture implementation: [continuation-handover-qualification.mjs](https://github.com/Rambolarsen/orkworks/blob/main/docs/validation/continuation-handover-qualification.mjs)
- Deterministic test suite: [continuation-handover-qualification.test.mjs](https://github.com/Rambolarsen/orkworks/blob/main/docs/validation/continuation-handover-qualification.test.mjs)
- CI wiring: executed automatically by `pnpm --dir docs docs:check` via [docs/package.json](https://github.com/Rambolarsen/orkworks/blob/main/docs/package.json).

| Fixture oracle | Verified behavior |
| --- | --- |
| Built-in catalog parity | Reads `crates/orkworksd/resources/harnesses-v2.json` and verifies every active non-retired built-in harness has an explicit qualification record. |
| Canonical digest & framing | Verifies `orkworks.continuation-handover.v1\n` + canonical sorted-key JSON SHA-256 digest determinism (using null-prototype accumulators so JSON-parsed `__proto__` keys cannot be dropped), 8 KiB canonical JSON ceiling, 16 KiB envelope ceiling, 32-reference cap, bounded single-line identifier enforcement, complete mandatory `sourceBinding` field validation (including orchestrated binding fields when `sourceKind == "orchestrated_child"`), rejection of unknown fields (`rawTranscript`), rejection of ESC/C0/C1 control bytes (`\x1b[201~`), safe encapsulation of embedded delimiter strings, exact untrusted-context notice validation, exact canonical JSON delivery matching (rejecting duplicate JSON keys), and 1-byte tamper rejection. |
| Forbidden delivery channels | Rejects `raw_transcript`, `global_session_start_hook`, `raw_pty_immediate`, and `pty_paste_unverified`. |
| Windows ConPTY argv ceiling | Mirrors `check_windows_antigravity_command_line` (`32,767` UTF-16 code units including quote/backslash escaping and separators). |
| PTY initial-editor oracle | Verifies harness-specific default settle intervals (`200 ms` Codex, `1500 ms` OpenCode / Claude Code) and quiet-time settle reset on ongoing startup output (`paste_before_editor_ready`), post-paste submit settle (`200 ms`, `enter_before_post_paste_settle`), partial-paste abort before Enter, Claude trust-prompt hold (`blocked_on_interactive_trust_prompt`) plus chooser-dismissal release with fresh timeout (`\x1b[?2004l`), and fail-closed rejection when `\x1b[?2004h` never arrives (no raw PTY fallback). |
| Terminal exit observation oracle | Verifies `ended` clean exit `0`, lingering-descendant bounded drain across `macos/aarch64`, `windows/x86_64`, and `linux/x86_64` with `lingeringDescendantWarning = true`, `error` outcomes (`pty_child_exit_failed`, `pty_wait_failed`, `initial_prompt_delivery_failed`, `codex_native_server_exited`), `killed`, live process, and pending driver event drain. |
| Fail-closed adapter gate | Verifies every current built-in adapter across all three platforms returns `unqualified_blocked` (coding tools) or `disqualified` (`generic-shell`) with `silentFallbackAllowed = false`; verifies synthetic positive control requires every pinned version, platform, safe channel, native delivery receipt, native exit receipt, and `#740` role-profile proof simultaneously. |

## Verification and TDD evidence

Run from the repository root (Node 22):

```bash
node --test docs/validation/continuation-handover-qualification.test.mjs
pnpm --dir docs docs:check
pnpm --dir docs docs:build
```

TDD evidence: `continuation-handover-qualification.test.mjs` was authored first and executed before creating `continuation-handover-qualification.mjs`, failing as expected with `ERR_MODULE_NOT_FOUND`. Implementing `continuation-handover-qualification.mjs` and hardening untrusted-notice verification, single-line identifier and `sourceBinding` validation, null-prototype canonicalization, quiet-time paste readiness reset, chooser-release timeout reset, and the `200 ms` post-paste submit settle interval brought all 15 tests to green (`15/15 pass`, zero external dependencies, zero live coding-tool launches).

## Prerequisites for future version-pinned native qualification

Enabling orchestrated `auto_on_terminal_checkpoint` for any specific `(harnessId, exactVersion, os/arch)` tuple requires a separately authorized, bounded native qualification batch that records sanitized receipts for:

1. Exact tool binary identity/version and platform (`os/arch`).
2. Framed, digest-bound `ContinuationHandoverV1` delivery over a qualified non-hook, non-raw-transcript channel (preferring argv or structured protocol where supported) with verified receipt that turn 1 received the exact pinned bytes without truncation or raw-PTY fallback.
3. Observed clean exit (`0`), nonzero error exit, cancellation kill, and detached-descendant drain behavior on that exact platform/version.
4. Independent `#740` role-profile qualification in [agent-role-capabilities.md](agent-role-capabilities.md) (never bypassed by continuation qualification).
