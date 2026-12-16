#!/usr/bin/env bash
set -euo pipefail

report_version() {
  local label="$1"
  local cmd="$2"
  local output=""
  local line=""

  if ! command -v "$cmd" >/dev/null 2>&1; then
    printf '%s: unavailable\n' "$label"
    return 0
  fi

  if output="$("$cmd" --version 2>/dev/null)"; then
    IFS= read -r line <<< "$output"
    line="${line%$'\r'}"
    if [ -n "$line" ]; then
      printf '%s: %s\n' "$label" "$line"
      return 0
    fi
  fi

  printf '%s: unavailable\n' "$label"
}

report_version "node" "node"
report_version "pnpm" "pnpm"
report_version "rustc" "rustc"
report_version "cargo" "cargo"
