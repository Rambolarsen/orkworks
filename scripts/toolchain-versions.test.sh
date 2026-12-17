#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
script_path="$repo_root/scripts/toolchain-versions.sh"

tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/orkworks-toolchain-versions-test.XXXXXX")"
trap 'rm -rf "$tmp_dir"' EXIT

assert_eq() {
  local expected="$1"
  local actual="$2"
  local label="$3"
  if [ "$expected" != "$actual" ]; then
    printf 'FAIL (%s):\nexpected:\n%s\nactual:\n%s\n' "$label" "$expected" "$actual" >&2
    exit 1
  fi
}

# 1. All four tools present on PATH
all_bin="$tmp_dir/all-bin"
mkdir -p "$all_bin"
cat <<'EOF' > "$all_bin/node"
#!/bin/sh
printf 'v22.14.0\n'
EOF
cat <<'EOF' > "$all_bin/pnpm"
#!/bin/sh
printf '12.18.0\n'
EOF
cat <<'EOF' > "$all_bin/rustc"
#!/bin/sh
printf 'rustc 1.86.0 (abc1234 2026-01-01)\n'
EOF
cat <<'EOF' > "$all_bin/cargo"
#!/bin/sh
printf 'cargo 1.86.0 (def5678 2026-01-01)\n'
EOF
chmod +x "$all_bin/node" "$all_bin/pnpm" "$all_bin/rustc" "$all_bin/cargo"

actual_all="$(PATH="$all_bin:/usr/bin:/bin" bash "$script_path")"
expected_all="$(printf 'node: v22.14.0\npnpm: 12.18.0\nrustc: rustc 1.86.0 (abc1234 2026-01-01)\ncargo: cargo 1.86.0 (def5678 2026-01-01)')"
assert_eq "$expected_all" "$actual_all" "all tools present"

# 2. Missing tools and failing tool exit cleanly with unavailable
partial_bin="$tmp_dir/partial-bin"
mkdir -p "$partial_bin"
cat <<'EOF' > "$partial_bin/node"
#!/bin/sh
printf 'v22.14.0\n'
EOF
cat <<'EOF' > "$partial_bin/pnpm"
#!/bin/sh
exit 1
EOF
chmod +x "$partial_bin/node" "$partial_bin/pnpm"

actual_partial="$(PATH="$partial_bin" /bin/bash "$script_path")"
expected_partial="$(printf 'node: v22.14.0\npnpm: unavailable\nrustc: unavailable\ncargo: unavailable')"
assert_eq "$expected_partial" "$actual_partial" "missing and failing tools"

# 2b. --check-node succeeds when resolved Node matches the fixture's .nvmrc
fixture_repo="$tmp_dir/fixture-repo"
mkdir -p "$fixture_repo/scripts"
cp "$script_path" "$fixture_repo/scripts/toolchain-versions.sh"
printf '22\n' > "$fixture_repo/.nvmrc"

actual_check_ok="$(PATH="$all_bin:/usr/bin:/bin" bash "$fixture_repo/scripts/toolchain-versions.sh" --check-node)"
assert_eq "$expected_all" "$actual_check_ok" "--check-node matching major"

# 2c. Changing only .nvmrc in the fixture fails with both declared and resolved Node versions reported
printf '24\n' > "$fixture_repo/.nvmrc"
mismatch_stdout="$tmp_dir/mismatch.out"
mismatch_stderr="$tmp_dir/mismatch.err"
if PATH="$all_bin:/usr/bin:/bin" bash "$fixture_repo/scripts/toolchain-versions.sh" --check-node >"$mismatch_stdout" 2>"$mismatch_stderr"; then
  printf 'FAIL (--check-node mismatch): expected non-zero exit\n' >&2
  exit 1
fi
assert_eq "$expected_all" "$(cat "$mismatch_stdout")" "--check-node mismatch still prints resolved versions"
mismatch_err_text="$(cat "$mismatch_stderr")"
case "$mismatch_err_text" in
  *"24"*"v22.14.0"*|*"v22.14.0"*"24"*) ;;
  *)
    printf 'FAIL (--check-node mismatch): expected stderr to report both 24 and v22.14.0, got:\n%s\n' "$mismatch_err_text" >&2
    exit 1
    ;;
