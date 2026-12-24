#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "usage: $0 PR_REFERENCE" >&2
  exit 2
fi

pr_ref="$1"
gh_pr_ref="${pr_ref#\#}"
if [[ "$gh_pr_ref" =~ ^[0-9]+$ ]]; then
  pr_label="#$gh_pr_ref"
else
  pr_label="$gh_pr_ref"
fi

repo_root="$(git rev-parse --show-toplevel)"
public_helper="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/finish_pr_public.py"
public=false
if command -v gh >/dev/null && current_repo="$(gh repo view --json nameWithOwner --jq .nameWithOwner 2>/dev/null)"; then
  pr_fields="$(gh pr view "$gh_pr_ref" \
  --json number,state,baseRefName,headRefName,headRefOid,headRepository,isCrossRepository \
  --jq '[.number, .state, .baseRefName, .headRefName, .headRefOid, .headRepository.nameWithOwner,
    (.isCrossRepository | if type == "boolean" then tostring else "" end)][] | . // ""')"
else
  public=true
  # Git for Windows can expose a Store alias for python3 ahead of Python.
  python_cmd=python3
  if [[ "${OS:-}" == Windows_NT || "$OSTYPE" == msys* || "$OSTYPE" == cygwin* ]] &&
     python -I -c 'import sys; sys.exit(sys.version_info.major != 3)' 2>/dev/null; then
    python_cmd=python
  fi
  current_repo=Rambolarsen/orkworks
  origin="$(git remote get-url origin)"
  pr_fields="$("$python_cmd" -I "$public_helper" view "$origin" "$gh_pr_ref")"
fi
if ! {
  IFS= read -r pr_number && IFS= read -r state && IFS= read -r base_branch &&
  IFS= read -r head_branch && IFS= read -r head_ref_oid && IFS= read -r head_repo &&
  IFS= read -r is_cross_repository && ! IFS= read -r extra
} <<<"$pr_fields" || ! [[ "$pr_number" =~ ^[1-9][0-9]*$ && "$is_cross_repository" =~ ^(true|false)$ ]]; then
  echo "finish-pr: could not verify PR $pr_label metadata; nothing changed" >&2
  exit 1
fi

if [ "$state" != 'MERGED' ]; then
  echo "finish-pr: PR $pr_label is not merged (state: ${state:-unknown}); nothing changed" >&2
  exit 1
fi
if [ "$base_branch" != 'main' ]; then
  echo "finish-pr: PR $pr_label targets ${base_branch:-an unknown branch}, not main; nothing changed" >&2
  exit 1
fi
if [ "$is_cross_repository" = 'true' ]; then
  echo "finish-pr: PR $pr_label is cross-repository; nothing changed" >&2
  exit 1
fi
if [ -z "$head_repo" ] || [ "$head_repo" != "$current_repo" ]; then
  echo "finish-pr: PR $pr_label is owned by ${head_repo:-an unknown repository}, not $current_repo; nothing changed" >&2
  exit 1
fi
if [ -z "$head_branch" ] || [ "$head_branch" = 'main' ] || ! git check-ref-format --branch "$head_branch" >/dev/null 2>&1; then
  echo "finish-pr: PR $pr_label has an invalid or protected head branch; nothing changed" >&2
  exit 1
fi
if [ -z "$head_ref_oid" ]; then
  echo "finish-pr: PR $pr_label is missing the head commit OID; nothing changed" >&2
  exit 1
fi

current_branch="$(git -C "$repo_root" branch --show-current)"
if [ "$current_branch" = "$head_branch" ]; then
  echo "finish-pr: PR $pr_label is checked out in the current worktree; switch away before cleanup" >&2
  exit 1
fi

local_branch_exists=false
if git -C "$repo_root" show-ref --verify --quiet "refs/heads/$head_branch"; then
  local_branch_exists=true
  local_head_oid="$(git -C "$repo_root" rev-parse "refs/heads/$head_branch")"
  if [ "$local_head_oid" != "$head_ref_oid" ]; then
    echo "finish-pr: local branch $head_branch no longer matches PR $pr_label; nothing changed" >&2
    exit 1
  fi
