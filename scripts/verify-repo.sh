#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
dry_run=0
prerequisites_only=0
run_rust=0
run_desktop=0
run_docs=0
use_changed=0
explicit_surface=0
explicit_base=""

usage() {
  echo "usage: $0 [--dry-run] [--prerequisites-only] [--changed [--base <ref>]] [--rust] [--desktop] [--docs]" >&2
  exit 2
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      dry_run=1
      ;;
    --prerequisites-only)
      prerequisites_only=1
      ;;
    --rust)
      run_rust=1
      explicit_surface=1
      ;;
    --desktop)
      run_desktop=1
      explicit_surface=1
      ;;
    --docs)
      run_docs=1
      explicit_surface=1
      ;;
    --changed)
      use_changed=1
      explicit_surface=1
      ;;
    --base)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        usage
      fi
      explicit_base="$2"
      shift
      ;;
    --base=*)
      explicit_base="${1#--base=}"
      if [ -z "$explicit_base" ]; then
        usage
      fi
      ;;
    *)
      usage
      ;;
  esac
  shift
done

if [ -n "$explicit_base" ] && [ "$use_changed" -eq 0 ]; then
  usage
fi

if [ "$dry_run" -eq 1 ] && [ "$prerequisites_only" -eq 1 ]; then
  usage
fi

select_all_surfaces_fallback() {
  local reason="$1"
  printf '[verify] --changed fallback (all surfaces): %s\n' "$reason" >&2
  run_rust=1
  run_desktop=1
  run_docs=1
}

