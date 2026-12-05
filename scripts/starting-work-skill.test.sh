#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
skill="$repo_root/skills/starting-work/SKILL.md"
root_instructions="$repo_root/AGENTS.md"
babysitting="$repo_root/skills/babysitting-pull-requests/SKILL.md"

grep -Fq 'launch another coding harness from an active session' "$skill"
grep -Fq 'terminal state (merged or closed)' "$skill"
grep -Fq 'ScheduleWakeup' "$skill"
grep -Fq '2-hour wall-clock budget' "$skill"
grep -Fq 'same-session continuation requires explicit finite user' "$skill"
grep -Fq 'On each newly authorized task, repeat the issue/scope checks and checkout' "$skill"
grep -Fq 'Parallel independent tasks require separate sessions and isolated worktrees' "$skill"
grep -Fq 'One session owns at most one active logical task' "$root_instructions"
grep -Fq 'authorize another task in the same session' "$root_instructions"
grep -Fq 'automatically recommend one concrete next task' "$babysitting"
grep -Fq 'not an instruction to start it' "$babysitting"

echo 'Starting-work sequential-task and nested-session guards passed'
