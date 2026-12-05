#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
manifest="$repo_root/crates/orkworksd/Cargo.toml"
# Frozen dependency inputs must stay intact. The direct-only qualification
# rejects every ambient proxy candidate supported by these exact versions;
# enabling OS-level discovery or changing their versions needs new review.
graph="$(cargo tree --locked --manifest-path "$manifest" --edges features --invert hyper-util --prefix none --color never)"
reqwest_versions="$(sed -n 's/^reqwest v\([^ ]*\).*/\1/p' <<<"$graph" | sort -u)"
if ! grep -Fxq 'hyper-util v0.1.20' <<<"$graph" ||
   [[ "$reqwest_versions" != '0.12.28' ]] ||
   ! grep -Fxq 'hyper-util feature "client-proxy"' <<<"$graph" ||
   grep -Eq 'feature "(client-proxy-system|system-proxy)"' <<<"$graph"; then
  echo 'Ollama direct-route dependency policy changed; requalification required before activation.' >&2
  exit 1
fi
printf '%s\n' 'Ollama route policy: reviewed locked ambient-env-only proxy graph verified'
