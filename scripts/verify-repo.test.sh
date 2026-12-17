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
  'Ollama route policy dependency graph'
  'Rust build'
  'Rust tests'
  'OpenCode reporter tests'
  'Desktop type-check'
  'Desktop tests'
  'Desktop build'
  'Native Electron ABI repair'
  'Docs build'
  'Repo skill sync'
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

grep -Fq 'cargo build --locked --manifest-path' <<<"$output"
grep -Fq 'node --test crates/orkworksd/scripts/opencode-session-reporter.test.mjs' <<<"$output"
grep -Fq 'sync-repo-skills.mjs --check' <<<"$output"
grep -Fq 'worktree-check.sh --local-only' <<<"$output"

docs_output="$(
  cd "$repo_root"
  bash "$helper" --docs --dry-run
)"
grep -Fq '[verify] Docs build' <<<"$docs_output"
grep -Fq '[verify] Repo skill sync' <<<"$docs_output"
if grep -Fq '[verify] Rust build' <<<"$docs_output" || grep -Fq '[verify] Desktop build' <<<"$docs_output"; then
  echo 'verify-repo --docs unexpectedly included Rust or Desktop steps' >&2
  exit 1
fi

desktop_output="$(
  cd "$repo_root"
  bash "$helper" --desktop --dry-run
)"
grep -Fq '[verify] Desktop tests' <<<"$desktop_output"
grep -Fq '[verify] Desktop build' <<<"$desktop_output"
grep -Fq '[verify] Native Electron ABI repair' <<<"$desktop_output"
if grep -Fq '[verify] Rust build' <<<"$desktop_output" || grep -Fq '[verify] Docs build' <<<"$desktop_output"; then
  echo 'verify-repo --desktop unexpectedly included Rust or Docs steps' >&2
  exit 1
fi

bash "$repo_root/scripts/doc-check.test.sh"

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
if [[ "$1" == tree ]]; then
  cat <<'GRAPH'
http-body-util feature "default"
http-body-util v0.1.3
hyper feature "client"
hyper feature "default"
hyper feature "http1"
hyper feature "server"
hyper v1.10.1
hyper-util feature "client"
hyper-util feature "client-legacy"
hyper-util feature "client-proxy"
hyper-util feature "default"
hyper-util feature "http1"
hyper-util feature "server"
hyper-util feature "service"
hyper-util feature "tokio"
hyper-util v0.1.20
hyper-rustls feature "http1"
hyper-rustls feature "ring"
hyper-rustls feature "tls12"
hyper-rustls feature "webpki-roots"
hyper-rustls feature "webpki-tokio"
hyper-rustls v0.27.9
reqwest feature "__rustls"
reqwest feature "__rustls-ring"
reqwest feature "__tls"
reqwest feature "json"
reqwest feature "rustls-tls"
reqwest feature "rustls-tls-webpki-roots"
reqwest feature "rustls-tls-webpki-roots-no-provider"
reqwest v0.12.28
ring feature "alloc"
ring feature "default"
ring feature "dev_urandom_fallback"
ring v0.17.14
rustls feature "ring"
rustls feature "std"
rustls feature "tls12"
rustls v0.23.46
rustls-pki-types feature "alloc"
rustls-pki-types feature "default"
rustls-pki-types feature "std"
rustls-pki-types v1.14.1
rustls-webpki feature "alloc"
rustls-webpki feature "ring"
rustls-webpki feature "std"
rustls-webpki v0.103.15
tokio-rustls feature "ring"
tokio-rustls feature "tls12"
tokio-rustls v0.26.4
webpki-roots feature "default"
webpki-roots v1.0.8
GRAPH
  if [[ "${RUST_RUNNER_PROXY_SYSTEM:-0}" == 1 ]]; then
    printf '%s\n' 'hyper-util feature "client-proxy-system"'
  elif [[ "${RUST_RUNNER_PROXY_SYSTEM:-0}" == 2 ]]; then
    printf '%s\n' 'reqwest v0.12.29'
  elif [[ "${RUST_RUNNER_PROXY_SYSTEM:-0}" == 3 ]]; then
    printf '%s\n' 'tokio-rustls feature "aws_lc_rs"'
  elif [[ "${RUST_RUNNER_PROXY_SYSTEM:-0}" == 4 ]]; then
    printf '%s\n' 'hyper v1.10.2'
  fi
elif [[ "$*" == *' --list '* ]]; then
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

# The policy guard must reject an unqualified future proxy feature graph.
run_proxy_fixture() (
  export PATH="$fixture/bin:$PATH"
  export RUST_RUNNER_CALLS="$fixture/proxy-calls"
  export RUST_RUNNER_PROXY_SYSTEM="$1"
  bash "$repo_root/scripts/check-ollama-route-policy.sh"
)
run_proxy_fixture 0
for drift in 1 2 3 4; do
  if run_proxy_fixture "$drift" >"$fixture/output" 2>&1; then
    echo 'proxy policy guard accepted unqualified dependency graph' >&2
    exit 1
  fi
  grep -Fq 'requalification required' "$fixture/output"
done

read_calls() {
  calls=()
  while IFS= read -r call; do calls+=("$call"); done <"$fixture/rust-calls"
}

run_rust_fixture Linux
read_calls
test "${#calls[@]}" -eq 3
[[ "${calls[0]}" == *"test --locked --manifest-path"*"--list --exact $publisher_test" ]]
[[ "${calls[1]}" == *"test --locked --manifest-path"*"--exact $publisher_test" ]]
[[ "${calls[2]}" == *"test --locked --manifest-path"*"--skip $publisher_test" ]]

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
read_calls
test "${#calls[@]}" -eq 1
[[ "${calls[0]}" == *"test --locked --manifest-path"* ]]
[[ "${calls[0]}" != *"--skip"* && "${calls[0]}" != *"--exact"* ]]

echo 'Repository verification helper fixtures passed'
