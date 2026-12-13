#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
hook="$repo_root/.claude/hooks/worktree-check.sh"
fixture="$(mktemp -d)"
fixture="$(cd "$fixture" && pwd -P)"
trap 'rm -rf "$fixture"' EXIT
repo="$fixture/repo"
mkdir "$fixture/bin"

git init -q -b main "$repo"
printf 'baseline\n' > "$repo/tracked"
git -C "$repo" add tracked
git -C "$repo" -c user.name=Test -c user.email=test@example.invalid \
  -c core.hooksPath=/dev/null commit -qm baseline --allow-empty
git -C "$repo" worktree add -qb merged "$fixture/merged"
for dirty in unstaged staged untracked; do
  git -C "$repo" worktree add -qb "$dirty" "$fixture/$dirty checkout"
done
printf 'changed\n' >> "$fixture/unstaged checkout/tracked"
printf 'changed\n' >> "$fixture/staged checkout/tracked"
git -C "$fixture/staged checkout" add tracked
printf 'new\n' > "$fixture/untracked checkout/new-file"
git -C "$repo" worktree add -qb unavailable "$fixture/unavailable"
mv "$fixture/unavailable" "$fixture/moved"
git -C "$repo" worktree add -qb fresh "$fixture/fresh"
git -C "$fixture/fresh" -c user.name=Test -c user.email=test@example.invalid \
  -c core.hooksPath=/dev/null commit -qm fresh --allow-empty
git -C "$repo" worktree add -qb stale "$fixture/stale"
GIT_AUTHOR_DATE='2000-01-01T00:00:00Z' GIT_COMMITTER_DATE='2000-01-01T00:00:00Z' \
  git -C "$fixture/stale" -c user.name=Test -c user.email=test@example.invalid \
  -c core.hooksPath=/dev/null commit -qm stale --allow-empty

cat > "$fixture/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
state= head= base= search=
while [ "$#" -gt 0 ]; do
  case "$1" in
    --state) state="$2"; shift ;;
    --head) head="$2"; shift ;;
    --base) base="$2"; shift ;;
    --search) search="$2"; shift ;;
  esac
  shift
done
printf '%s %s\n' "$state" "$head" >> "$WORKTREE_TEST_LOOKUPS"
if [ "$state" = merged ]; then
  [ "$base" = main ] && [ "$search" = "$WORKTREE_TEST_STALE_TIP" ] || exit 2
fi
case "$state:$WORKTREE_TEST_PR" in
  open:open) printf '1\n' ;;
  open:denied) printf '0\n'; exit 1 ;;
  open:*) printf '0\n' ;;
  merged:absent) ;;
  merged:merged) printf '%s\t42\tfalse\n' "$WORKTREE_TEST_STALE_TIP" ;;
  merged:other-tip) printf '%s\t41\tfalse\n' "$WORKTREE_TEST_MAIN_TIP" ;;
  merged:fork) printf '%s\t43\ttrue\n' "$WORKTREE_TEST_STALE_TIP" ;;
  merged:merged-denied) printf '%s\t42\tfalse\n' "$WORKTREE_TEST_STALE_TIP"; exit 1 ;;
  *) exit 2 ;;
esac
GH
chmod +x "$fixture/bin/gh"
export PATH="$fixture/bin:$PATH"
export WORKTREE_TEST_LOOKUPS="$fixture/lookups"
export WORKTREE_TEST_STALE_TIP="$(git -C "$fixture/stale" rev-parse HEAD)"
export WORKTREE_TEST_MAIN_TIP="$(git -C "$repo" rev-parse HEAD)"
cd "$repo"

run_check() {
  : > "$WORKTREE_TEST_LOOKUPS"
  output="$(WORKTREE_TEST_PR="$1" bash "$hook" "${@:2}")"
}

assert_contains() {
  if [[ "$output" != *"$1"* ]]; then
    printf 'Expected %s in worktree report. Got:\n%s\n' "$1" "$output" >&2
    exit 1
  fi
}

assert_omits() {
  if [[ "$output" == *"$1"* ]]; then
    printf 'Unexpected %s in worktree report:\n%s\n' "$1" "$output" >&2
    exit 1
  fi
}

assert_lookups() {
  local actual
  actual="$(cat "$WORKTREE_TEST_LOOKUPS")"
  if [[ "$actual" != "$1" ]]; then
    printf 'Expected PR lookups for [%s], got [%s]\n' "$1" "$actual" >&2
    exit 1
  fi
}

assert_candidates() {
  assert_omits 'unstaged ('
  assert_omits '  • staged ('
  assert_omits 'untracked ('
  assert_contains "unavailable ($fixture/unavailable): cleanliness unknown"
  assert_contains 'clean, tip already contained in main'
  assert_contains 'confirm the owned task is finished before cleanup'
  assert_omits 'merged into main'
  assert_omits 'remove worktree + delete branch'
}

run_check merged
assert_contains 'exact tip merged in PR #42, clean'
assert_contains 'confirm the owned task is finished before cleanup'
assert_omits 'no open PR'
assert_lookups $'open stale\nmerged stale'

printf 'local edit\n' >> "$fixture/stale/tracked"
run_check merged
assert_contains 'exact tip merged in PR #42, local changes present'
assert_omits 'rebase & progress'

rm "$fixture/stale/tracked"
run_check merged
assert_contains 'exact tip merged in PR #42, local changes present'
assert_omits 'rebase & progress'
git -C "$fixture/stale" restore -- tracked

mv "$fixture/stale" "$fixture/stale moved"
run_check merged
assert_contains 'exact tip merged in PR #42, cleanliness unknown'
assert_omits 'rebase & progress'
mv "$fixture/stale moved" "$fixture/stale"

for unrelated in other-tip fork; do
  run_check "$unrelated"
  assert_omits 'exact tip merged'
  assert_contains 'stale, no open PR'
done

run_check merged-denied
assert_contains 'stale, merged PR status unknown'
assert_omits 'exact tip merged'
assert_omits 'rebase & progress'

run_check absent
assert_candidates
assert_lookups $'open stale\nmerged stale'
assert_contains 'stale, no open PR'
assert_omits 'fresh ('

run_check open
assert_lookups 'open stale'
assert_omits 'stale ('

run_check denied
assert_lookups 'open stale'
assert_contains 'stale, open PR status unknown'
assert_omits 'no open PR'

run_check absent --local-only
assert_lookups ''
assert_candidates
assert_contains 'stale, open PR status unknown'
assert_omits 'no open PR'
# --current: itemize only the invoking worktree, summarize the others.
run_check absent --current
assert_omits 'stale ('
assert_omits 'tip already contained'
assert_contains 'other worktree(s) need a decision'
assert_omits 'This worktree needs a decision'

(cd "$fixture/stale" && WORKTREE_TEST_PR=absent bash "$hook" --current) > "$fixture/current-out"
output="$(cat "$fixture/current-out")"
assert_contains 'This worktree needs a decision'
assert_contains "stale ($fixture/stale): "
assert_omits 'fresh ('
assert_contains 'other worktree(s) need a decision'

printf 'Worktree check fixtures passed.\n'
