#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
helper="$repo_root/scripts/verify-repo.sh"
fixture="$(mktemp -d "${TMPDIR:-/tmp}/orkworks-verify-repo.XXXXXX")"
trap 'rm -rf "$fixture"' EXIT

output="$(
  cd "$repo_root"
  bash "$helper" --dry-run
)"

expected_steps=(
  'Verification prerequisites'
  'Rust formatting'
  'Rust build'
  'Rust tests'
  'OpenCode reporter tests'
  'Desktop type-check'
  'Native Electron ABI repair'
  'Desktop tests'
  'Desktop build'
  'Docs build'
  'Git diff check'
  'Documentation currency'
  'Worktree currency'
)

previous_line=0
for step in "${expected_steps[@]}"; do
  line="$(grep -nF "[verify] $step" <<<"$output" | cut -d: -f1)"
  test -n "$line"
  test "$line" -gt "$previous_line"
  previous_line="$line"
done

grep -Fq 'node --test crates/orkworksd/scripts/opencode-session-reporter.test.mjs' <<<"$output"

if VERIFY_REPO_TEST_FAIL_STEP='Desktop build' bash "$helper" --dry-run \
    >"$fixture/output" 2>&1; then
  echo 'verify-repo unexpectedly ignored a simulated step failure' >&2
  exit 1
fi
failure_output="$(<"$fixture/output")"
grep -Fq '[verify] simulated failure at Desktop build' <<<"$failure_output"
if grep -Fq '[verify] Docs build' <<<"$failure_output"; then
  echo 'verify-repo continued after a failed step' >&2
  exit 1
fi

rust_runner="$repo_root/scripts/test-rust.sh"
publisher_test=runtime::codex_hook_report_relay::completion::tests::completion_queue_accepts_real_parallel_publishers_without_receive_order_counters
mkdir -p "$fixture/bin"
cat >"$fixture/bin/uname" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$RUST_RUNNER_PLATFORM"
EOF
cat >"$fixture/bin/cargo" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$RUST_RUNNER_CALLS"
if [[ "$*" == *' --list '* ]]; then
  if [[ "${RUST_RUNNER_HIDE_TEST:-0}" == 0 ]]; then
    printf '%s: test\n' "$RUST_RUNNER_PUBLISHER"
  fi
elif [[ "$*" == *' --exact '* ]]; then
  exit "${RUST_RUNNER_EXACT_RESULT:-0}"
fi
EOF
chmod +x "$fixture/bin/"{uname,cargo}

run_rust_fixture() (
  export PATH="$fixture/bin:$PATH"
  export RUST_RUNNER_PLATFORM="$1"
  export RUST_RUNNER_EXACT_RESULT="${2:-0}"
  export RUST_RUNNER_HIDE_TEST="${3:-0}"
  export RUST_RUNNER_CALLS="$fixture/rust-calls"
  export RUST_RUNNER_PUBLISHER="$publisher_test"
  : >"$RUST_RUNNER_CALLS"
  bash "$rust_runner"
)

run_rust_fixture Linux
mapfile -t calls <"$fixture/rust-calls"
test "${#calls[@]}" -eq 3
[[ "${calls[0]}" == *"--list --exact $publisher_test" ]]
[[ "${calls[1]}" == *"--exact $publisher_test" ]]
[[ "${calls[2]}" == *"--skip $publisher_test" ]]

if run_rust_fixture Linux 51; then
  echo 'Rust test runner ignored the isolated test failure' >&2
  exit 1
else
  test "$?" -eq 51
fi
test "$(wc -l <"$fixture/rust-calls")" -eq 2

if run_rust_fixture Darwin 0 1 >"$fixture/output" 2>&1; then
  echo 'Rust test runner silently skipped the missing publisher test' >&2
  exit 1
fi
test "$(wc -l <"$fixture/rust-calls")" -eq 1
grep -Fq "$publisher_test" "$fixture/output"

run_rust_fixture MINGW64_NT-10.0
mapfile -t calls <"$fixture/rust-calls"
test "${#calls[@]}" -eq 1
[[ "${calls[0]}" != *"--skip"* && "${calls[0]}" != *"--exact"* ]]

echo 'Repository verification helper fixtures passed'