fi

matching_count=0
matching_path=''
worktree_path=''
worktree_branch=''
record_worktree() {
  if [ "$worktree_branch" = "$head_branch" ]; then
    matching_count=$((matching_count + 1))
    matching_path="$worktree_path"
  fi
  worktree_path=''
  worktree_branch=''
}

while IFS= read -r line || [ -n "$line" ]; do
  case "$line" in
    'worktree '*) worktree_path="${line#worktree }" ;;
    'branch refs/heads/'*) worktree_branch="${line#branch refs/heads/}" ;;
    '') record_worktree ;;
  esac
done < <(git -C "$repo_root" worktree list --porcelain)
record_worktree

if [ "$matching_count" -gt 1 ]; then
  echo "finish-pr: PR $pr_label has multiple local worktrees for branch $head_branch; clean up explicitly" >&2
  exit 1
fi

if [ "$matching_count" -eq 1 ]; then
  dirty="$(git -C "$matching_path" status --porcelain --untracked-files=all)"
  if [ -n "$dirty" ]; then
    echo "finish-pr: worktree $matching_path has uncommitted changes; nothing changed" >&2
    exit 1
  fi
fi

open_pr_limit=100
if [ "$public" = true ]; then
  open_pr_report="$("$python_cmd" -I "$public_helper" open "$head_branch")"
elif ! open_pr_report="$(gh pr list --repo "$current_repo" --state open --head "$head_branch" \
  --limit "$open_pr_limit" --json number,isCrossRepository --jq '
  if type != "array" or length >= '"$open_pr_limit"' or
     any(.[]; (.number | type) != "number" or (.isCrossRepository | type) != "boolean")
  then error("invalid or incomplete open PR results")
  else ["verified", (.[] | select(.isCrossRepository == false) | .number)][]
  end')" ||
   [[ "${open_pr_report%%$'\n'*}" != verified ]]; then
  echo "finish-pr: could not verify open PRs for branch $head_branch; nothing changed" >&2
  exit 1
fi
while IFS= read -r open_pr_number; do
  [ -n "$open_pr_number" ] || continue
  if [ "$open_pr_number" != "$pr_number" ]; then
    echo "finish-pr: branch $head_branch is still used by open PR #$open_pr_number; nothing changed" >&2
    exit 1
  fi
done <<<"${open_pr_report#verified}"

if [ "$matching_count" -eq 1 ]; then
  # Git for Windows needs invocation-local long-path handling for ignored
  # dependency trees. The guarded removal scope and persistent config stay intact.
  git -C "$repo_root" -c core.longpaths=true worktree remove "$matching_path"
fi

# worktree remove unregisters its target; preserve other owners' registrations.
branch_removed=false
if [ "$local_branch_exists" = true ]; then
  if ! git -C "$repo_root" update-ref -d "refs/heads/$head_branch" "$head_ref_oid"; then
    echo "finish-pr: local branch $head_branch changed during cleanup; nothing changed" >&2
    exit 1
  fi
  # Unlike `git branch -D`, `update-ref -d` preserves `[branch "<name>"]`
  # config sections; prune the matching section so `.git/config` does not bloat.
  git -C "$repo_root" config --local --remove-section "branch.$head_branch" 2>/dev/null || true
  branch_removed=true
elif git -C "$repo_root" show-ref --verify --quiet "refs/heads/$head_branch"; then
  echo "finish-pr: local branch $head_branch appeared during cleanup; nothing changed" >&2
  exit 1
fi

message="PR $pr_label is merged into main"
if [ "$branch_removed" = true ]; then
  message+="; cleaned branch $head_branch"
fi
if [ "$matching_count" -eq 1 ]; then
  message+=" and worktree $matching_path"
fi
echo "$message"
