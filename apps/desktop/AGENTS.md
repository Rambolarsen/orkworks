# Desktop App Instructions

Read the root [`AGENTS.md`](../../AGENTS.md) first. These instructions apply before changing anything under `apps/desktop/`.

## Package manager and validation

The root [`AGENTS.md`](../../AGENTS.md) owns the repository-wide pnpm-only rule.

```bash
# Install pnpm if missing
npm install -g corepack   # Node 25+ no longer bundles corepack
corepack enable
corepack prepare pnpm@12.18.0 --activate

# Install dependencies
pnpm install --frozen-lockfile

# Run Vite + Electron; this builds and auto-launches the Rust sidecar
pnpm dev

# The same with SQLite session storage. Needed for a workspace moved to SQLite:
# plain `pnpm dev` builds a sidecar that refuses to open it.
pnpm dev:sqlite

# Dev server port: defaults to 5173 and fails loudly when it is taken
# (strictPort). When another checkout already holds 5173 — for example while
# UI-verifying a change from a sibling worktree — run this checkout on its own
# port; the resolved URL is passed to Electron either way. Invalid values fall
# back to 5173:
ORKWORKS_DEV_PORT=5273 pnpm dev

# Build Electron and package a host-architecture release artifact
pnpm build
pnpm package:release

# Build the Rust sidecar through the desktop package
pnpm build:rust

# Native ABI repair regression (run separately; restores host Node ABI)
pnpm test:native

# Type-check and test
pnpm typecheck
pnpm test
node --experimental-strip-types --test tests/api.test.ts
```

Run these commands from `apps/desktop/`. Linux desktop tests require Xvfb
(`xvfb-run`) when no display is available; the Electron layout test starts its
own virtual display. GitHub-hosted Ubuntu runners include Xvfb.

Shell fixture failures include the captured child stdout/stderr, subprocess
PID/status/signal and progress markers for startup, renderer operations and
shutdown. A marker records the start of an operation; combine it with the
process outcome when diagnosing a timeout. The existing deadlines still apply.

## Rendered Usage panel

From the repository root in Bash or Git Bash, give the Settings scenario its own
artifact directory so repeated runs keep separate evidence.

```bash
ORKWORKS_REPLAY_ARTIFACT_DIR="$(mktemp -d)" pnpm --dir apps/desktop exec node --experimental-strip-types --test --test-name-pattern='fixed shell: app-settings-keyboard$' tests/applicationShell.test.mjs
```

The hidden Electron window opens Settings > Coding tools and activates Refresh
with Space. The test checks a synthetic Codex five-hour window at 75% remaining,
its reset and last-checked times, and an unavailable GitHub Copilot row. A
second refresh checks that the previous Codex allowance disappears.

Look in the printed directory for `settings-usage.png`, `settings-usage.json`
and `subprocess.log`. An assertion failure also attempts a `failure` PNG/JSON
pair. Startup failures or timeouts may leave only the log. Without the variable
the same assertions run without saving snapshots.

This exercises the renderer without locating desktop windows or querying live
accounts. It does not verify native focus, packaged builds or provider access.
Linux without a display uses the runner's Xvfb path.

## Rendered historical replay fixture

From the repository root, run the existing Electron runner's replay scenario:

```bash
ORKWORKS_REPLAY_ARTIFACT_DIR="$(mktemp -d)" \
  pnpm --dir apps/desktop exec node --experimental-strip-types --test --test-name-pattern='fixed shell: app-review-replay tests/applicationShell.test.mjs
```

It exercises the real App, HistoricalTerminal, xterm DOM rendering and resize
observers with synthetic ended-session output (120 × 40), backend/bridge and
WebSocket responses. It checks recorded rows and wrapping, content-box bounds
when resized, and recovery after an initially hidden mount. This does not run
a sidecar/PTY or qualify packaged/native-platform behavior.

