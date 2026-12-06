---
type: Implementation Plan
title: Live terminal image attachments and file drop implementation
description: Delivery plan, boundaries, checks, and risk review for #3098 (live terminal file drop and private session-owned clipboard image paste).
tags: [orkworks, sessions, images, terminal, plan]
status: stable
workflow_status: accepted
---

# Live terminal image attachments and file drop — Implementation Plan

- **Issue:** [#3098](https://github.com/Rambolarsen/orkworks/issues/3098)
- **Approved design:** [2026-12-06-live-terminal-image-attachments-design.md](../specs/2026-12-06-live-terminal-image-attachments-design.md) (approved by owner on 2026-12-06)
- **Related:** [New-session image context](../../../specs/session-image-context.md), [ADR 0089](../../adr/0089-new-session-image-context.md)

## Outcome and pass condition

In any interactive live OrkWorks terminal session (across all harnesses and generic shell), dragging local files onto the terminal pastes their safely quoted local paths without pressing Enter, and pasting clipboard images (`Cmd+V`, `Ctrl+Shift+V`, Edit → Paste, right-click Paste) saves them privately under `session-images/<session-id>/` and pastes the saved paths without pressing Enter—while preserving normal text paste, rich-app text+image paste, and macOS `Ctrl+V` passthrough, and ensuring Forget/retention cleans up all saved files.

## Deliverables

1. **Sidecar private storage append and cleanup contracts (`crates/orkworksd/src/image_context.rs`, `storage.rs`, `storage/windows.rs`, `storage/sql_cleanup.rs`):**
   - Lock `MAX_SESSION_IMAGES = 64`, `MAX_SESSION_IMAGE_BYTES = 100 MiB`, and shared `is_valid_bundle_image_name` (`0..7.{png,jpg,webp}` and `live-<canonical-lowercase-uuid>.{png,jpg,webp}`).
   - Implement `ImageBundle::append` on Unix (`0700`/`0600`, exclusive `.lock`, stage+rename when absent, verify `owner.json` + caps + partial-batch rollback when present) and Windows x64 (fixed local NTFS, `PrivateAcl`, handle-relative ops, partial-batch rollback).
   - Update `storage/windows.rs` (`image_name`, `remove_bundle`) and `storage/sql_cleanup.rs` (`names_bounded`) for the expanded grammar and 64-image bound.
   - *Checks:* Rust unit tests for grammar, Unix create/append/cap/tamper/Forget cleanup, and SQL cleanup of >8 live-attached images.
2. **Sidecar HTTP endpoint and zero-probe live capability check (`image_context.rs`, `http/session_handlers.rs`, `main.rs`):**
   - Extend `GET /session-image-context` with additive `liveAttach` and a zero-probe `?scope=live` fast path.
   - Add main-only authenticated `POST /sessions/:id/images` (`DefaultBodyLimit::max(image_context::BODY_LIMIT)`), verifying canonical UUID, workspace path match, live running session, `image_context::validate`, and `spawn_blocking` `ImageBundle::append`.
   - *Checks:* HTTP unit tests covering auth, invalid UUID, empty payload, workspace mismatch, unknown/ended session, corrupt image, multi-image ordered append, and `?scope=live` probe skip.
3. **Electron preload bridge and main IPC (`apps/desktop/electron/preload.ts`, `sessionImages.ts`, `main.ts`):**
   - Expose `webUtils.getPathForFile` and `attachLiveSessionImages` in preload.
   - Share bounded image validation between `normalizeImageCreation` and `normalizeLiveImageAttachment`; add `submitLiveSessionImages` (`GET /session-image-context?scope=live` then `POST /sessions/:id/images` with main-only token and response shape validation) and sender-guarded `runtime.runReady` IPC in `main.ts`.
   - *Checks:* `apps/desktop/tests/liveSessionImagesIpc.test.ts` and `tsc -p tsconfig.node.json --noEmit`.
4. **Renderer terminal drop and paste UI (`apps/desktop/src/terminalDropAndPaste.ts`, `sessionImages.ts`, `orkworksWindow.d.ts`, `ApplicationShell.tsx`, `TerminalPanel.tsx`, `CenterPanel.tsx`, `App.css`):**
   - Pure helper module for POSIX/Windows quoting, control-char rejection, clipboard classification (Branches A/B/C), atomic drop classification, and thumbnail-free image encoding.
   - Wire `workspaceIdentity`, drag highlight (`data-terminal-drop-active`), `onDrop`, `onPasteCapture`, per-terminal in-flight serialization, post-await session/workspace/interactivity fencing, and non-focus-stealing `role="status"` inline notice.
   - *Checks:* `apps/desktop/tests/terminalDropAndPaste.test.ts`, `tsc --noEmit`, full desktop test suite.
5. **Specs, ADR 0089 amendment, and verification:**
   - Update `specs/session-image-context.md`, amend `docs/adr/0089-new-session-image-context.md`, register design/plan in `docs/superpowers/{specs,plans}/index.md`.
   - Run `bash scripts/verify-repo.sh`, live macOS arm64 check, `/code-review low`, `bash scripts/doc-check.sh`, and `bash .claude/hooks/worktree-check.sh`.

## Plan review (`reviewing-plans`)

| Dimension | Rating | Evidence |
| --- | --- | --- |
| Dependencies | 3 (Moderate) | Internal coordination across `crates/orkworksd`, `apps/desktop/electron`, and `apps/desktop/src`; no new dependencies. |
| Blast radius | 2 (Low–Moderate) | Additive endpoint and opt-in terminal drop/paste branches; text paste, macOS `Ctrl+V`, and new-session composer unchanged. |
| State changes | 3 (Moderate) | Additive `live-<uuid>.<ext>` files inside existing `session-images/<id>/`; no metadata migration; `windows.rs` and `sql_cleanup.rs` widened to 64 images. |
| Reversibility | 3 (Moderate) | Forward-only cleanup rollback: disabling live attach retains expanded cleanup code so existing live bundles clean up normally. |
| Uncertainty | 2 (Low–Moderate) | All affected storage, cleanup, IPC, and terminal surfaces directly verified in source. |
| **Total** | **13 / 25** | All dimensions grounded in repository evidence; no unknowns. |

- **Disposition:** **Ready** — owner approved the design on 2026-12-06; tracked under [#3098](https://github.com/Rambolarsen/orkworks/issues/3098).
