#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
doc_check="$repo_root/scripts/doc-check.sh"
fixture="$(mktemp -d "${TMPDIR:-/tmp}/orkworks-doc-check.XXXXXX")"
trap 'rm -rf "$fixture"' EXIT

git -C "$fixture" init -q -b main
git -C "$fixture" config user.name 'Test User'
git -C "$fixture" config user.email 'test@example.com'

mkdir -p "$fixture/apps/desktop/src" "$fixture/crates/orkworksd/src"
printf 'hello\n' >"$fixture/README.md"
git -C "$fixture" add README.md
git -C "$fixture" commit -q -m 'initial'

# 1. Clean main exits silently.
out="$(cd "$fixture" && bash "$doc_check")"
test -z "$out"

# 2. Uncommitted change on main triggers warning.
printf 'export const x = 1;\n' >"$fixture/apps/desktop/src/demo.ts"
git -C "$fixture" add apps/desktop/src/demo.ts
out="$(cd "$fixture" && bash "$doc_check")"
grep -Fq 'docs/user/ and docs/home.md' <<<"$out"
git -C "$fixture" reset -q --hard HEAD

# 3. Committed change on a feature branch (clean working tree) is still detected with no args.
git -C "$fixture" checkout -q -b feature/test-branch
printf 'pub fn demo() {}\n' >"$fixture/crates/orkworksd/src/new_mod.rs"
git -C "$fixture" add crates/orkworksd/src/new_mod.rs
git -C "$fixture" commit -q -m 'add rust module'

out="$(cd "$fixture" && bash "$doc_check")"
grep -Fq 'docs/user/ and docs/home.md' <<<"$out"
grep -Fq 'docs/agents/architecture.md' <<<"$out"

# 4. Explicit diff range still works identically.
out_range="$(cd "$fixture" && bash "$doc_check" "main...HEAD")"
grep -Fq 'docs/user/ and docs/home.md' <<<"$out_range"
grep -Fq 'docs/agents/architecture.md' <<<"$out_range"

# 5. Updating the expected docs on the branch suppresses the corresponding warning.
mkdir -p "$fixture/docs/user" "$fixture/docs/agents"
printf '# Guide\n' >"$fixture/docs/user/guide.md"
printf '# Architecture\n' >"$fixture/docs/agents/architecture.md"
git -C "$fixture" add docs/user/guide.md docs/agents/architecture.md
git -C "$fixture" commit -q -m 'update docs'

out_clean="$(cd "$fixture" && bash "$doc_check")"
test -z "$out_clean"

# 6. An unrelated Rust module needs no session model review.
guide=docs/agents/domain-entities.md
[[ "$out_range" != *"$guide"* ]]

# 7. Each source independently warrants the advisory, including in a committed diff.
mkdir -p "$fixture/crates/orkworksd/src/metadata"
for source in session_types.rs metadata.rs metadata/session_storage.rs; do
  file="crates/orkworksd/src/$source"
  printf 'pub struct Example;\n' >"$fixture/$file"
  git -C "$fixture" add "$file"
  git -C "$fixture" commit -q -m "change $source"
  out="$(cd "$fixture" && bash "$doc_check" HEAD^..HEAD)"
  grep -Fq "$guide" <<<"$out"
done

# 8. The branch still needs a review until the guide update is staged.
out="$(cd "$fixture" && bash "$doc_check")"
grep -Fq "$guide" <<<"$out"
printf '# Session State Model\n' >"$fixture/$guide"
git -C "$fixture" add "$guide"
out="$(cd "$fixture" && bash "$doc_check")"
test -z "$out"

echo 'doc-check tests passed'
