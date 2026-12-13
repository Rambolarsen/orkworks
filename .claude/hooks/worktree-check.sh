#!/usr/bin/env bash
# Runs at end of each Claude Code session.
# Reports the state of every worktree/branch in the repo (not just this
# session's own) so cleanup decisions aren't lost when multiple agents work
# in parallel across worktrees — see AGENTS.md "Parallel work".

command -v git >/dev/null 2>&1 || exit 0
git rev-parse --git-common-dir >/dev/null 2>&1 || exit 0

MAIN_BRANCH="main"
STALE_SECS=$((7 * 86400))
NOW=$(date +%s)

flags=()
local_only=false
current_only=false
for arg in "$@"; do
  case "$arg" in
    --local-only) local_only=true ;;
    # Stop-hook mode: itemize only this worktree and summarize the rest.
    --current) current_only=true ;;
  esac
done

report_stale_without_open_pr() {
  local path="$1" branch="$2" days="$3"
  local tip merged_heads pr_tip pr_number is_cross_repo status report

  tip=$(git rev-parse --verify "refs/heads/$branch" 2>/dev/null) || return
  if ! merged_heads=$(gh pr list --state merged --head "$branch" --base "$MAIN_BRANCH" --search "$tip" \
    --json headRefOid,number,isCrossRepository \
    --jq '.[] | [.headRefOid, .number, .isCrossRepository] | @tsv' 2>/dev/null); then
    flags+=("$branch ($path): ${days}d stale, merged PR status unknown")
    return
  fi
  [ "$(git rev-parse --verify "refs/heads/$branch" 2>/dev/null)" = "$tip" ] || return

  while IFS=$'\t' read -r pr_tip pr_number is_cross_repo; do
    [ "$pr_tip" = "$tip" ] && [ "$is_cross_repo" = false ] && [[ "$pr_number" =~ ^[1-9][0-9]*$ ]] || continue
    if ! status=$(git --no-optional-locks -C "$path" status --porcelain --untracked-files=normal 2>/dev/null); then
      report='cleanliness unknown — inspect owned worktree before cleanup'
    elif [ -n "$status" ]; then
      report='local changes present — review owned worktree before cleanup'
    else
      report='clean — confirm the owned task is finished before cleanup'
    fi
    flags+=("$branch ($path): exact tip merged in PR #$pr_number, $report")
    return
  done <<< "$merged_heads"

  flags+=("$branch ($path): ${days}d stale, no open PR — decide: rebase & progress, or close")
}

check_worktree() {
  local path="$1" branch="$2"
  [ -z "$branch" ] && return
  [ "$branch" = "$MAIN_BRANCH" ] && return
  git show-ref --verify --quiet "refs/heads/$branch" || return

  if git merge-base --is-ancestor "$branch" "$MAIN_BRANCH" 2>/dev/null; then
    # An ancestor tip alone does not establish that an owned task is finished.
    # Avoid refreshing another owner's index while checking for pending work.
    local status
    if ! status=$(git --no-optional-locks -C "$path" status --porcelain --untracked-files=normal 2>/dev/null); then
      flags+=("$branch ($path): cleanliness unknown — inspect owned worktree before cleanup")
      return
    fi
    [ -z "$status" ] || return
    flags+=("$branch ($path): clean, tip already contained in $MAIN_BRANCH — confirm the owned task is finished before cleanup")
    return
  fi

  local last_ts age pr_count
  last_ts=$(git log -1 --format=%ct "$branch" 2>/dev/null) || return
  age=$((NOW - last_ts))
  [ "$age" -gt "$STALE_SECS" ] || return

  local days=$((age / 86400))
  if [ "$local_only" = false ] && command -v gh >/dev/null 2>&1 &&
    pr_count=$(gh pr list --state open --head "$branch" --limit 1 --json number --jq length 2>/dev/null); then
    case "$pr_count" in
      1) return ;;
      0)
        report_stale_without_open_pr "$path" "$branch" "$days"
        return
        ;;
    esac
  fi
  flags+=("$branch ($path): ${days}d stale, open PR status unknown")
}

path="" branch=""
while IFS= read -r line; do
  case "$line" in
    "worktree "*) path="${line#worktree }" ;;
    "branch "*) branch="${line#branch refs/heads/}"; check_worktree "$path" "$branch" ;;
    "") path="" branch="" ;;
  esac
done < <(git worktree list --porcelain)

[ ${#flags[@]} -eq 0 ] && exit 0

others=0
if [ "$current_only" = true ]; then
  current_path=$(git rev-parse --show-toplevel 2>/dev/null) || current_path=""
  own=()
  for f in "${flags[@]}"; do
    case "$f" in
      *" ($current_path): "*) own+=("$f") ;;
      *) others=$((others + 1)) ;;
    esac
  done
  flags=("${own[@]+"${own[@]}"}")
fi

# Informational only — never "block". This scans repo-wide state that has
# nothing to do with what this particular session did, so unlike doc-check.sh
# it can't self-resolve by fixing your own diff. Blocking here would trap
# every unrelated session in a loop until someone else's branch gets cleaned
# up. Surface it once and let the session end; the report just repeats next
# time until the flagged branches are actually resolved.
if [ ${#flags[@]} -gt 0 ]; then
  if [ "$current_only" = true ]; then
    printf '\n[worktree-check] This worktree needs a decision:\n'
  else
    printf '\n[worktree-check] Repo-wide worktrees needing a decision (not necessarily yours — only act on branches you own):\n'
  fi
  for f in "${flags[@]}"; do
    printf '  • %s\n' "$f"
  done
  printf '\n'
fi
if [ "$others" -gt 0 ]; then
  printf '[worktree-check] %d other worktree(s) need a decision; run `bash .claude/hooks/worktree-check.sh` for the full list.\n' "$others"
fi