The runner uses a temporary Electron profile and removes its fixture directory.
The command above keeps PNG/JSON snapshots and the subprocess log in the printed
directory. Remove it after reviewing the evidence. Without `ORKWORKS_REPLAY_ARTIFACT_DIR`,
the runner deletes generated replay output on success and keeps it on assertion failure.
An assertion failure also attempts a `failure` snapshot. A subprocess timeout or
startup failure may leave only its log. Linux without DISPLAY uses the runner's
existing Xvfb path and test-only `--no-sandbox`; this command does not establish
a supported container image or change the production sandbox policy.

For the separate no-host-display container snapshot, use
`bash scripts/headless-replay.sh --engine podman` from the repository root.
It requires host Bash/Python 3.9+/Git and an already reachable engine, not host
Node/Electron. Read the [headless fixture guide](../../docs/agents/headless-replay.md)
for supported-profile evidence, frozen image preparation, artifacts, resource
limits, caller ownership and exact-CID cleanup. This does not qualify the
ordinary dev Compose bind mounts or production sidecar/PTY flows.

## OrkLore development preview

Run `pnpm --dir apps/desktop dev` from the repository root and open
**Settings → Sharing demo**. Leaving the demo resets the simulated choices.
Production builds omit the demo. **Settings → Privacy** is separate and
stores local interest for the open Git workspace. Never use this preference
to authorize measurement or transmission.

In development, use **Settings → Privacy → Start sample trial** with a
connected workspace. Add sample completions to exercise local counts.
**Stop and clear** or leaving Privacy resets the trial. The trial uses
invented reports and never changes the workspace interest preference.

The [session trial](../../docs/adr/0173-orklore-session-trial.md) is
disabled even in normal development builds. Use the synthetic
`app-settings-keyboard` scenario and `sessionTrialBridge.test.ts` for
its controls and stream lifecycle. Only this separate trial survives
closing Settings. Do not enable it for real activity.