esac

# 2d. --check-node handles minor/patch pins and rejects missing node or invalid .nvmrc
printf '22.14\n' > "$fixture_repo/.nvmrc"
PATH="$all_bin:/usr/bin:/bin" bash "$fixture_repo/scripts/toolchain-versions.sh" --check-node >/dev/null

printf '22.15\n' > "$fixture_repo/.nvmrc"
if PATH="$all_bin:/usr/bin:/bin" bash "$fixture_repo/scripts/toolchain-versions.sh" --check-node >/dev/null 2>"$tmp_dir/minor.err"; then
  printf 'FAIL (--check-node minor mismatch): expected non-zero exit\n' >&2
  exit 1
fi
case "$(cat "$tmp_dir/minor.err")" in
  *"22.15"*"v22.14.0"*|*"v22.14.0"*"22.15"*) ;;
  *)
    printf 'FAIL (--check-node minor mismatch): expected both 22.15 and v22.14.0, got:\n%s\n' "$(cat "$tmp_dir/minor.err")" >&2
    exit 1
    ;;
esac

printf '22\n' > "$fixture_repo/.nvmrc"
empty_bin="$tmp_dir/empty-bin"
mkdir -p "$empty_bin"
if PATH="$empty_bin" /bin/bash "$fixture_repo/scripts/toolchain-versions.sh" --check-node >/dev/null 2>"$tmp_dir/missing-node.err"; then
  printf 'FAIL (--check-node missing node): expected non-zero exit\n' >&2
  exit 1
fi
case "$(cat "$tmp_dir/missing-node.err")" in
  *"22"*"unavailable"*|*"unavailable"*"22"*) ;;
  *)
    printf 'FAIL (--check-node missing node): expected both 22 and unavailable, got:\n%s\n' "$(cat "$tmp_dir/missing-node.err")" >&2
    exit 1
    ;;
esac

printf 'lts/*\n' > "$fixture_repo/.nvmrc"
if PATH="$all_bin:/usr/bin:/bin" bash "$fixture_repo/scripts/toolchain-versions.sh" --check-node >/dev/null 2>"$tmp_dir/invalid-nvmrc.err"; then
  printf 'FAIL (--check-node invalid .nvmrc): expected non-zero exit\n' >&2
  exit 1
fi

# 3. Workflow placement: Compose smoke, Main CI, and PR CI print versions before install/build/test
python3 - "$repo_root" <<'PY'
import pathlib, sys

root = pathlib.Path(sys.argv[1])

def check_order(rel_path, first_marker, second_marker):
    text = (root / rel_path).read_text(encoding="utf-8")
    i1 = text.find(first_marker)
    i2 = text.find(second_marker)
    if i1 == -1:
        raise SystemExit(f"missing {first_marker!r} in {rel_path}")
    if i2 == -1:
        raise SystemExit(f"missing {second_marker!r} in {rel_path}")
    if i1 >= i2:
        raise SystemExit(f"expected {first_marker!r} before {second_marker!r} in {rel_path}")

check_order(
    ".github/workflows/compose-dev-smoke.yml",
    "bash scripts/toolchain-versions.sh --check-node",
    "pnpm --dir apps/desktop install --frozen-lockfile",
)

for workflow in (".github/workflows/main-ci.yml", ".github/workflows/pr-ci.yml"):
    text = (root / workflow).read_text(encoding="utf-8")
    desktop_start = text.index("\n  desktop:\n")
    rust_start = text.index("\n  rust:\n")
    desktop_block = text[desktop_start:rust_start]
    rust_block = text[rust_start:]
    for label, block, install_marker in (
        ("desktop", desktop_block, "pnpm install --frozen-lockfile"),
        ("rust", rust_block, "pnpm install --frozen-lockfile"),
    ):
        i_report = block.find("bash scripts/toolchain-versions.sh")
        i_install = block.find(install_marker)
        if i_report == -1 or i_install == -1 or i_report >= i_install:
            raise SystemExit(f"{workflow} ({label}): expected toolchain-versions.sh before {install_marker}")
PY

printf 'toolchain-versions tests passed\n'
