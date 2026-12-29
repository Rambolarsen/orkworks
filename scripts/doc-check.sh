#!/usr/bin/env bash
# Checks whether repository documentation needs updating based on what changed.
# This is a repository hook source shared by Claude Code, CI, and generated
# adapters for other coding tools.
#
# Usage: doc-check.sh [<git-diff-range>]
#   No args: working tree + staged changes vs HEAD, plus committed branch diff
#            against origin/main (or main) when on a non-main branch.
#   With a range, e.g. "origin/main...HEAD": committed-history diff.

RANGE="${1:-}"
BRANCH_RANGE=""
if [ -n "$RANGE" ]; then
  if ! CHANGED=$(git diff --name-only "$RANGE" 2>/dev/null); then
    echo "[doc-check] warning: could not resolve diff range '$RANGE'; skipping drift check."
    exit 0
  fi
else
  BRANCH=$(git rev-parse --abbrev-ref HEAD 2>/dev/null || true)
  if [ -n "$BRANCH" ] && [ "$BRANCH" != "main" ] && [ "$BRANCH" != "HEAD" ]; then
    if git rev-parse --verify --quiet origin/main >/dev/null 2>&1; then
      BRANCH_RANGE="origin/main...HEAD"
    elif git rev-parse --verify --quiet main >/dev/null 2>&1; then
      BRANCH_RANGE="main...HEAD"
    fi
  fi
  CHANGED=$({
    if [ -n "$BRANCH_RANGE" ]; then
      git diff --name-only "$BRANCH_RANGE" 2>/dev/null || true
    fi
    git diff --name-only HEAD 2>/dev/null || true
    git diff --cached --name-only 2>/dev/null || true
  } | sed '/^$/d' | sort -u) || exit 0
fi
[ -z "$CHANGED" ] && exit 0

needs=()

# Public adoption guides: changing user-facing behavior warrants a prose review.
if echo "$CHANGED" | grep -qE '^apps/desktop/(src|electron)/|^crates/orkworksd/(src/|resources/harnesses-v2\.json)|^\.github/workflows/release\.yml|^apps/desktop/(package\.json|electron-builder\.yml)'; then
  echo "$CHANGED" | grep -qE '^docs/user/|^docs/home\.md|^docs/\.vitepress/theme/' || \
    needs+=("docs/user/ and docs/home.md  (user-facing behavior or release inputs changed; review claims and onboarding)")
fi

# docs/agents/architecture.md — new routes, Rust modules, IPC boundary, API client, or deps
count_added_rust_and_routes() {
  local target="$1"
  local added_rust added_routes
  added_rust=$(git diff --name-status "$target" 2>/dev/null | grep -cE '^A.*crates/orkworksd/src/' || true)
  added_routes=$(git diff "$target" -- crates/orkworksd/src/main.rs 2>/dev/null | grep -cE '^\+.*\.route\(' || true)
  NEW_RUST=$((NEW_RUST + added_rust))
  NEW_ROUTES=$((NEW_ROUTES + added_routes))
}

NEW_RUST=0
NEW_ROUTES=0
if [ -n "$RANGE" ]; then
  count_added_rust_and_routes "$RANGE"
else
  if [ -n "$BRANCH_RANGE" ]; then
    count_added_rust_and_routes "$BRANCH_RANGE"
  fi
  count_added_rust_and_routes HEAD
fi
if echo "$CHANGED" | grep -qE 'apps/desktop/src/api\.ts|apps/desktop/electron/(main|preload)|apps/desktop/package\.json|Cargo\.toml' \
    || [ "$NEW_RUST" -gt 0 ] || [ "$NEW_ROUTES" -gt 0 ]; then
  echo "$CHANGED" | grep -q 'docs/agents/architecture\.md' || \
    needs+=("docs/agents/architecture.md  (Rust modules, preload API, endpoints, or deps changed)")
fi

# Session record, projection and storage ownership.
if echo "$CHANGED" | grep -qE '^crates/orkworksd/src/(session_types|metadata|metadata/session_storage)\.rs$'; then
  echo "$CHANGED" | grep -Fxq 'docs/agents/domain-entities.md' || \
    needs+=("docs/agents/domain-entities.md  (review session type locations, persisted fields and storage authority)")
fi

# docs/agents/apm.md
if echo "$CHANGED" | grep -qE '(^|/)apm\.yml$|(^|/)opencode\.json$'; then
  echo "$CHANGED" | grep -q 'docs/agents/apm\.md' || \
    needs+=("docs/agents/apm.md  (APM config or OpenCode plugins changed)")
fi

# AGENTS.md
if echo "$CHANGED" | grep -qE '^skills/|(^|/)apm\.yml$|apps/desktop/package\.json|Cargo\.toml'; then
  echo "$CHANGED" | grep -q '^AGENTS\.md' || \
    needs+=("AGENTS.md  (skills, deps, or APM targets changed)")
fi

# README.md — new ADRs or spec changes only
if echo "$CHANGED" | grep -qE '^docs/adr/|^specs/'; then
  echo "$CHANGED" | grep -q '^README\.md' || \
    needs+=("README.md  (architecture, milestones, or ADRs changed)")
fi

[ ${#needs[@]} -eq 0 ] && exit 0

# Plain stdout (no "decision":"block") so this surfaces as a warning, not a
# Stop-hook block — doc drift is a nudge, not a gate.
printf '\n[doc-check] Consider updating before closing:\n'
for f in "${needs[@]}"; do
  printf '  • %s\n' "$f"
done
printf '\n'
