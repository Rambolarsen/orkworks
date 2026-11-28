---
type: "Architecture Decision"
title: "Git context detection first, not workflow control"
description: "Architecture decision record: Git context detection first, not workflow control."
tags: ["orkworks", "architecture"]
---

# Git context detection first, not workflow control

- Status: accepted
- Deciders: OrkWorks team
- Date: 2026-06-15

## Context

Many AI coding tasks involve Git repositories, branches, and worktrees. OrkWorks could try to manage all of these, but that would place it in the critical path of the user's development workflow. A lighter approach is to detect and display Git context, and use it to inform recommendations.

## Decision

OrkWorks will detect Git context per session (repo root, branch, dirty/clean state, changed file count, worktree status) and display it in the UI. It will warn when multiple active sessions share the same dirty working directory and recommend worktree isolation where appropriate. It will not create, delete, merge, rebase, reset, or clean up worktrees in the MVP.

## Consequences

- Users get situational awareness without ceding workflow control
- Recommendations are informed by real repo state
- Warning about dirty shared workspaces prevents common agent-collision bugs
- Detecting Git context is read-only and safe to run automatically
- Worktree management can be added later as an opt-in convenience

## Scoped amendment — 2026-11-28

[ADR 0125](0125-opt-in-worktree-launch-for-new-sessions.md) amends this decision
for ordinary user-created sessions by adding an explicit, non-sticky opt-in
**New worktree** launch convenience confined under
`~/.orkworks/worktrees/<workspace-hash>/<worktree-id>/`, with local-only base
branch selection, Git-safe hook reconciliation, and fail-closed clean-only
worktree removal on Archive/Delete (never `--force`, never deleting branches,
and never mutating the primary checkout). All other Git workflow operations
(fetch, commit, merge, rebase, reset, stash, push, and branch switching in the
primary checkout) remain out of scope.
