#!/usr/bin/env bash
set -euo pipefail

check_node=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --check-node)
      check_node=1
      shift
      ;;
    *)
      printf 'Usage: %s [--check-node]\n' "$0" >&2
      exit 2
      ;;
  esac
done

resolved_node="unavailable"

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
      if [ "$label" = "node" ]; then
        resolved_node="$line"
      fi
      printf '%s: %s\n' "$label" "$line"
      return 0
    fi
  fi

  printf '%s: unavailable\n' "$label"
}

validate_node_against_nvmrc() {
  local script_dir="${BASH_SOURCE[0]%/*}"
  if [ "$script_dir" = "${BASH_SOURCE[0]}" ]; then
    script_dir="."
  fi
  local repo_root=""
  repo_root="$(cd "$script_dir/.." && pwd -P)"
  local nvmrc_path="$repo_root/.nvmrc"

  if [ ! -r "$nvmrc_path" ]; then
    printf 'Node version check failed: missing or unreadable %s (resolved node: %s)\n' "$nvmrc_path" "$resolved_node" >&2
    return 1
  fi

  local declared=""
  local raw_line=""
  while IFS= read -r raw_line || [ -n "$raw_line" ]; do
    raw_line="${raw_line%$'\r'}"
    raw_line="${raw_line#"${raw_line%%[![:space:]]*}"}"
    raw_line="${raw_line%"${raw_line##*[![:space:]]}"}"
    if [ -n "$raw_line" ]; then
      declared="$raw_line"
      break
    fi
  done < "$nvmrc_path"

  local expected="${declared#v}"
  if [[ ! "$expected" =~ ^[0-9]+(\.[0-9]+(\.[0-9]+)?)?$ ]]; then
    printf 'Node version check failed: expected a numeric Node version in .nvmrc, found %q (resolved node: %s)\n' "$declared" "$resolved_node" >&2
    return 1
  fi

  if [[ ! "$resolved_node" =~ ^v?([0-9]+)\.([0-9]+)\.([0-9]+) ]]; then
    printf 'Node version mismatch: .nvmrc declares %s, but resolved node is %s\n' "$declared" "$resolved_node" >&2
    return 1
  fi

  local actual_major="${BASH_REMATCH[1]}"
  local actual_minor="${BASH_REMATCH[2]}"
  local actual_patch="${BASH_REMATCH[3]}"
  local actual_comparable=""

  if [[ "$expected" =~ ^[0-9]+$ ]]; then
    actual_comparable="$actual_major"
  elif [[ "$expected" =~ ^[0-9]+\.[0-9]+$ ]]; then
    actual_comparable="${actual_major}.${actual_minor}"
  else
    actual_comparable="${actual_major}.${actual_minor}.${actual_patch}"
  fi

  if [ "$actual_comparable" != "$expected" ]; then
    printf 'Node version mismatch: .nvmrc declares %s, but resolved node is %s\n' "$declared" "$resolved_node" >&2
    return 1
  fi
}

report_version "node" "node"
report_version "pnpm" "pnpm"
report_version "rustc" "rustc"
report_version "cargo" "cargo"

if [ "$check_node" -eq 1 ]; then
  validate_node_against_nvmrc
fi
