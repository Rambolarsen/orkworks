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
    "bash scripts/toolchain-versions.sh",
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
