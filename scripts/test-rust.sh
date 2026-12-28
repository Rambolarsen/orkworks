#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
manifest="$repo_root/crates/orkworksd/Cargo.toml"
publisher_test=runtime::codex_hook_report_relay::completion::tests::completion_queue_accepts_real_parallel_publishers_without_receive_order_counters

group=${1-all}
case "$group" in
  all|runtime|remaining) ;;
  *) echo "Unknown Rust test group: $group" >&2; exit 2 ;;
esac

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*)
    # The completion publisher is POSIX-only.
    exec cargo test --locked --manifest-path "$manifest"
    ;;
esac

# The Linux CI job installs the desktop dependencies. Keep the Electron
# bridge out of ordinary cargo test and run it without competing PTYs.
if [[ "$group" != runtime && "$(uname -s)" == Linux && "${GITHUB_ACTIONS:-}" == true ]]; then
  bridge=http::session_handlers::tests::capped_electron_composer_to_claude_pty
  listed="$(cargo test --locked --manifest-path "$manifest" --bin orkworksd -- --list --exact "$bridge")"
  grep -Fqx "$bridge: test" <<<"$listed" || { echo "Missing $bridge" >&2; exit 1; }
  cargo test --locked --manifest-path "$manifest" --bin orkworksd -- --exact "$bridge" --ignored --nocapture
fi

# libtest uses substring matching for both the positive filters and --skip.
# Use the same list on all Cargo targets so new tests always land in one group.
filters=(runtime:: session_store:: workflow_observations::)
if [[ "$group" == remaining ]]; then
  skips=()
  for filter in "${filters[@]}"; do skips+=(--skip "$filter"); done
  exec cargo test --locked --manifest-path "$manifest" -- "${skips[@]}"
fi

# Keep the 12 real publishers together, away from the bulk suite's disk
# contention. The production lock budget and fsync calls still apply.
listed="$(cargo test --locked --manifest-path "$manifest" --bin orkworksd -- --list --exact "$publisher_test")"
if ! grep -Fqx "$publisher_test: test" <<<"$listed"; then
  printf 'Required Rust test was not discovered: %s\n' "$publisher_test" >&2
  exit 1
fi
cargo test --locked --manifest-path "$manifest" --bin orkworksd -- --exact "$publisher_test"
if [[ "$group" == runtime ]]; then
  exec cargo test --locked --manifest-path "$manifest" -- "${filters[@]}" --skip "$publisher_test"
fi
exec cargo test --locked --manifest-path "$manifest" -- --skip "$publisher_test"
