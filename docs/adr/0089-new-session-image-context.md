---
type: Architecture Decision
title: New sessions own bounded local image context
description: Approved attachment ingestion, authenticated creation, storage lifetime, and coding-tool delivery.
tags: [orkworks, sessions, images, protocol]
status: stable
---

# New sessions own bounded local image context

- Status: accepted
- Deciders: repository owner, approved 2026-10-23
- Date: 2026-10-23

## Context

New agent session currently accepts only text. The user requested clipboard
paste, drag and drop, and an attachment button. Browser image ingestion crosses
the renderer/main/sidecar boundary and requires explicit storage and delivery
ownership rather than assuming a filename is visible to the selected model.

## Decision

Use the approved [image-context contract](../../specs/session-image-context.md),
tracked by [#979](https://github.com/Rambolarsen/orkworks/issues/979).
The composer owns transient previews. Electron main validates bounded bytes
and captures the selected workspace. Authenticated additive session creation
lets the sidecar validate and retain private, session-owned image files.
A compiled, evidence-gated delivery policy supplies native image argv or verified
image references to supported coding tools. Unsupported routes fail visibly.
Existing text-only creation and permission policies remain compatible.

## Consequences

All three input methods share behavior and validation. Images remain available
through remembered-session resume and are deleted with their owning session.
Creation gains bounded binary data handling, main-only authorization for images,
and an explicit sidecar capability handshake. Tool/provider support requires
real launch evidence; documentation and synthetic fixtures alone cannot enable
an adapter. The owner approved dependent implementation on 2026-10-23.

## Amendment — 2026-10-30

The owner approved [#1168](https://github.com/Rambolarsen/orkworks/issues/1168):
the qualified native Codex route uses a stable minimum version (0.163.0) and a
successful installed `--help` probe advertising `--image <FILE>...`, rather than
an exact release allowlist. The existing macOS arm64 scope remains. Qualification
establishes the delivery interface; subsequent compatible releases do not each
need a new visual fixture. Other adapters/platforms still require real launch
evidence. Bounded probes reject missing or unsuccessful evidence, and runtime
errors remain observable. Storage, authentication and prompt ownership are unchanged.

## Amendment — Windows private bundle approval (2026-11-26)

The owner approved the [Windows storage design](../superpowers/plans/2026-11-26-windows-codex-image-storage.md)
for #1674. The first Windows profile uses local NTFS, owner-only protected
ACLs, and handle-relative storage operations. It preserves the existing
bundle format, atomic publication before session persistence, and ordinary
JSON-managed retention. Production support still requires the native storage
checks and the disposable live Codex qualification in the plan.

## Amendment for Windows cleanup (2026-11-27)

Windows Forget, retention, and startup image recovery bind filesystem effects
to the active workspace lease. A flushed private cleanup receipt identifies
the exact bundle directory while its manifest is retired. Recovery can use the
receipt to remove only an empty matching directory. This preserves retryability
without an existing-session format migration. The initial Windows x64 route
pins native Codex 0.172.0 through launch and requires fixed local NTFS.

The [Windows Codex upgrade compatibility proposal](../superpowers/specs/2026-11-30-windows-codex-image-upgrade-design.md)
was approved on 2026-12-05; see the final amendment for the qualified compatibility policy.

## Amendment for Windows Antigravity CLI delivery (2026-11-29)

The owner authorized new-session image context for Antigravity CLI (`agy.exe`)
on Windows x64 ([#2330](https://github.com/Rambolarsen/orkworks/issues/2330)).
This route reuses the qualified fixed local NTFS private bundle store,
preflight dispatch handle pinning, and native `.exe` executable pinning without
widening filesystem permissions or altering trust/approval flows. Because
Antigravity CLI has no `--image` flag, OrkWorks delivers explicit local image
paths inside `--prompt-interactive=<prompt>` (disabling queued PTY prompt
submission) while keeping session labels and Peon hints bound to the clean user
prompt. Admission requires a pinned native `.exe` whose bounded `--version`
probe reports exactly `1.5.20` and whose successful `--help` probe
advertises `--prompt-interactive`, gated on real Windows x64 launch
qualification before activation. Capability discovery and session creation
require the standard startup arguments with an optional model selection.

## Amendment - approved Windows upgrade compatibility (2026-12-05)

The owner approved the [compatibility design](../superpowers/specs/2026-11-30-windows-codex-image-upgrade-design.md)
for Codex (#2375) and Antigravity (#2990). Stable native versions at or above
the respective qualified floors (0.172.0 and 1.5.20) require complete,
strict version banners and successful bounded help probes on the pinned
executable; overflow and ambiguous version streams fail closed. Existing
storage and launch custody remain unchanged. Native qualification on Windows
x64 fixed local NTFS confirmed Codex 0.174.0 byte-identical, ordered delivery
and exactly one initial image-bearing turn for both starts, plus typed
denied-read refusal. A model visual omission was reproduced in the direct
Codex control. Antigravity 1.5.25 passed both visual starts and denied-read
refusal. See the [qualification evidence](../superpowers/plans/2026-12-05-windows-image-compatibility.md).
These compatibility checks do not claim every later release/model was tested.

## Amendment — macOS arm64 Antigravity CLI delivery (2026-12-06)

The owner authorized new-session image context for Antigravity CLI (`agy`) on
macOS arm64 ([#3044](https://github.com/Rambolarsen/orkworks/issues/3044)).
This route reuses the existing private Unix (`0700`/`0600`) session image
bundle store and delivers explicit local image paths inside
`--prompt-interactive=<prompt>` (with queued PTY prompt submission disabled and
session labels/Peon hints bound to the clean user prompt), without widening
filesystem permissions or automating trust/approval dialogs. Both capability
discovery and session creation require stock Antigravity startup arguments
(with an optional model selection) plus successful three-second, 64 KiB
per-stream `--version` and `--help` probes (rejecting overflow) that report a
complete single-stream stable version banner at or above `1.5.25` and advertise
`--prompt-interactive` in a single stream. Live macOS arm64 OrkWorks PTY
qualification against installed `agy` 1.5.25 (Gemini 4 Neon High) confirmed
single-turn visual identification for both the two-image ordered prompt and the
image-only prompt from private `0700`/`0600` storage containing spaces and `é`;
compatibility admission for newer stable versions does not claim every future
release or model was visually tested.

## Amendment — Live terminal file drop and clipboard image paste (2026-12-06)

The owner approved
[Live terminal image attachments and file drop](../superpowers/specs/2026-12-06-live-terminal-image-attachments-design.md)
([#3098](https://github.com/Rambolarsen/orkworks/issues/3098)) on 2026-12-06 to
enable terminal-native file drag-and-drop and clipboard image paste (`Cmd+V`,
`Ctrl+Shift+V`, Edit → Paste, right-click Paste) for already-running sessions
across all harnesses and generic shell without per-harness launch allowlists.
Local file drops resolve paths via Electron preload (`webUtils.getPathForFile`),
reject control characters (and `"` on Windows), apply OS-appropriate quoting
(POSIX single quotes, Windows double quotes), and paste into the active PTY
without pressing Enter. Normal text paste (including rich-app text+image
clipboards) and macOS `Ctrl+V` passthrough remain unchanged. In-memory
clipboard images validate and persist through main-only IPC
(`attach-live-session-images`), a zero-probe capability check
(`GET /session-image-context?scope=live`), and main-only authenticated
`POST /sessions/:id/images` into the existing private
`session-images/<session-id>/` store (`0700`/`0600` on Unix; fixed local NTFS
owner-only ACLs on Windows x64) using locked leaf names
`live-<canonical-lowercase-uuid>.{png,jpg,webp}` with a cumulative cap of 64
images and 100 MiB per session. Bundle cleanup validators
(`storage/windows.rs` and `storage/sql_cleanup.rs`) expand to accept this
locked grammar and 64-image bound; rollback is forward-only (disable live
attach while retaining the expanded cleanup validators so Forget and retention
continue removing live-attached bundles cleanly).

## Amendment — macOS arm64 Claude Code delivery (2026-12-06)

The owner authorized qualifying and enabling new-session image context for
Claude Code (`claude`) on macOS arm64
([#3058](https://github.com/Rambolarsen/orkworks/issues/3058)). This route
reuses the existing private Unix (`0700`/`0600`) session image bundle store and
delivers explicit local image paths inside the initial positional argv prompt
(`-- <prompt>`, instructing the agent to inspect each file in order using the
`Read` tool, with queued PTY prompt submission disabled and session labels/Peon
hints bound to the clean user prompt), without widening filesystem permissions
or automating trust/approval dialogs. Both capability discovery and session
creation require stock startup arguments (with an optional model selection)
plus successful three-second, 64 KiB per-stream `--version` and `--help` probes
(rejecting overflow) that report a complete single-stream stable version banner
`MAJOR.MINOR.PATCH (Claude Code)` at or above `2.1.332` and `Usage: claude ...
[prompt]` in a single stream. Live macOS arm64 OrkWorks PTY qualification
against installed `claude` 2.1.332 (Sonnet 5.5, medium effort) in a trusted
workspace confirmed single-turn visual identification for both the two-image
ordered prompt and the image-only prompt from private `0700`/`0600` storage
containing spaces and `é`; compatibility admission for newer stable versions
does not claim every future release or model was visually tested.

## Amendment — macOS arm64 OpenCode 2 delivery (2026-12-06)

The owner authorized qualifying and enabling new-session image context for
OpenCode 2 (`opencode`) on macOS arm64
([#3065](https://github.com/Rambolarsen/orkworks/issues/3065)). This route
reuses the existing private Unix (`0700`/`0600`) session image bundle store and
delivers explicit local image paths inside `--prompt=<prompt>` (instructing the
agent to inspect each file in order using the `read` tool, with queued PTY
prompt submission disabled and session labels/Peon hints bound to the clean
user prompt), without widening filesystem permissions or automating
trust/approval dialogs. Both capability discovery and session creation require
stock startup arguments (allowing `--standalone` and/or `--model {model}`) plus
successful three-second, 64 KiB per-stream `--version` and `--help` probes
(rejecting overflow) that report a complete single-stream stable version banner
`opencode vMAJOR.MINOR.PATCH` at or above `2.4.5` and advertise `--prompt` in a
single stream. Live macOS arm64 OrkWorks PTY qualification against installed
`opencode v2.4.5` (GLM-5.3-Flash) in a trusted workspace confirmed single-turn
visual identification for both the two-image ordered prompt and the image-only
prompt from private `0700`/`0600` storage containing spaces and `é`;
compatibility admission for newer stable versions does not claim every future
release or model was visually tested.

## Amendment — Windows x64 Claude Code delivery (2027-01-01)

The owner authorized extending new-session image context for Claude Code
(`claude.exe`) to Windows x64
([#4364](https://github.com/Rambolarsen/orkworks/issues/4364)), following the
same pattern as the existing Windows Codex and Antigravity routes. This route
reuses the existing fixed local NTFS private bundle store, preflight dispatch
handle pinning, and native `.exe` executable pinning built for those two
harnesses without widening filesystem permissions or altering trust/approval
flows — no new storage, ACL, or retention design is required. Delivery reuses
the same positional argv prompt mechanism as macOS arm64 (`-- <prompt>`,
instructing the agent to inspect each file in order using the `Read` tool,
with queued PTY prompt submission disabled and session labels/Peon hints bound
to the clean user prompt). Admission requires a pinned native `claude.exe`
whose bounded `--version` probe reports a complete single-stream stable
version banner `MAJOR.MINOR.PATCH (Claude Code)` at or above `2.1.332` and
whose successful `--help` probe advertises `Usage: claude ... [prompt]` in a
single stream — the same qualification predicates already used on macOS arm64,
confirmed to match the real Windows x64 CLI's `--version`/`--help` output.
Capability discovery and session creation require the standard startup
arguments with an optional model selection. Live Windows x64 OrkWorks PTY
qualification against installed `claude.exe 2.1.358` (Opus 5.6, medium
effort) in this trusted workspace, with private fixed-local-NTFS storage
containing spaces and `é`, confirmed single-turn visual identification for
both the two-image ordered prompt (`red, green, blue, orange`, exact order)
and the image-only prompt (red circle, green square), and a typed
`ImageAttachmentUnavailable` startup failure with no spawned PID for an
exclusively locked attachment. The opt-in
`image_context::tests::qualify_installed_image_delivery` and
`qualify_windows_claude_code_production_delivery_resolves_the_native_executable`
fixtures both passed.
