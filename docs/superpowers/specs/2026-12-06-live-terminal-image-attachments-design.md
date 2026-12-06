---
type: Design Proposal
title: Live terminal image attachments and file drop
description: Owner-approved terminal-native file drop and private session-owned clipboard image paste for already-running OrkWorks sessions across all harnesses (#3098).
tags: [orkworks, sessions, images, terminal, protocol]
status: stable
workflow_status: accepted
---

# Live terminal image attachments and file drop

- **Issue:** [#3098](https://github.com/Rambolarsen/orkworks/issues/3098)
- **Status:** Approved by repository owner on 2026-12-06
- **Related:** [New-session image context](../../../specs/session-image-context.md), [ADR 0089](../../adr/0089-new-session-image-context.md), [Implementation plan](../plans/2026-12-06-live-terminal-image-attachments.md)

## Intent and why

New-session image context handles attaching images when launching a brand-new session. Once a session is already running in OrkWorks' embedded Electron/xterm.js terminal, users expect the same two workflows that work in native macOS/Linux/Windows terminals across every coding tool:

1. **Dragging a file onto a running terminal** pastes its local path into the active prompt.
2. **Pasting a clipboard screenshot (`Cmd+V`, `Ctrl+Shift+V`, Edit → Paste, right-click Paste)** inserts the image into the active prompt.

Unlike new-session launch—which requires harness-specific CLI startup flags—already-running coding tools (Antigravity CLI, Claude Code, Codex, OpenCode, Gemini, Copilot, custom tools, and plain shells) already accept local file paths pasted into their live terminal input.

## Approaches considered

1. **Selected — Terminal-native file drop + private session-owned clipboard image paste:** Dropped local files paste their safely quoted original path into the PTY (supporting images and any other local file/folder). Clipboard screenshots / in-memory images are validated and saved into `session-images/<session-id>/` via Electron main + authenticated sidecar endpoint, and the saved path is pasted into the PTY without pressing Enter.
2. **Rejected — Minimal terminal-only parity without sidecar storage:** Forwarding `\x16` (`Ctrl+V`) breaks on harnesses without built-in OS clipboard image readers and varies across OSes; writing to OS temp files bypasses OrkWorks' private `0700`/`0600` / NTFS ACL custody and Forget/retention cleanup.
3. **Rejected — Explicit Attach toolbar button and live thumbnail tray:** Unnecessary UI chrome when native paste and drag-drop cover the workflow.

## Approved design

### 1. Interactivity gate & path formatting
- Both drop and clipboard image paste operate only on live, interactive terminals in `CenterPanel` (`backendStatus === "connected"`, attached handle not disposed/ended/unavailable, `!starting`, `!disableStdin`). Read-only surfaces still prevent Chromium navigation on file drop (`dropEffect = "none"`).
- Reject paths containing ASCII C0 (`0x00–0x1F`), DEL (`0x7F`), or C1 (`0x80–0x9F`) control characters.
- **POSIX:** emit safe unquoted paths (`/^[A-Za-z0-9._/@:+-]+$/`, not starting with `~` or `-`) unquoted; wrap all other paths in POSIX single quotes (`'...'` escaping embedded `'` as `'\''`).
- **Windows:** reject `"` in addition to control characters; wrap paths containing whitespace or shell metacharacters in double quotes (`"..."`), matching Windows Terminal and preserving `cmd.exe` and TUI compatibility (OrkWorks never presses Enter, so the user inspects the pasted text before running it).
- Join multiple paths with `" "` and append a single trailing space `" "`; never append `\r` or `\n`. Always insert via `terminal.paste(formatted)` so xterm.js respects bracketed-paste mode.

### 2. Drag-and-drop & clipboard precedence
- Preload exposes `getPathForFile(file)` using Electron `webUtils.getPathForFile`.
- **Drag-and-drop:** local files paste their quoted local paths; non-local in-memory images (`PNG`/`JPEG`/`WebP`) save via the live attachment pipeline; mixed local + non-local drops or unsupported/URL-only drops fail atomically with a non-focus-stealing `role="status"` inline notice.
- **Clipboard paste (`onPasteCapture`):**
  - **Branch A (Finder/Explorer file copy):** all clipboard `File` entries resolve to local paths and `text/plain` is empty or matches the file basenames → paste quoted local paths.
  - **Branch B (Plain text & rich-app text+image clipboards):** non-empty `text/plain` that does not match Branch A → passthrough to normal xterm.js text paste (never hijack text copies).
  - **Branch C (In-memory screenshot / Copy Image):** empty `text/plain` and `File` items present → serialize per terminal, validate and encode in renderer (reusing `sessionImages.ts` without canvas thumbnails), upload via main-only IPC, re-verify session/workspace/interactivity fence after await, and paste saved paths.
  - macOS `Ctrl+V` (`\x16`) passthrough in `terminalClipboard.ts` remains unchanged.

### 3. Electron main IPC, sidecar API, and cleanup contracts
- Preload exposes `attachLiveSessionImages(baseUrl, options)` → sender-guarded main IPC `attach-live-session-images` → revalidates canonical lowercase UUID `sessionId`, `workspacePath`, and bounded image entries → executes inside `runtime.runReady` with `expectedWorkspaceIdentity` and `expectedBackendUrl`.
- **Fast capability handshake:** `GET /session-image-context?scope=live` skips all harness CLI subprocess probes and returns `{ version: 1, liveAttach: bool }` immediately (default response also includes `liveAttach`). Older sidecars omitting `liveAttach` fail closed with an actionable restart/update error.
- **Sidecar route:** `POST /sessions/:id/images` (`DefaultBodyLimit::max(image_context::BODY_LIMIT)` = 28 MiB) unconditionally requires the main-only token (`authorize_plan_request`), canonical lowercase UUID `:id`, matching `expectedWorkspacePath`, and an active running session (`404` unknown, `409` workspace mismatch or non-running/historical session). Validates via `image_context::validate` and persists via `spawn_blocking` `ImageBundle::append`.
- **Locked bundle grammar & cleanup updates:** `MAX_SESSION_IMAGES = 64` and `MAX_SESSION_IMAGE_BYTES = 100 MiB` per session under `session-images/<id>/`. Accepted leaf names are `0..7.{png,jpg,webp}` and `live-<canonical-lowercase-uuid>.{png,jpg,webp}`. Unix (`0700`/`0600`, `O_NOFOLLOW`, `O_EXCL`, exclusive `.lock`, partial-batch rollback) and Windows x64 (fixed local NTFS, owner-only protected ACLs, handle-relative operations, partial-batch rollback) share the grammar. `storage/windows.rs` (`image_name`, `remove_bundle`) and `storage/sql_cleanup.rs` (`names_bounded`) expand to match; rollback is forward-only (disable live attach while retaining the expanded cleanup validators).
- **Copilot CLI note:** Pasting a path outside the workspace in a live Copilot session shows Copilot's interactive `Allow path access` prompt directly in the terminal where the user can decide; OrkWorks does not widen permissions or automate approvals.