Open **Compare sample Taskmaster reports** for the
[reported workflow example](../../scripts/orklore/README.md#check-the-desktop-example).
Only aggregate counts enter the demo. The offline comparison test needs the
repository's Node version and Python 3.9 or newer.

Alternatively, open `apps/desktop/tests/fixtures/orklorePreview.html` directly in a browser.
Open **Learn more** for `atlas-cli` to see the [historical first-attempt example](../../scripts/orklore/README.md#measure-executed-checks-locally).
The page embeds the aggregate counts. The offline measurement test compares
them with a fresh run. Other demo workspaces use illustrative counts.
It runs without a server, sidecar or real repository. Reload to reset the
simulation. Run `node --test tests/orklorePreview.test.mjs` from the desktop
directory to exercise the page in an isolated Electron window.

To test local choices across process restarts, run
`pnpm --dir apps/desktop preview:orklore` from the repository root, close
the window and run it again. The dedicated OrkWorks OrkLore Demo profile
remembers each fictional workspace’s opt-in across restarts for the same
sharing scope. Earlier unversioned opt-ins require a new review. Use **Reset
demo choices** to clear the saved decisions. No sidecar or workspace is
opened. Run `node --test tests/orkloreRestart.test.mjs`
in the desktop directory for the isolated restart regression.

## Isolated workflow preview

Run `pnpm --dir apps/desktop preview:workflow` from the repository root to inspect
synthetic hierarchy scenarios without Electron, a sidecar or a coding tool. The
loopback-only preview defaults to port 5276; set
`ORKWORKS_WORKFLOW_PREVIEW_PORT` for another strict port (0 chooses an available
port). Stop with Ctrl+C. The preview is an explicit development entry, excluded
from the production renderer bundle. It does not qualify orchestration or change
ordinary-session behavior. See the
[approved preview plan](../../docs/superpowers/plans/2026-10-26-hierarchy-ui-preview.md).

Choose **Codex research** and use **Next** or the step selector to
inspect one parent and one research child. Switch **Event order** to compare
report first with readiness first. The [Rust test](../../crates/orkworksd/src/taskmaster/orchestration/challenge/tests/workflow.rs)
checks both [synthetic sequences](../../docs/validation/fixtures/research-file-workflow.json)
against fresh files. The controls only navigate the fixture. They cannot
approve a plan, start a child or finish a run.

## Electron and renderer boundary

`electron/` (Electron main process) and `src/` (renderer) must never import from each other. They use separate TypeScript configs and separate `rootDir` settings. A cross-boundary import that creates stray compiled artifacts or requires a `rootDir` change is a design error, not a configuration problem.

IPC contract types shared across the boundary must be defined independently in both directories. This duplication is intentional: each side owns its copy. Update both copies whenever the contract changes.

Do not change `rootDir` in `tsconfig.node.json` or `tsconfig.json` to accommodate a new import. Reconsider the dependency direction instead.

## Settings coding-tool toggle confirmation

Flipping an integration-capable coding tool's Settings toggle off→on immediately persists the merged active-tool selection and reconciles only that tool's integration group (`enableHarnessIntegrationImmediate`); a coding tool without an integration binding stays draft until Save. When that reconcile plans an install or repair, it shows the native OS confirmation dialog — listing the mutation it is about to perform — at toggle time, not at the later modal-wide Save click; when no mutation is planned (integration already healthy, unsupported, or its status lookup failed) no dialog appears. This is intentional, not a regression; do not change or document it as deferred to Save. Flipping on→off remains draft-only; its cleanup mutation still waits for Save.

## Architecture references

Read [`docs/agents/architecture.md`](../../docs/agents/architecture.md) for the Electron-main, preload, renderer, sidecar, and panel-layout boundaries. For cross-component work, also read [`crates/orkworksd/AGENTS.md`](../../crates/orkworksd/AGENTS.md).
 tests/applicationShell.test.mjs
```

It exercises the real App, HistoricalTerminal, xterm DOM rendering and resize
observers with synthetic ended-session output (120 × 40), backend/bridge and
WebSocket responses. It checks recorded rows and wrapping, content-box bounds
when resized, and recovery after an initially hidden mount. This does not run
a sidecar/PTY or qualify packaged/native-platform behavior.

The runner uses a temporary Electron profile and removes its fixture directory.
Replay PNG/JSON snapshots and the subprocess log remain in the printed temporary
artifact directory; set `ORKWORKS_REPLAY_ARTIFACT_DIR` to choose another location.
An assertion failure also attempts a `failure` snapshot. A subprocess timeout or
startup failure may leave only its log. Linux without DISPLAY uses the runner's
existing Xvfb path and test-only `--no-sandbox`; this command does not establish
a supported container image or change the production sandbox policy.

For the separate no-host-display container snapshot, use
`bash scripts/headless-replay.sh --engine podman` from the repository root.
It requires host Bash/Python 3.9+/Git and an already reachable engine, not host
Node/Electron. Read the [headless fixture guide](../../docs/agents/headless-replay.md)
for supported-profile evidence, frozen image preparation, artifacts, resource
limits, caller ownership and exact-CID cleanup. This does not qualify the
ordinary dev Compose bind mounts or production sidecar/PTY flows.

## OrkLore development preview

Run `pnpm --dir apps/desktop dev` from the repository root and open
**Settings → Sharing demo**. Leaving the demo resets the simulated choices.
Production builds omit the demo. **Settings → Privacy** is separate and
stores local interest for the open Git workspace. Never use this preference
to authorize measurement or transmission.

In development, use **Settings → Privacy → Start sample trial** with a
connected workspace. Add sample completions to exercise local counts.
**Stop and clear** or leaving Privacy resets the trial. The trial uses
invented reports and never changes the workspace interest preference.

The [session trial](../../docs/adr/0173-orklore-session-trial.md) is
disabled even in normal development builds. Use the synthetic
`app-settings-keyboard` scenario and `sessionTrialBridge.test.ts` for
its controls and stream lifecycle. Only this separate trial survives
closing Settings. Do not enable it for real activity.

Open **Compare sample Taskmaster reports** for the
[reported workflow example](../../scripts/orklore/README.md#check-the-desktop-example).
Only aggregate counts enter the demo. The offline comparison test needs the
repository's Node version and Python 3.9 or newer.

Alternatively, open `apps/desktop/tests/fixtures/orklorePreview.html` directly in a browser.
Open **Learn more** for `atlas-cli` to see the [historical first-attempt example](../../scripts/orklore/README.md#measure-executed-checks-locally).
The page embeds the aggregate counts. The offline measurement test compares
them with a fresh run. Other demo workspaces use illustrative counts.
It runs without a server, sidecar or real repository. Reload to reset the
simulation. Run `node --test tests/orklorePreview.test.mjs` from the desktop
directory to exercise the page in an isolated Electron window.

To test local choices across process restarts, run
`pnpm --dir apps/desktop preview:orklore` from the repository root, close
the window and run it again. The dedicated OrkWorks OrkLore Demo profile
remembers each fictional workspace’s opt-in across restarts for the same
sharing scope. Earlier unversioned opt-ins require a new review. Use **Reset
demo choices** to clear the saved decisions. No sidecar or workspace is
opened. Run `node --test tests/orkloreRestart.test.mjs`
in the desktop directory for the isolated restart regression.

## Isolated workflow preview

Run `pnpm --dir apps/desktop preview:workflow` from the repository root to inspect
synthetic hierarchy scenarios without Electron, a sidecar or a coding tool. The
loopback-only preview defaults to port 5276; set
`ORKWORKS_WORKFLOW_PREVIEW_PORT` for another strict port (0 chooses an available
port). Stop with Ctrl+C. The preview is an explicit development entry, excluded
from the production renderer bundle. It does not qualify orchestration or change
ordinary-session behavior. See the
[approved preview plan](../../docs/superpowers/plans/2026-10-26-hierarchy-ui-preview.md).

Choose **Codex research** and use **Next** or the step selector to
inspect one parent and one research child. Switch **Event order** to compare
report first with readiness first. The [Rust test](../../crates/orkworksd/src/taskmaster/orchestration/challenge/tests/workflow.rs)
checks both [synthetic sequences](../../docs/validation/fixtures/research-file-workflow.json)
against fresh files. The controls only navigate the fixture. They cannot
approve a plan, start a child or finish a run.

## Electron and renderer boundary

`electron/` (Electron main process) and `src/` (renderer) must never import from each other. They use separate TypeScript configs and separate `rootDir` settings. A cross-boundary import that creates stray compiled artifacts or requires a `rootDir` change is a design error, not a configuration problem.

IPC contract types shared across the boundary must be defined independently in both directories. This duplication is intentional: each side owns its copy. Update both copies whenever the contract changes.

Do not change `rootDir` in `tsconfig.node.json` or `tsconfig.json` to accommodate a new import. Reconsider the dependency direction instead.

## Settings coding-tool toggle confirmation

Flipping an integration-capable coding tool's Settings toggle off→on immediately persists the merged active-tool selection and reconciles only that tool's integration group (`enableHarnessIntegrationImmediate`); a coding tool without an integration binding stays draft until Save. When that reconcile plans an install or repair, it shows the native OS confirmation dialog — listing the mutation it is about to perform — at toggle time, not at the later modal-wide Save click; when no mutation is planned (integration already healthy, unsupported, or its status lookup failed) no dialog appears. This is intentional, not a regression; do not change or document it as deferred to Save. Flipping on→off remains draft-only; its cleanup mutation still waits for Save.

## Architecture references

Read [`docs/agents/architecture.md`](../../docs/agents/architecture.md) for the Electron-main, preload, renderer, sidecar, and panel-layout boundaries. For cross-component work, also read [`crates/orkworksd/AGENTS.md`](../../crates/orkworksd/AGENTS.md).
