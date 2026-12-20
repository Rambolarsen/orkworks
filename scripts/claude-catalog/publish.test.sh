#!/usr/bin/env bash
set -euo pipefail
script=$(cd "$(dirname "$0")" && pwd)/publish.sh
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
git init -q --bare "$tmp/remote"
git init -q "$tmp/client"
cd "$tmp/client"
git remote add origin "$tmp/remote"
export RUNNER_TEMP="$tmp/first"
mkdir "$RUNNER_TEMP"
if bash "$script" read; then exit 1; fi
BOOTSTRAP=true bash "$script" read
test "$(cat "$RUNNER_TEMP/source")" = -
echo first > "$RUNNER_TEMP/new.json"
bash "$script" publish
for job in second competing; do
  export RUNNER_TEMP="$tmp/$job"
  mkdir "$RUNNER_TEMP"
  bash "$script" read
  test "$(cat "$RUNNER_TEMP/previous.json")" = first
  echo "$job" > "$RUNNER_TEMP/new.json"
done
RUNNER_TEMP="$tmp/second" bash "$script" publish
if bash "$script" publish; then exit 1; fi
test "$(git --git-dir="$tmp/remote" show claude-release-list:catalog.json)" = second
test "$(git --git-dir="$tmp/remote" ls-tree --name-only claude-release-list)" = catalog.json
test "$(git --git-dir="$tmp/remote" for-each-ref --format='%(refname)')" = refs/heads/claude-release-list
echo 'Publication isolation and race checks passed'
