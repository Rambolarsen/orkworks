#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
manifest="$repo_root/crates/orkworksd/Cargo.toml"
publisher_test=runtime::codex_hook_report_relay::completion::tests::completion_queue_accepts_real_parallel_publishers_without_receive_order_counters

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*)
    # The completion publisher is POSIX-only.
    exec cargo test --locked --manifest-path "$manifest"
    ;;
esac

# Keep the 12 real publishers together, away from the bulk suite's disk
# contention. The production lock budget and fsync calls still apply.
listed="$(cargo test --locked --manifest-path "$manifest" --bin orkworksd -- --list --exact "$publisher_test")"
if ! grep -Fqx "$publisher_test: test" <<<"$listed"; then
  printf 'Required Rust test was not discovered: %s\n' "$publisher_test" >&2
  exit 1
fi
cargo test --locked --manifest-path "$manifest" --bin orkworksd -- --exact "$publisher_test"
exec cargo test --locked --manifest-path "$manifest" -- --skip "$publisher_test"
