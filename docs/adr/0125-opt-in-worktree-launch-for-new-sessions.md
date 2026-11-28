---
type: Architecture Decision
title: Opt-in managed worktree launch for new agent sessions
description: Amend ADR 0008 to allow opt-in launch-time Git worktree provisioning under ~/.orkworks/worktrees/, Git-safe hook reconciliation, agent handoff, and fail-closed clean-only cleanup on Archive/Delete.
tags: [orkworks, architecture, git, worktrees, sessions]
---

# Opt-in managed worktree launch for new agent sessions

- Status: accepted
- Deciders: user
- Date: 2026-11-28

## Context

[ADR 0008](0008-git-context-detection-not-control.md) established Git context
detection first and deferred worktree creation and cleanup out of the initial
MVP while noting that worktree management could be added later as an opt-in
convenience. Today OrkWorks warns when multiple active sessions share a dirty
checkout and tracks agent-created worktrees through
[ADR 0094](0094-explicit-session-worktree-binding.md), which relies on
repository skills such as `skills/starting-work/SKILL.md`.

Users running parallel coding sessions want one-click worktree isolation at
launch even for quick tasks, repositories without worktree skills, or coding
tools that begin editing before running a skill. [Issue #2306](https://github.com/Rambolarsen/orkworks/issues/2306)
tracks the owner-approved
[opt-in worktree launch design](../superpowers/specs/2026-11-28-new-session-worktree-design.md)
(PR #2266), building directly on the `OrganizationStore` v2 foundation from
[ADR 0124](0124-staged-session-retention-and-favorites.md).

## Decision

Amend [ADR 0008](0008-git-context-detection-not-control.md) with a narrow,
explicit opt-in launch-time managed-worktree convenience for ordinary
user-created sessions:

1. **Managed storage strictly under `~/.orkworks/worktrees/<workspace-hash>/<worktree-id>/`.**
   - Every creation, validation, and removal step canonicalizes paths and
     enforces strict containment under
     `~/.orkworks/worktrees/<workspace-hash>/` with zero symlink traversal
     outside that root.
   - Branch listing (`GET /workspace/git/branches`) and creation are strictly
     local (zero `git fetch`, zero mutation of the primary checkout).
   - Auto-generated branch names use `orkworks/<slug>-<short-id>` (or
     `orkworks/<short-id>` when prompt is blank), validated against Git
     ref-format rules with collision retry.

2. **Electron-main desktop authorization and async rollback.**
   - Managed-worktree creation (`worktreeMode: "new"`, `baseRef`,
     `expectedWorkspacePath`) and explicit **Remove worktree** retries require
     Electron-main desktop authorization (`x-orkworks-open-plan-token` via
     preload/IPC with `runtime.runReady` generation checks).
   - Git validation, provisioning, hook reconciliation, and `OrganizationStore` v2
     `managedWorktree` persistence run synchronously before `POST /sessions`
     returns `creating`, keeping the composer draft intact on Git errors.
   - Background PTY spawn failures (`publish_startup_failure`) trigger
     clean-only rollback of the unused worktree and unused branch ref (only if
     still at `baseOid`).

3. **Git-safe workspace hook reconciliation with non-fatal degradation.**
   - For the launched harness, reconcile workspace hooks into `<managed-path>`
     only when that integration is already enabled and owned in the parent
     workspace.
   - Preserve `require_local_or_ignored_untracked` and never edit tracked shared
     hook files (`.codex/hooks.json`, `.agents/hooks.json`). Reuse an
     already-present tracked OrkWorks entry without writing; install into an
     ignored untracked target normally; degrade gracefully to Peon/PTY fallback
     with a concise `hookNote` when a base branch is incompatible.
   - Record every untracked/ignored file written by OrkWorks in
     `managedWorktree.managedHookFiles` with its relative path and SHA-256
     digest, and evaluate prompt-hook readiness against `<managed-path>`.

4. **Cooperative agent handoff and pinned `worktreeBinding`.**
   - Strip `ORKWORKS_MANAGED_WORKTREE` and `ORKWORKS_MANAGED_WORKTREE_ROOT`
     case-insensitively on all PTY launches, and export both only for active
     managed-worktree launches and exact resumes.
   - Suppress `worktree-instructions` injection and reject `PATCH
     /sessions/:id/metadata` mutations to `worktreeBinding` while a session's
     `managedWorktree` is non-removed.
   - Update `skills/starting-work/SKILL.md` so agents detect
     `ORKWORKS_MANAGED_WORKTREE=1`, skip double-worktree creation and close-out
     self-removal, and keep repo-specific setup.

5. **Fail-closed clean-only cleanup on Archive and Delete.**
   - Cleanup requires `(sessionId, createdAt)` ownership, closed runtime, strict
     containment under `~/.orkworks/worktrees/<workspace-hash>/`, zero other
     live sessions referencing the path, explicit on-disk SHA-256 verification
     of `managedHookFiles`, and `git status --porcelain=v1 --untracked-files=all
     --ignored=traditional` cleanliness (treating tracked, untracked, and
     ignored files such as `.env` as dirty except exact-matching
     `managedHookFiles` and a narrow disposable cache directory allowlist).
   - Never run `git worktree remove --force` and never delete Git branches
     during Archive/Delete cleanup.
   - On Archive (manual or staged auto-archive): clean worktrees are removed
     (`cleanupStatus = "removed"`), dirty worktrees stay intact
     (`retained_dirty`), and OS/Git errors record `removal_failed`; both
     non-removed dirty/failed states are visibly flagged and protected from
     Stage 2 auto-deletion and `workspace_gc`.
   - On Manual Delete: clean worktrees are removed before deleting the session;
     dirty/failed worktrees remain untouched on disk while the session is
     deleted and the action returns `{ preservedWorktreePath, reason }` for a
     visible post-delete notice.
   - After removal (`cleanupStatus = "removed"`), session metadata and terminal
     replay remain readable, while **Resume**, **Changes**, and **Review** fail
     closed with a clear removed-worktree message naming the preserved Git
     branch rather than falling back to the primary checkout.

## Consequences

- Parallel sessions gain one-click opt-in worktree isolation without touching
  the primary checkout or colliding with sibling worktrees (`../<repo>-*`).
- Uncommitted edits, ignored local secrets (`.env`), and Git branches/commits
  are never silently discarded.
- Ordinary non-worktree launches, agent-created sibling worktrees, and the
  separately gated `#610` / [ADR 0077](0077-taskmaster-orchestrated-child-sessions.md)
  orchestration contract remain unchanged.
