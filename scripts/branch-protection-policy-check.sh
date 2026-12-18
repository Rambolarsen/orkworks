#!/usr/bin/env bash
set -euo pipefail

repo_root="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
policy_file="$repo_root/AGENTS.md"
workflow_file="$repo_root/docs/agents/development-workflow.md"

require_policy_text() {
  local file="$1"
  local text="$2"
  if ! grep -Fq "$text" "$file"; then
    printf 'missing branch-protection guidance in %s: %s\n' "$file" "$text" >&2
    exit 1
  fi
}

require_policy_text "$policy_file" 'GitHub rejects approval from the PR author'
require_policy_text "$policy_file" 'gh pr review --approve'
require_policy_text "$policy_file" 'python3 scripts/maintainer-override-preflight.py "$repo" "$pr"'
require_policy_text "$policy_file" 'gh pr merge <PR_NUMBER> --squash --admin --match-head-commit <HEAD_SHA>'
require_policy_text "$policy_file" 'wait for every required status check to pass'
require_policy_text "$policy_file" 'scripts/branch-protection-policy-check.sh'

require_policy_text "$workflow_file" 'python3 scripts/maintainer-override-preflight.py "$repo" "$pr"'
require_policy_text "$workflow_file" 'gh pr merge <PR_NUMBER> --squash --admin --match-head-commit <HEAD_SHA>'
require_policy_text "$workflow_file" 'pr.headSha'
require_policy_text "$workflow_file" 'scripts/branch-protection-policy-check.sh'

printf 'branch-protection policy guidance is present\n'
