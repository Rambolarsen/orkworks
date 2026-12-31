---
type: Agent Guide
title: Project context
description: Product identity, repository state, CI routing, and development environments.
tags: [orkworks, repository, ci, development]
status: stable
---

# Project context

## Identity

OrkWorks is local-first mission control for AI coding sessions. Peons observe
individual sessions; Taskmaster recommends what should happen next across
harnesses, models, reviews, capacity, and Git context. OrkWorks observes and
recommends before it controls — it does not replace Claude Code, Codex,
OpenCode, GitHub Copilot CLI, or Antigravity CLI.

## State of the repository

This is an APM-bootstrapped project: agent skills, hooks, and plugins are
installed through [APM](https://github.com/microsoft/apm) at the repository
root. M1 (the Electron app shell and Rust sidecar scaffold) is implemented;
subsequent milestones are tracked as GitHub issues.

## Package manager

Use **pnpm** for Node.js package-management tasks in this repository, including
`apps/desktop/` and `docs/`; do not use npm or yarn. For desktop-specific
commands and validation, read [`apps/desktop/AGENTS.md`](https://github.com/Rambolarsen/orkworks/blob/main/apps/desktop/AGENTS.md).

## Inspect a macOS development app

The desktop development launcher creates a checkout-local `OrkWorks.app` under
`apps/desktop/node_modules/.cache/orkworks-electron/`. Cached copies share the
`ai.orkworks.desktop.dev` bundle ID, so a native inspection tool can report an
ambiguous ID even when only one copy is running.

1. List the running dev app bundle paths on the Mac:

   ```bash
   lsof -a -c Electron -d txt -Fn |
     sed -n 's|^n\(.*\/OrkWorks\.app\)/Contents/MacOS/Electron$|\1|p' |
     sort -u
   ```

2. Match the absolute path to the checkout that launched your dev server.
   If you cannot identify the running target, stop before interacting with a
   window. Keep other apps and their caches in place.
3. Pass the full `.app` path to the inspection tool. In Codex computer use,
   pass it to `cua.getApp(path)`. Check that the returned OrkWorks window's
   renderer URL matches the Vite URL printed by your dev launcher, including
   the port when using `ORKWORKS_DEV_PORT`.

## CI routing

### Local repository verification

Run `bash scripts/verify-repo.sh` from an owned checkout. On macOS and Linux,
local runs in linked worktrees queue before expensive checks. The shell holds
an advisory lock in the common Git directory until the run exits. Leave the
lock file in place. Dry runs, prerequisite checks, CI and direct tool commands
run independently.

When another local run holds the lock, `[verify] Waiting for local verification`
lists the selected checks, such as `(rust,docs)`. The verifier reports elapsed
seconds once a minute and again when it acquires the lock. An immediate
acquisition stays quiet. Let the queued run continue. Starting another verifier
adds another waiter. Cargo reports `Blocking waiting for file lock on build
directory` inside a Cargo step when its target directory is busy.

On Windows, use the PowerShell entry point to select installed tools for the
verification process.

```powershell
.\scripts\verify-windows.ps1 -Surface docs -PrerequisitesOnly
.\scripts\verify-windows.ps1 -NodeDirectory 'C:\tools\node26' -PrepareDependencies -PrerequisitesOnly
```

The first command checks the existing docs environment. The second selects
an example installed Node distribution, prepares dependencies for all
surfaces, and checks prerequisites without running the full verifier.
The launcher prints the Node version and executable that Git Bash uses.
An explicit `-NodeDirectory` must match `.nvmrc`. Without it, the launcher
keeps a compatible active Node. If Node is missing or incompatible, it looks
for `node.exe` with the pinned major in Windows version metadata. It checks
absolute drive paths in PATH order, then these configured locations in order,
newest matching stable version first within each manager.

1. nvm-windows under `%NVM_HOME%\vMAJOR.MINOR.PATCH`
2. fnm under `%FNM_DIR%\node-versions\vMAJOR.MINOR.PATCH\installation`
3. Volta under `%VOLTA_HOME%\tools\image\node\MAJOR.MINOR.PATCH`

Discovery only reads installed files. It skips unset or relative manager
roots and never runs a manager to switch or download Node. Git Bash must
resolve the selected executable and confirm the major before preparation
or verification starts. For other locations, pass `-NodeDirectory`.

The launcher uses Git for Windows
from its default installation, or a bin directory supplied with
`-GitBinDirectory`. Use `-PythonDirectory` and `-PnpmDirectory` to select
specific installed tools as needed. It checks the Node pin in the actual
Git Bash process and supplies a temporary `python3` command backed by Windows
`python.exe` for Rust reporter fixtures. Python 3 and the pinned pnpm must
already be installed. These selections apply only to the invocation.

Use `-Surface rust`, `-Surface desktop`, or `-Surface docs` for targeted
verification (default: all). Explicit `-PrepareDependencies` runs frozen
pnpm installs for the required surfaces, rebuilds the desktop host `fs-ext`
addon when needed by the scope, and synchronizes the checkout's generated
skills. Without that switch, prerequisite-only verification performs no
dependency installation or repair. Omit `-PrerequisitesOnly` to run the
selected full verification. The Bash verifier remains available for
advanced options such as `--changed` and `--dry-run`.

Cargo writes progress to stderr. In Windows PowerShell 5.1, redirecting
Git Bash output with `2>&1` under `$ErrorActionPreference = 'Stop'` can turn
that progress into a terminating `NativeCommandError`. To capture both streams,
run the launcher and check `$LASTEXITCODE` immediately afterwards.

```powershell
$log = .\scripts\verify-windows.ps1 -Surface rust 2>&1
$status = $LASTEXITCODE
$log
```

The launcher keeps setup checks strict and returns the Bash verifier's exit
code even when you capture progress. In a calling script, use `exit $status`
to pass that result on.

The verifier's read-only first step checks the Node major from `.nvmrc`, `pnpm`
availability and its `packageManager` pin (`apps/desktop/package.json` for
`--desktop`, `docs/package.json` for `--docs`), the installed direct
dependencies of the selected surfaces (`apps/desktop/` for `--rust`/`--desktop`,
`docs/` for `--docs`, or both for a full run), whether `fs-ext` loads in host
Node when `apps/desktop/` is checked, and whether Bash can execute `cargo`,
`cargo fmt --version` and Python 3 when Rust verification is selected.
If formatting support is missing, rustup users can run
`rustup component add rustfmt` and retry `cargo fmt --version` before
joining the queue. The formatting check itself still runs under the lock.

Pass `--prerequisites-only` (alone
or combined with `--rust`, `--desktop`, `--docs`, or `--changed [--base <ref>]`)
to run these probes and the read-only skill check, then exit after diagnostics
without installing dependencies or running builds or tests. Pass `--rust`,
`--desktop`, `--docs`, or `--changed` (with optional `--base <ref>` for detached
checkouts) to scope local runs (default: all surfaces). When `--changed` encounters
incomplete Git evidence — such as a detached `HEAD` without `--base <ref>`, a
missing base ref, or a failing Git diff/status query — it prints a fallback
diagnostic and conservatively selects all surfaces instead of narrowing the check
scope.

On Linux with `DISPLAY` unset or empty, desktop verification checks for an
executable `xvfb-run` on `PATH` before builds. Install Xvfb or set `DISPLAY` to
a working X display. The check does not start a display server. Rust-only and
docs-only runs skip it.

The verifier checks `pnpm --version` inside each selected package so Corepack
can resolve its pin. The probe disables standalone pnpm’s automatic version
switch to avoid rewriting the lockfile. If the reported version differs,
select the pinned pnpm on PATH or use Corepack’s pnpm shim before retrying.
Select the pinned Node version, then prepare the needed surfaces with
`pnpm --dir apps/desktop install --frozen-lockfile` and
`pnpm --dir docs install --frozen-lockfile`. If dependencies were last built for
Electron or another Node ABI (for example after `pnpm dev`), use the pinned
host Node and run `pnpm --dir apps/desktop rebuild fs-ext` before verification.

Every verification scope checks generated repository skills
with `node scripts/sync-repo-skills.mjs --check` before builds or tests. If the
copies are missing or stale, run `node scripts/sync-repo-skills.mjs` from the
repository root and retry. Preflight never repairs skills or dependencies.
The verifier repeats the skill check at close-out to catch drift during the run.

When any verification step fails, the script preserves the child's output,
emits a final stderr summary line naming the
failing step and its original exit status (`[verify] failed: <step> (exit <n>)`),
and stops immediately with that exit status without running downstream steps.
`--dry-run` lists the verification sequence
without requiring dependencies or opening sockets. All three suites use TCP
loopback. Normal and prerequisite-only runs bind an ephemeral port on
`127.0.0.1`, connect from the same Node process, and close the sockets.
The probe has a three-second deadline. Denial, timeout, or another socket
failure stops verification before builds. Retry in an authorized environment
that permits loopback. Success confirms only this Node probe. GUI access,
child-process permissions, and test outcomes remain unverified.
Desktop verification
runs `pnpm typecheck`, `pnpm test`, and `pnpm build` before `pnpm test:native`
so the native ABI repair cleanup leaves `fs-ext` loadable in host Node for
repeat runs and `cargo test`. Close-out runs worktree checks locally (`--local-only`).

Because `.nvmrc` pins Node by major (read by native Desktop/Rust CI and
validated by Compose smoke via `--check-node`) and `rust-toolchain.toml`
intentionally tracks the moving `stable` channel (new Rust stable releases are
picked up continuously by PR CI, daily Main CI, and the weekly Compose `--pull`
build; if a release breaks clippy or builds, fix forward on `stable` or
temporarily pin `channel = "1.x.y"` in `rust-toolchain.toml` while tracking the
fix), record the resolved Node, pnpm, Rust, and Cargo versions before a local
rerun so you can compare them directly against the same report printed at the
start of the Compose smoke job and the native Desktop/Rust CI jobs:

```bash
bash scripts/toolchain-versions.sh
```

On POSIX, local verification and Main CI run the 12-publisher completion
test before the bulk Rust suite. PR CI runs it alone before the runtime group.
The test uses the real publisher and file syncs, with the rest of the unit
fixtures scheduled separately.

The PR documentation job runs the verifier's isolated prerequisite and ordering
fixtures on Linux. The Windows workspace reporting job runs the same fixtures
under Git Bash. These checks require no desktop dependency installation or
native rebuild.

#### When Cargo waits for the build directory

Cargo reports `Blocking waiting for file lock on build directory` when it
cannot yet acquire the build-directory lock. Treat the invocation as pending
until Cargo exits. Check the effective target directory, including any
`CARGO_TARGET_DIR` or `--target-dir` override, and allow an active build
using that directory to finish. Reuse the running invocation when it can
provide the intended verification. Independent concurrent work can use
separate target directories at the cost of separate build artifacts.
Preserve other tasks' running processes and lock files.

#### When a test exits without useful output

Recover the exact command, working directory, test filter and exit status
from the tool or job record. If a rerun is appropriate, use the same runner
and filter with output formatting that retains diagnostics. Keep the rerun
focused on the affected test. If the original command is unavailable, record
that any later check is a separate observation.

Capture stdout and stderr together before inspecting or filtering the output.
For example, to rerun the desktop terminal theme tests from the repo root
in Bash:

```bash
test_log=$(mktemp "${TMPDIR:-/tmp}/orkworks-test.XXXXXX")
test_status=0
rtk proxy node --experimental-strip-types --test apps/desktop/tests/terminalTheme.test.ts >"$test_log" 2>&1 || test_status=$?
printf 'Test exit status %s; combined output in %s\n' "$test_status" "$test_log"
```

Keep the command's recorded status even if reading the log succeeds. If the
rerun passes or the log still has no diagnostic, record the original failure
as unclassified.

### Hosted checks

GitHub Actions separates validation, releases, documentation and audits into workflows:

- `.github/workflows/release.yml` preserves canonical stable-tag draft
  packaging and also runs signed nightly prereleases from an immutable `main`
  SHA at 03:23 UTC or by manual dispatch. Its privileged jobs use the protected
  `release` environment; nightly GitHub writes use a separate CI-only token.
- `.github/workflows/unsigned-alpha.yml` builds a draft of the one unsigned alpha
  allowed by [ADR 0159](../adr/0159-unsigned-alpha.md). It runs only by manual
  dispatch from `main`, has no signing secrets and never publishes.
- `.github/workflows/personal-build.yml` builds the owner's own unsigned macOS
  arm64 and Windows x64 installers with SQLite session storage. Only a manual run from
  `main` keeps the installers, for three days. Pull requests that change its files build and prove it without keeping it.
- `.github/workflows/pr-ci.yml` validates pull requests targeting `main`.
  Its path-routed Rust job also runs the OpenCode session reporter's Node tests
  using the Node version pinned in `.nvmrc`, plus the POSIX harness reporter's
  Bash diagnostics test. The PR and main Rust jobs have a bounded 15-minute
  budget for setup, compilation, the full suite and reporter diagnostics.
  Both omit debug symbols in development and test builds. On PRs the required
  Rust check waits for both Linux test groups and the Git scanner comparison.
  The runtime group matches test names containing `runtime::`, `session_store::`
  or `workflow_observations::`. The remaining group skips those same filters
  and runs the isolated Electron bridge. Both groups use the full Cargo target
  set. Local and Main CI runs keep the single suite.
  Its local-analysis helper keeps Python 3.9 compatibility coverage on
  Ubuntu 24.04 and Windows; the Linux pin avoids unsupported Python artifacts
  on newer `ubuntu-latest` images.
  The Windows cache workflow prepares inference test and ordinary release
  dependencies separately on main after input changes and checks daily for
  missing caches. PRs can still build from scratch. The private lifecycle build
  reuses the release target and static C runtime settings after packaging.
  The packaged sidecar stays unchanged. Only the qualification receipts are
  uploaded.
  Its focused Windows custom-inference job runs native fixture transport,
  approval-gated activation, and trust tests when Rust files, `rust-toolchain.toml`
  or the PR workflow change. It requires the targeted tests to be discoverable
  before running them, preventing a platform gate from producing an empty pass.
  The same Windows job runs the workspace update socket/native watcher tests,
  with required discovery of atomic-update and directory-recovery regressions.
  It also runs the `image_context` suite with required discovery of Windows
  executable pinning/normalization, delivery rejection, and private
  image-storage recovery regressions.
  The Windows documentation fixture job runs the OKF validator tests and
  `pnpm docs:check` when the validator, offline validation files, linked
  parent fixtures, or their CI and toolchain inputs change. It checks Git
  checkout with `core.autocrlf=true` and Python using the Windows locale
  encoding. The Linux documentation job
  continues to build the site on every PR. Both jobs run the same offline
  Copilot loopback and preflight tests.
  Changes to the harmless structured Claude review fixtures or their CI inputs
  run the synthetic host isolation checks on Ubuntu 24.04. A Windows Server
  2022 x64 job checks synthetic guest observations and builds and exercises the
  fixed harmless launcher with Node from `.nvmrc`.
  These checks use no actual guest, Claude SDK or hosted provider.
  The real desktop settings recovery/authority fixture loads the actual
  Node 26 settings owner and private client in disposable profiles.
  Both Rust and Windows native-inference routing include its Electron
  imports, package module metadata and fixture. Windows uses `.nvmrc`;
  Linux, Windows and macOS require exact discovery and run the test.
  No Electron install is needed for that fixture.
  Existing Linux job names and branch-protection requirements are unchanged.
- `.github/workflows/privacy-review.yml` checks the register and declaration on
  every eligible PR event. Only the disposable macOS and Windows credential
  probes use path routing. They cover erasure, privacy, authority and probe
  changes. Title and body edits leave existing probes alone. A retarget or an
  edit without change details runs the probes.
- `.github/workflows/codex-listener-proof.yml` runs the dormant connected-stream
  proof, SDK decoder, ordinary observation file-compatibility and real
  desktop recovery/authority tests on a macOS arm64 runner. Both PRs and
  pushes to `main` check the inputs to those tests, including process probes,
  private capture export, Ollama policy, desktop fixtures and build settings.
  Manual dispatch always runs the proof. Each push has its own comparison so
  a later unrelated push cannot cancel a relevant proof.
  The proof omits debug symbols and keeps debug assertions enabled.
  It requires supported-platform test discovery
  before execution; this does not qualify an installed Codex binary or enable
  native startup. [GitHub's runner reference](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
  documents the `macos-15` arm64 label.
  Both native workflows use `scripts/native-ci-routing.mjs`
  on Ubuntu. It compares the full PR diff or both push commits, including the
  old and new names of renamed files. A failed or incomplete comparison runs
  the native checks. Update the script and its routing tests when adding an input.
- `.github/workflows/session-storage-qualification.yml` gathers evidence for the
  [SQLite activation plan](../superpowers/plans/2026-12-22-sqlite-activation.md) in builds
  with the `sqlite-activation` feature: the full suite and
  `scripts/prove-session-storage.py` (data, recovery, failures) on Linux, macOS and Windows, and
  `scripts/measure-session-storage.py` on macOS arm64 and Windows x64, with up to
  100,000 sessions on macOS and 10,000 on Windows, where a larger switch takes hours. It runs on
  pull requests to any branch that change the store, those scripts or the workflow, and by
  manual dispatch. It uses synthetic data only and is not a required check.
  On macOS the suite builds once and compares each test binary's full list
  with the runtime and remaining groups. The two named steps share the build
  and run with two test threads each. A failed first group still leaves the
  second runnable. A cancelled or lost runner leaves incomplete evidence.
  To reproduce on macOS after the workflow setup, run
  `python3 -B scripts/qualify_session_storage.py inventory` from the repository
  root, then replace `inventory` with `runtime` or `remaining`. Both groups
  must finish successfully for suite evidence.
  PRs measure each workload once to catch regressions. Before using the results
  for rollout, dispatch the workflow on the candidate ref, verify the run SHA
  and review all three independent macOS SQLite measurements against the
  [accepted budgets](../superpowers/specs/2026-11-01-sqlite-session-storage-design.md).
  A single PR sample cannot qualify a rollout.
- `.github/workflows/main-ci.yml` validates affected desktop and Rust surfaces
  on pushes to `main`, using the same `.github/ci-paths.yml` dependency filters
  as PR CI. Push comparisons cover all commits since the pre-push SHA. Changes
  limited to unrelated documentation prose skip both product jobs; embedded knowledge,
  desktop test fixtures and documentation behavioral fixtures run Rust tests.
  Desktop also covers its external launch configuration, Taskmaster user-guide
  assertions and release-workflow contract inputs. Daily and manually dispatched runs always run
  both full suites, including the OpenCode and POSIX harness reporter tests.
  Release calls also always run both suites at the supplied immutable SHA,
  including stable-tag pushes; release validation cannot be cancelled by a
  main-push run. Main-push validation runs are not cancelled: each push owns
  its affected-surface comparison, including when a later push changes only docs.
- `.github/workflows/docs.yml` builds the VitePress documentation site and
  deploys it to GitHub Pages when documentation or generated-fact inputs change
  on `main`, after public release changes, and daily to refresh release data.
- `.github/workflows/docs-audit.yml` checks public guides weekly and proposes
  bounded corrections through a draft PR. See [site maintenance](site-maintenance.md)
  for credentials, permissions, and the review handoff.
- `.github/workflows/dependency-freshness.yml` reports APM ref freshness,
  desktop advisories and explicit dismissal follow-up weekly or manually, with
  pinned-CLI dry-run qualification on relevant PRs. See the
  [APM guide](apm.md#dependency-freshness-report) for reporting and watch-list rules.
- `.github/workflows/quality-audit.yml` runs a weekly rotating quality audit
  from the skills in `skills/`, filing scoped issues under those skills'
  guardrails. Anyone can write issue text in this public repository, so the
  agent job has read-only tools, no write token, and a board snapshot limited to
  the owner, collaborators, and this repository's own bots. It proposes actions
  that a separate job validates and applies through `scripts/quality_audit.py`.
  After each run `scripts/quality_audit_probe.py` confirms the agent's file
  blocks against the same Claude Code executable; if they fail, nothing is published.
  It requires the `CLAUDE_CODE_OAUTH_TOKEN` repository secret; the workflow header documents the `ANTHROPIC_API_KEY` alternative.
- `.github/workflows/pr-review.yml` posts an informational automated first-pass
  review when a relevant-code pull request is opened, reopened, marked ready
  for review, or synchronized. Relevant code is scoped to changes under
  `apps/desktop/` or `crates/orkworksd/`; Claude is invoked only after the
  cumulative non-docs delta since the last completed review exceeds the
  escalation threshold (roughly more than 8 files or 500 changed lines). A
  manual workflow dispatch with a pull-request number can intentionally force
  a relevant-code review below the threshold. The workflow reuses the
  `CLAUDE_CODE_OAUTH_TOKEN` repository secret, does not run for
  documentation-only changes, is informational rather than a required check,
  cannot block a merge, and does not replace the manual code-review gate.

The owned `.github/workflows/codeql.yml` is the active CodeQL publisher; managed
default setup is disabled. `CODEQL_ADVANCED_UPLOAD=true` enables publication;
an absent or non-`true` value disables SARIF/database publication for staging or
recovery. Publication is restricted to main and same-repository PRs; manual
runs on other branches remain non-publishing.

The workflow retains the five languages, default query suite, no-build extraction
and existing analysis categories. Four non-Rust language jobs run on every
eligible PR/main push. Rust is skipped only for a complete inventory of recognized
unrelated renderer or prose changes, including the exact root path `AGENTS.md`.
Fixtures, crates, unknown paths and failed diff
detection run Rust. PR comparisons use the cumulative diff; main comparisons use
immutable before/after SHAs. Only superseded PR runs are cancelled. Weekly and
manual runs always analyze all five languages, without source/query exclusions.
See the [qualification report](../validation/2026-11-02-codeql-qualification.md)
for source/coverage/findings comparisons, retained limitations and recovery.

GitHub's native Copilot code review is also enabled as a repository ruleset for
pull requests targeting `main`. It is not a workflow file, is not a required
check, and does not replace the manual code-review gate.

PR CI and the macOS listener proof cancel superseded PR runs. The proof
also cancels superseded main-push runs; its platform coverage is unchanged.

PR CI is path-routed: desktop changes run desktop validation, Rust changes run
a blocking `cargo fmt --check` gate, Rust tests, and the OpenCode reporter Node
tests. Changes to Electron knowledge proof/cache/updater/transport modules and
their tests, shared knowledge fixtures, desktop dependency/install inputs, the
Node pin, or the PR workflow also run the Rust job because its authenticated
route tests execute the real Electron client. Other non-code pull requests
receive a lightweight passing no-op code check.
The full Linux Rust jobs in `pr-ci.yml` and `main-ci.yml` also install frozen
desktop dependencies with pnpm for the real Electron knowledge synchronization,
cache and authenticated-route tests. These jobs use `.nvmrc` host Node and do not
run the Electron native rebuild before Rust tests, preserving `fs-ext`'s host ABI.
The focused Windows inference job and macOS arm64 listener-proof job, as well
as the Linux Rust job, require and execute the exact synthetic direct Ollama
transport-write qualification tests via `scripts/test-ollama-write-admission.sh`.
The route policy preflight pins the reviewed HTTP/1, TLS and proxy-related
package versions and selected features. The fixtures use isolated local
receivers and a deliberately synthetic trust root, not actual model accounts.
Every PR also builds
the documentation site and tests generated-fact filtering. `pr-ci.yml` runs a
`doc-drift` job on every pull request using the same checks as
`scripts/doc-check.sh`; this job is informational and cannot block a merge.

The PR workflow runs the optional local analysis helper's standard-library
tests on Ubuntu and native Windows (Python 3.9) when its scripts or analysis
configuration change. Review diagnostics run when the review scripts or workflow
change. The Windows session-app opener tests run when the opener, its tests,
built-in harness definitions, or Node pin change. Edits to the shared routing
file or PR workflow run all these helper jobs. The local analysis tests check
snapshot/report contracts, locks and credential handling; it does not start a SonarQube stack
or replace the required product checks.

PR CI also exercises the Claude review workflow's inline failure diagnostics
with standard-library Python fixtures. Both review attempts log only bounded,
typed execution metadata; raw prompts, tool output, error text, and execution
files are not published. A numeric HTTP 429 is reported as a rate limit without
assuming a particular account limit. Diagnostics preserve the failed review
status and the existing one-retry bound.
Diagnostics run after a failed action returns; termination of the runner or
the entire job can prevent that final step from running.

## Containerized development environment (optional)

The root `Containerfile` and `compose.yaml` provide an optional Podman/OCI
toolchain for builds, type-checks, lint, and non-rendered tests in `apps/desktop` and
`crates/orkworksd` without host Node, Rust, or Electron installations. It is
an alternative to the native pnpm workflow described in
[`apps/desktop/AGENTS.md`](https://github.com/Rambolarsen/orkworks/blob/main/apps/desktop/AGENTS.md), not a replacement;
the native host workflow and release pipeline remain unchanged. Toolchain
versions are pinned in `rust-toolchain.toml`, `.nvmrc`, and `packageManager`.
The explicit [headless replay fixture](headless-replay.md) has a separate snapshot
image and bounded no-mount runner. It qualifies only its documented engine/profile
checks; native app development and release acceptance remain on the native flow.

Substitute `docker compose` for `podman compose` when using Docker.

`podman compose` requires a compose provider (`podman-compose` or
`docker-compose`); a bare Podman installation does not include one. Without a
provider it fails with `looking up compose provider failed`. Install
`podman-compose` (for example, with `brew install podman-compose`) or configure
Podman to use `docker-compose`.

**CI-tested smoke sequence (hosted Linux Docker):** The [Compose dev smoke workflow](https://github.com/Rambolarsen/orkworks/blob/main/.github/workflows/compose-dev-smoke.yml)
runs on hosted Linux Docker once a week, on manual dispatch, and when a pull
request changes the Compose setup, toolchain/dependency manifests, lockfiles,
patches, or smoke test entry files. Each run creates its own Compose project
with fresh named volumes. Run the same sequence from the repository root with
Podman and set `COMPOSE_PROJECT_NAME` to an unused name to start with empty volumes.

```bash
podman compose build --pull=always dev
podman compose run --rm -T dev bash scripts/toolchain-versions.sh --check-node
podman compose run --rm -T dev pnpm --dir apps/desktop install --frozen-lockfile
podman compose run --rm -T dev pnpm --dir apps/desktop exec tsc --noEmit
podman compose run --rm -T dev node --experimental-strip-types --test apps/desktop/tests/api.test.ts
podman compose run --rm -T -e CARGO_INCREMENTAL=0 -e CARGO_PROFILE_TEST_DEBUG=0 \
  dev cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --test live_paste_transport
podman compose down --volumes
```

With `podman-compose`, pass `--pull=always` before `dev` (`podman compose build --pull dev` fails under `podman-compose 1.6.0` with `invalid choice: 'dev'` because `--pull` parses an optional choice `always|missing|never|newer`). With Docker Compose, use `docker compose build --pull dev`. After one-shot `--rm` runs, `podman compose down --volumes` may print benign `no container ... found` messages while still removing the project's named volumes and network cleanly; `pnpm` inside `/workspace` writes its gitignored cache to `.pnpm-store/` and leaves tracked files unchanged (`git diff --exit-code`).

#### Podman Compose qualification log

Hosted CI validates the Docker path continuously, while the Podman path is qualified on a supported Podman host from empty volumes and re-run whenever `Containerfile`, `compose.yaml`, `.nvmrc`, `rust-toolchain.toml`, the documented smoke sequence, or the `podman` / `podman-compose` provider version changes.

| Date | Commit | Host / VM | Podman & provider | Resolved container toolchain | Outcome |
| --- | --- | --- | --- | --- | --- |
| 2026-12-18 | `f50c46cd` | macOS 27.2.1 (`arm64`), `applehv` Linux `arm64` VM | `podman 6.2.1` (server `5.8.2`), `podman-compose 1.6.0` | `node v22.24.0`, `pnpm 12.18.0`, `rustc 1.100.1`, `cargo 1.100.1` | Passed from empty volumes (`build --pull=always dev`, `--check-node`, `pnpm install --frozen-lockfile`, `tsc --noEmit`, `api.test.ts` 37/37, locked `live_paste_transport` 1 passed / 1 ignored, `down --volumes`, `git diff --exit-code` clean). Uncovered the `podman-compose 1.6.0` `--pull=always` build flag requirement documented above. |
| 2026-12-31 | `f0e657a0` | macOS 27.2.1 (`arm64`), rootless Podman in an `applehv` Linux `arm64` VM | `podman 6.2.1` (server `5.8.2`), `podman-compose 1.6.0` | `node v26.15.1`, `pnpm 12.18.0`, `rustc 1.101.0`, `cargo 1.101.0` | Passed from empty volumes. The image build, Node pin check, frozen desktop install and `tsc --noEmit` passed. All 38 `api.test.ts` tests passed. The locked `live_paste_transport` run passed one test and ignored the native qualification test. After `down --volumes`, no project containers, volumes or network remained and `git status --short` was clean. |

Run the full desktop suite in the native development environment. The rendered
Electron replay fixture uses a dedicated image with Xvfb.
[Headless replay instructions](headless-replay.md)

**Broader optional checks (not run by the Linux Docker smoke job):** For broader Rust checks, reuse the project volumes after installation.

```bash
podman compose run --rm dev cargo build --locked --manifest-path crates/orkworksd/Cargo.toml
podman compose run --rm dev cargo clippy --locked --manifest-path crates/orkworksd/Cargo.toml
podman compose run --rm dev cargo test --locked --manifest-path crates/orkworksd/Cargo.toml
```

`apps/desktop/node_modules`, `crates/orkworksd/target`, and the Cargo registry
use named volumes rather than host bind mounts because Electron and native
dependencies are platform-specific. On Windows, Podman runs in a WSL2 VM;
for bind-mounted paths on NTFS, set `git config core.autocrlf input` so
in-container shell scripts do not receive incompatible line endings.

### Local complexity analysis

An optional, free SonarQube Community Build stack runs through a separate
Podman Compose project. Use the [local analysis runbook](local-sonarqube.md)
for prerequisites, credentials and scan/report commands.
The `simplifying-repo` skill uses its verified snapshots; it is not part of
the hosted weekly audit rotation or the product runtime.

## Windows sidecar file replacement

The Rust sidecar uses the target-specific `windows-sys`
`Win32_Storage_FileSystem` feature only on Windows: `ReplaceFileW` replaces an
expected existing configuration while preserving Windows replacement semantics,
and `MoveFileExW` publishes an expected new file without replacing an existing
one. These operations remain best-effort optimistic concurrency, not portable
compare-and-swap. It adds no dependency to Unix builds.