detect_changed_surfaces() {
  local branch base_ref="" base_commit="" committed="" unstaged="" staged="" untracked="" changed="" file

  if ! branch="$(git -C "$repo_root" rev-parse --abbrev-ref HEAD 2>/dev/null)"; then
    select_all_surfaces_fallback "unable to resolve current Git branch"
    return
  fi

  if [ -n "$explicit_base" ]; then
    if ! base_commit="$(git -C "$repo_root" rev-parse --verify --quiet "${explicit_base}^{commit}" 2>/dev/null)"; then
      select_all_surfaces_fallback "explicit base ref '${explicit_base}' is unavailable"
      return
    fi
    base_ref="$explicit_base"
  elif [ -z "$branch" ] || [ "$branch" = "HEAD" ]; then
    select_all_surfaces_fallback "detached HEAD without --base <ref>"
    return
  elif [ "$branch" != "main" ]; then
    if base_commit="$(git -C "$repo_root" rev-parse --verify --quiet "origin/main^{commit}" 2>/dev/null)"; then
      base_ref="origin/main"
    elif base_commit="$(git -C "$repo_root" rev-parse --verify --quiet "main^{commit}" 2>/dev/null)"; then
      base_ref="main"
    else
      select_all_surfaces_fallback "no base ref (origin/main or main) available for branch '${branch}'"
      return
    fi
  fi

  if [ -n "$base_commit" ]; then
    if ! committed="$(git -C "$repo_root" diff --name-only "${base_commit}...HEAD" 2>/dev/null)"; then
      select_all_surfaces_fallback "git diff against '${base_ref}...HEAD' failed"
      return
    fi
  fi

  if ! unstaged="$(git -C "$repo_root" diff --name-only HEAD 2>/dev/null)"; then
    select_all_surfaces_fallback "git diff against HEAD failed"
    return
  fi

  if ! staged="$(git -C "$repo_root" diff --cached --name-only 2>/dev/null)"; then
    select_all_surfaces_fallback "git diff --cached failed"
    return
  fi

  if ! untracked="$(git -C "$repo_root" ls-files --others --exclude-standard 2>/dev/null)"; then
    select_all_surfaces_fallback "git ls-files failed"
    return
  fi

  changed="$(
    printf '%s\n%s\n%s\n%s\n' "$committed" "$unstaged" "$staged" "$untracked" \
      | sed '/^$/d' | sort -u
  )"

  if [ -z "$changed" ]; then
    select_all_surfaces_fallback "no changed files detected"
    return
  fi

  while IFS= read -r file; do
    case "$file" in
      # Shared inputs from .github/ci-paths.yml must precede broad directory rules.
      apps/desktop/src/startupDiagnostics.ts| \
      apps/desktop/resources/knowledge/*| \
      apps/desktop/tests/fixtures/*| \
      apps/desktop/electron/knowledge*.ts| \
      apps/desktop/electron/strictJson.ts| \
      apps/desktop/electron/taskmasterSettings.ts| \
      apps/desktop/electron/settingsMemory.ts| \
      apps/desktop/electron/privacyAuthority.ts| \
      apps/desktop/electron/sidecarClient.ts| \
      apps/desktop/electron/peonSelectionTransaction.ts| \
      apps/desktop/electron/providerTypes.ts| \
      apps/desktop/electron/appearance.ts| \
      apps/desktop/tests/knowledge*.ts| \
      apps/desktop/tests/taskmasterSettings.test.ts| \
      apps/desktop/package.json| \
      apps/desktop/pnpm-lock.yaml| \
      apps/desktop/pnpm-workspace.yaml| \
      apps/desktop/.npmrc| \
      apps/desktop/scripts/setup-electron.mjs| \
      crates/orkworksd/resources/*)
        run_rust=1
        run_desktop=1
        ;;
      docs/user/taskmaster.md)
        run_docs=1
        run_desktop=1
        ;;
      crates/orkworksd/tests/fixtures/parent-continuation/*| \
      crates/orkworksd/tests/fixtures/parent-native-packet/*| \
      docs/validation/*)
        run_docs=1
        run_rust=1
        ;;
      crates/*)
        run_rust=1
        ;;
      apps/desktop/*)
        run_desktop=1
        ;;
      docs/*|specs/*|skills/*|*.md)
        run_docs=1
        ;;
      *)
        run_rust=1
        run_desktop=1
        run_docs=1
        ;;
    esac
  done <<<"$changed"
}

if [ "$use_changed" -eq 1 ]; then
  detect_changed_surfaces
fi

if [ "$explicit_surface" -eq 0 ]; then
  run_rust=1
  run_desktop=1
  run_docs=1
fi

surfaces_list=()
[ "$run_rust" -eq 1 ] && surfaces_list+=('rust')
[ "$run_desktop" -eq 1 ] && surfaces_list+=('desktop')
[ "$run_docs" -eq 1 ] && surfaces_list+=('docs')
surfaces_csv="$(IFS=,; echo "${surfaces_list[*]}")"

current_step=""
step_started=0

report_elapsed() {
  printf '[verify] elapsed: %s (%ds)\n' "$current_step" "$((SECONDS - step_started))"
}

on_exit() {
  local status=$?
  if [ "$status" -ne 0 ] && [ -n "$current_step" ]; then
    if [ "$dry_run" -eq 0 ]; then
      report_elapsed >&2
    fi
    printf '[verify] failed: %s (exit %d)\n' "$current_step" "$status" >&2
  fi
}
trap on_exit EXIT

run_step() {
  local label="$1"
  shift

  current_step="$label"
  printf '[verify] %s\n' "$label"
  if [ "$dry_run" -eq 1 ]; then
    if [ "${VERIFY_REPO_TEST_FAIL_STEP:-}" = "$label" ]; then
      echo "[verify] simulated failure at $label" >&2
      return 97
    fi
    printf '[verify] dry-run:'
    printf ' %q' "$@"
    printf '\n'
    current_step=""
    return 0
  fi

  step_started=$SECONDS
  "$@"
  report_elapsed
  current_step=""
}

run_in_directory() {
  local directory="$1"
  shift
  cd "$directory"
  "$@"
}

run_desktop_typecheck() {
  run_in_directory "$repo_root/apps/desktop" pnpm typecheck
}

run_desktop_tests() {
  run_in_directory "$repo_root/apps/desktop" pnpm test
}

run_desktop_build() {
  run_in_directory "$repo_root/apps/desktop" pnpm build
}

run_docs_build() {
  run_in_directory "$repo_root/docs" pnpm docs:build
}

probe_pnpm_version() {
  local directory="$1"
  local version=""
  if [ ! -d "$directory" ]; then
    return 0
  fi
  # Keep Corepack's package context, but prevent standalone pnpm from
  # switching versions and writing packageManagerDependencies during a probe.
  if version="$(cd "$directory" && pnpm_config_pm_on_fail=ignore pnpm --version 2>/dev/null)"; then
    printf '%s\n' "$version" | tr -d '\r' | awk 'NF { line = $0 } END { print line }'
  fi
}

run_prerequisites() {
  if ! command -v node >/dev/null 2>&1; then
    echo '[verify] Node is missing. Install/select the Node version in .nvmrc before verification.' >&2
    return 1
  fi
  set -- --surfaces "$surfaces_csv"
  if [ "$run_desktop" -eq 1 ]; then
    set -- "$@" --desktop-pnpm-version "$(probe_pnpm_version "$repo_root/apps/desktop")"
  fi
  if [ "$run_docs" -eq 1 ]; then
    set -- "$@" --docs-pnpm-version "$(probe_pnpm_version "$repo_root/docs")"
  fi
  node "$repo_root/scripts/verify-prerequisites.cjs" "$@" || return
  if [ "$run_rust" -eq 1 ] && ! cargo --version >/dev/null 2>&1; then
    echo '[verify] A working cargo command is required on PATH for Rust verification.' >&2
    echo '[verify] Install the Rust toolchain from rust-toolchain.toml, then confirm cargo --version in the same shell.' >&2
    return 1
  fi
  if [ "$run_rust" -eq 1 ] && ! cargo fmt --version >/dev/null 2>&1; then
    echo '[verify] Rust verification requires the rustfmt component for the toolchain in rust-toolchain.toml.' >&2
    echo '[verify] With rustup, run rustup component add rustfmt, then confirm cargo fmt --version in the same shell.' >&2
    return 1
  fi
  if [ "$run_rust" -eq 1 ] && ! python3 -c 'import sys; sys.exit(sys.version_info.major != 3)' >/dev/null 2>&1; then
    echo '[verify] A working python3 command is required on this Bash PATH for reporter tests.' >&2
    echo '[verify] Add a Python 3 interpreter as python3, then confirm python3 --version in the same shell.' >&2
    return 1
  fi
}

skill_check=(node "$repo_root/scripts/sync-repo-skills.mjs" --check --root "$repo_root")
run_step 'Verification prerequisites' run_prerequisites
run_step 'Skill preflight' "${skill_check[@]}"
if [ "$prerequisites_only" -eq 1 ]; then
  printf '[verify] prerequisites passed (%s)\n' "$surfaces_csv"
  exit 0
fi

acquire_verification_lock() {
  if command -v flock >/dev/null; then
    flock -n 9 || { echo waiting; flock 9; }
  elif [ "$run_desktop" -eq 1 ]; then
    # Desktop preflight checks the host Node ABI for fs-ext. Desktop-only
    # verification does not require Python.
    node -e '
const { flockSync } = require(process.argv[1]);
try {
  flockSync(9, "exnb");
} catch (error) {
  if (!["EAGAIN", "EWOULDBLOCK"].includes(error.code)) throw error;
  console.log("waiting");
  flockSync(9, "ex");
}
' "$repo_root/apps/desktop/node_modules/fs-ext"
  else
    python3 -c '
import fcntl
try:
    fcntl.flock(9, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    print("waiting", flush=True)
    fcntl.flock(9, fcntl.LOCK_EX)
'
  fi || return
  echo acquired
}

# Observe blocking acquisition without polling the lock or leaving a timer
# running after the lock command exits. An error closes the pipe without success.
report_lock_wait() {
  local event
  IFS= read -r event || return 0
  [ "$event" = waiting ] || return 0
  printf '[verify] Waiting for local verification in another worktree (%s)\n' "$surfaces_csv"
  node -e '
const started = performance.now();
function report(message) {
  const seconds = Math.round((performance.now() - started) / 1000);
  console.log(`[verify] ${message} (${process.argv[1]}) after ${seconds}s`);
}
const timer = setInterval(() => report("Still waiting for local verification lock"), 60_000);
require("node:readline").createInterface({ input: process.stdin })
  .on("line", event => {
    if (event === "acquired") report("Acquired local verification lock");
  })
  .on("close", () => clearInterval(timer));
' "$surfaces_csv"
}

# Linked worktrees share this inode. The shell holds the open description
# through the expensive steps, so exit releases the lock without PID cleanup.
if [[ "$dry_run" == 0 && -z "${CI:-}" && -z "${GITHUB_ACTIONS:-}" && -e "$repo_root/.git" ]]; then
  case "$(uname -s)" in
    Darwin|Linux)
      common=$(git -C "$repo_root" rev-parse --path-format=absolute --git-common-dir)
      exec 9>>"$common/orkworks-verify.lock"
      # Only the shell and lock command need FD 9. pipefail propagates lock errors.
      acquire_verification_lock | report_lock_wait 9>&-
      ;;
  esac
fi
if [ "$run_rust" -eq 1 ]; then
  run_step 'Rust formatting' \
    cargo fmt --manifest-path "$repo_root/crates/orkworksd/Cargo.toml" --check
  run_step 'Ollama route policy dependency graph' \
    bash "$repo_root/scripts/check-ollama-route-policy.sh"
  run_step 'OpenCode reporter tests' \
    run_in_directory "$repo_root" node --test crates/orkworksd/scripts/opencode-session-reporter.test.mjs
  run_step 'Rust build' \
    cargo build --locked --manifest-path "$repo_root/crates/orkworksd/Cargo.toml"
  run_step 'Rust tests' \
    bash "$repo_root/scripts/test-rust.sh"
fi
if [ "$run_desktop" -eq 1 ]; then
  run_step 'Desktop type-check' run_desktop_typecheck
  run_step 'Desktop tests' run_desktop_tests
  run_step 'Desktop build' run_desktop_build
  # Run native ABI repair last so its cleanup restores fs-ext for host Node,
  # keeping repeat verify-repo.sh runs and cargo test working out of the box.
  run_step 'Native Electron ABI repair' \
    run_in_directory "$repo_root/apps/desktop" pnpm test:native
fi
if [ "$run_docs" -eq 1 ]; then
  run_step 'Docs build' run_docs_build
fi
run_step 'Repo skill sync' "${skill_check[@]}"
run_step 'Git diff check' git -C "$repo_root" diff --check
run_step 'Documentation currency' bash "$repo_root/scripts/doc-check.sh"
run_step 'Worktree currency' bash "$repo_root/.claude/hooks/worktree-check.sh" --local-only

echo '[verify] all repository checks passed'
