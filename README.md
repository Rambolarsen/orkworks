# orkwork

**New here?** [Explore orkwork](https://rambolarsen.github.io/orkworks/) or
[get started](https://rambolarsen.github.io/orkworks/docs/user/getting-started).
The public site refreshes coding-tool and release facts automatically;
[site maintenance](docs/agents/site-maintenance.md) describes publishing and
reviewed documentation updates.

Local-first mission control for AI coding sessions. Peons observe individual sessions; Taskmaster recommends what should happen next across harnesses, models, reviews, capacity, and Git context. orkwork observes and recommends before it controls — it does not replace Claude Code, Codex, OpenCode, GitHub Copilot CLI, or Antigravity CLI.

**Documentation:** https://rambolarsen.github.io/orkworks/

Repository documentation is an [OKF 0.3 knowledge bundle](docs/index.md).
The [authoring profile](docs/agents/documentation-format.md) and automated checks
keep guides, decisions, plans, and design history in that format.

## State

APM project bootstrapped — agent skills, hooks, and plugins are installed via [APM](https://github.com/microsoft/apm) at the repo root. M1 (Electron app shell + Rust sidecar scaffold) is implemented, and the alpha release pipeline now packages desktop artifacts through GitHub Actions + electron-builder. Subsequent milestones are tracked as GitHub issues. The standalone Capacity dashboard is deferred. orkwork shows detected usage limits on sessions. The [planned coding tool allowance overview](specs/orkworks-mvp.md#coding-tool-allowance-overview) adds on-demand refresh in Settings.

## Architecture

Harness integration orchestration uses a typed Rust application module; HTTP
handlers retain parsing and protocol mapping. See the
[application boundary in ADR 0030](docs/adr/0030-integration-lock-check-await-helper.md#amendment--application-ownership-2026-10-10)
and [Rust module reference](docs/agents/architecture.md).

Current source builds use Codex's existing terminal program-status signal for
best-effort attention once the running UI emits it. Manual prompts show Needs
You; automatic approval review remains Working. Explicit user/agent waits stay
protected. No hook reinstall or extra observer is needed; non-emitting Codex
versions retain the earlier hook behavior. See [ADR 0093](docs/adr/0093-codex-terminal-program-status.md).

Current source builds also offer [temporary Codex hook diagnostics](docs/user/coding-tools.md)
under **Session info** with debug metadata enabled. These checks compare
hook fields in memory and have no authority to change attention.

The separately gated [Codex native approval attention design](docs/superpowers/specs/2026-10-03-codex-native-approval-status-design.md)
uses a runtime-owned native server and passive observer with a two-second grace.
The serial payload gate for [#690](https://github.com/Rambolarsen/orkworks/issues/690)
and written review have passed; implementation was approved on 2026-10-05.
[ADR 0076](docs/adr/0076-codex-owned-native-approval-observer.md) is accepted,
while production signal/configuration/platform gates remain open. The shipping
version/platform table stays empty and direct launch remains in use. Native
clearing also requires the supported metadata-writer contract in
[#761](https://github.com/Rambolarsen/orkworks/issues/761). Native startup and
the installed diagnostic additionally require an owned-listener contract
before bearer delivery; [#763](https://github.com/Rambolarsen/orkworks/issues/763)
tracks that prerequisite.

The proposed [ordinary-child orchestration extension](specs/taskmaster.md#proposed-ordinary-child-orchestration-extension)
lets a UI-created parent coordinate exactly approved plans through ordinary
child sessions in the existing workspace sidecar. Independent chains use
separate approved worktrees; edits remain for manual integration. The same
parent can prepare an execution proposal after research, but execution needs
its own exact approval. Research-only work can finish without execution;
sequential worktree reuse keeps one active child per worktree. Orchestration
never commits, merges, transfers code or
automatically cleans up worktrees.

This is not implemented. [ADR 0077](docs/adr/0077-taskmaster-orchestrated-child-sessions.md)
and [#610 scope alignment](docs/superpowers/specs/2026-10-04-taskmaster-orchestration-scope-design.md)
record the accepted scope. Detailed contracts, exact coding-tool
permission/content-delivery evidence and scoped execution-plan approval are
still required. The old confined-runner design is historical; the replacement
does not claim OS confinement or crash-surviving process ownership. Existing
ordinary Taskmaster approvals and one selected terminal remain unchanged.
Repository identity across worktrees is accepted by
[ADR 0080](docs/adr/0080-repository-identity-across-worktrees.md); the separate
[#810 registry substrate](https://github.com/Rambolarsen/orkworks/issues/810)
and its platform evidence remain gated. It does not activate orchestration.

[ADR 0163](docs/adr/0163-native-delegation.md) defines how Taskmaster can
select native subagents for same-tool research in an offline model.
The first research trial still requires an ordinary child session. No coding
tool has qualified for native Taskmaster assignments.

Background CLI inference owns its process tree for bounded cleanup, using Unix
process groups and Windows Job objects. See [ADR 0055](docs/adr/0055-json-taskmaster-inference-adapters.md)
for the transport contract; native Windows desktop validation remains tracked in
[issue #525](https://github.com/Rambolarsen/orkworks/issues/525).

The source desktop uses a fixed React/CSS Grid shell with Sessions, Terminal,
and one optional inspector, following [ADR 0078](docs/adr/0078-fixed-desktop-shell-and-central-navigation.md)
and [ADR 0082](docs/adr/0082-react-grid-desktop-shell.md). The fixed right inspector
overlies the main view with slight transparency until pinned; pinning reserves
space at full opacity, per [ADR 0083](docs/adr/0083-inspector-overlay-and-pin.md).
Recommendations opens in the main view at every width, with Back/Escape return
to the previous view, per [ADR 0084](docs/adr/0084-recommendations-main-view.md).
Other utility pages replace Terminal at narrower widths without ending its session. Review and Actions
navigation remain follow-up work under [#755](https://github.com/Rambolarsen/orkworks/issues/755).
This describes source behavior, not the contents of published installers.

Current source displays the latest branch design/specification and implementation
plan as two shared document steps, with Git-assisted discovery and explicit user
pins. This is a document viewer; the coding workflow owns approvals and gates.
See [ADR 0102](docs/adr/0102-branch-document-association.md).

The accepted [brain-informed Taskmaster design](specs/taskmaster-knowledge.md)
adds independently updated reference knowledge, a separate analysis model, and
user-controlled background discovery; implementation is tracked in
[issue #503](https://github.com/Rambolarsen/orkworks/issues/503).
Taskmaster's CLI analysis must reuse existing coding-tool logins without changing
Peon's selection. Background availability depends on a recommendation profile
in the shared provider layer, not a separate Taskmaster provider list. Codex and
Claude Code profiles check CLI compatibility before sending context and honor
administrator-managed policies, including required hooks and managed routing
([ADR 0054](docs/adr/0054-taskmaster-honors-managed-cli-policy.md)).

```text
orkworks/
├─ apps/desktop/          # Electron + React/TypeScript + CSS Grid + xterm.js desktop UI
├─ crates/orkworksd/      # Rust sidecar (Axum HTTP/WS, PTY via portable-pty)
├─ docs/
│  ├─ adr/                # Architecture Decision Records
│  └─ agents/             # Agent-facing knowledge bundle and concepts
├─ skills/                # Repo-level agent skills
└─ specs/                 # Authoritative product specs
```

- Electron launches Rust sidecar; UI talks to it over localhost HTTP/WebSocket
- `nodeIntegration: false`, `contextIsolation: true`
- Desktop UI uses fixed, resizable Sessions, Terminal, and inspector regions
- The retained Review component renders Markdown via `react-markdown`/`remark-gfm`; its new shell destination is deferred to #780
- Current source builds create agent sessions in the main pane, also used for empty workspaces, with a selected coding tool, optional model override, and optional initial prompt; harness definitions resolve from embedded built-ins plus sparse versioned overrides in `~/.orkworks/harnesses.json`
- New-session image context supports screenshot paste, file drop, and **Attach images**, with previews and removal. Current source builds support Codex 0.163.0 and newer, Antigravity CLI (`agy`) 1.5.25 and newer, Claude Code (`claude`) 2.1.332 and newer, and OpenCode 2 (`opencode`) 2.4.5 and newer on macOS arm64, and on Windows x64 with fixed local NTFS storage support stable native Codex 0.172.0 and newer, stable native Antigravity CLI (`agy.exe`) 1.5.20 and newer, and stable native Claude Code (`claude.exe`) 2.1.332 and newer, subject to the installed CLI capability check. Already-running terminal sessions in current source builds also accept dragged local files and pasted clipboard images across all coding tools and shells. [Session attachment requirements](docs/user/sessions.md).
- Antigravity CLI is the supported Google coding tool (`agy`); retired Gemini CLI records and settings remain readable for compatibility but cannot start new sessions. Current source preserves Antigravity attention during Peon summaries and idle detection; native Needs You is enabled for built-in stable CLI 1.5.16+ launches, exact resumes, and `--continue` resumes on macOS arm64 with limited coverage ([ADR 0120](docs/adr/0120-antigravity-native-terminal-attention.md)).
- Enter a new task directly in a live terminal and let the coding tool manage conversation context. Current source builds keep session renaming in Details and offer a continuation prompt for idle sessions that you can copy and submit yourself. See [the session guide](docs/user/sessions.md#start-another-task-in-the-same-session).
- Current source builds organize sessions as Active, Closed, or Archived with an orthogonal **Favorites** protection flag, close-first row actions, and Settings-controlled staged retention (`Active (idle)` with advance warning → `Archived` → `Deleted`); see [the session guide](docs/user/sessions.md#close-archive-favorite-or-delete-a-session), [ADR 0088](docs/adr/0088-session-archive-state.md), and [ADR 0124](docs/adr/0124-staged-session-retention-and-favorites.md).
- Session labels are stable topics, re-seeded only after a harness-declared fresh-conversation command; delayed old-topic inference cannot overwrite the reset placeholder (ADR 0040)
- The installation remembers canonical workspace paths in path-only history; the last path is a startup hint, while repo-local session restore remains scoped to the one workspace adopted by that instance
- The Electron main process owns app-level settings in `userData`, including canonical default hotkeys and persisted hotkeys that drive native menu accelerators
- Session details show read-only `Coding tool`, `Model provider`, `Model`, and `Provider state` for the selected session. Peon uses the explicitly applied provider and model from Settings; it does not fall back to another provider (see [ADR 0044](docs/adr/0044-peon-provider-first-selection.md)).
- ADR 0023 defines the target runtime lifecycle as `creating → alive → stopping → dead`, with live attention only while a session is alive. The current implementation retains the earlier lifecycle vocabulary until that migration lands (see [ADR 0023](docs/adr/0023-simplified-session-lifecycle.md))
- Lifecycle transitions remain metadata-driven; the previously unwired domain aggregate was removed, with a future typed state-machine tracked in [issue #181](https://github.com/Rambolarsen/orkworks/issues/181) (see [ADR 0021](docs/adr/0021-session-lifecycle-phases.md)).
- PTY lifetime is owned by the Rust sidecar session runtime rather than by a renderer WebSocket; active work survives terminal detach while `orkworksd` stays alive (see [ADR 0022](docs/adr/0022-session-runtime-owned-pty-lifetime.md))
- See [ADR 0074](docs/adr/0074-accumulate-alternate-buffer-trackpad-input.md) for live terminal trackpad accumulation and the retained version-scoped xterm wheel patch.
- Each independent instance owns at most one sidecar, which takes an exclusive OS lease on its workspace metadata directory before loading or reconciling sessions; another owner receives a conflict instead of being inspected or terminated (see [ADR 0052](docs/adr/0052-single-writer-workspace-lease.md) and [ADR 0060](docs/adr/0060-independent-workspace-instances.md))
- Resumed PTY runtimes carry an internal generation so delayed callbacks from a retired runtime cannot alter its replacement (see [ADR 0041](docs/adr/0041-session-runtime-generation-ownership.md))
- Raw terminal replay is bounded to the newest 1,000 lines and 1 MiB; dead sessions display that saved output read-only, while accepted session summaries are retained as durable checkpoints (see [ADR 0024](docs/adr/0024-bounded-terminal-replay-durable-summary-checkpoints.md)). (design, not yet implemented — see issue #313) A current-summary snapshot (`summary`/`summarySource`/`summaryConfidence`/`summaryObservedAt`) is planned to replace that checkpoint log, with durable workflow-friction evidence recorded separately as `WorkflowObservation`s for Taskmaster (see [ADR 0042](docs/adr/0042-workflow-observations-replace-summary-checkpoints.md))
- The retained session plan/spec Review component and explicit review-prompt API remain defined by [ADR 0025](docs/adr/0025-authenticated-session-plan-handoff.md) and [ADR 0034](docs/adr/0034-user-approved-session-review-prompt.md). Current source builds expose no Review tab, plan-opening controls, or terminal plan links until [#780](https://github.com/Rambolarsen/orkworks/issues/780) supplies the destination; published installers may retain the earlier Review tab.
- Harness capabilities and workspace integration status resolve from one immutable registry; custom JSON controls declarative capabilities while a sidecar-owned allowlisted compatibility profile may preserve an existing compiled binding during duplication; Settings exposes revision-aware custom/override editing without exposing hook or profile authority to editable JSON, and the existing Electron-main confirmation boundary still owns integration mutations (see [ADR 0026](docs/adr/0026-resolved-harness-capability-registry.md))
- Harness version-probe results use bounded TTL caching with generation-aware invalidation; integration actions still revalidate identity after a probe (see [ADR 0028](docs/adr/0028-generation-aware-harness-version-probe-cache.md))
- Codex sessions capture their native session ID through the generated/local six-event hook bundle (`SessionStart`, `UserPromptSubmit`, `PermissionRequest`, capture-only `PreToolUse` and `PostToolUse`, and `Stop`), enabling exact resume and deterministic turn attention. Any owned event can provide the first ID if `SessionStart` was missed; replacing it still requires a recorded `/clear` and an authenticated root `SessionStart`. Internal Codex CLI subagents remain under their parent orkwork session and get no separate orkwork ID. Resume requires the exact thread's saved local rollout; orkwork never falls back to the latest conversation. `SessionStart` itself remains identity-only; `UserPromptSubmit` reports `working`, `PermissionRequest` reports `waiting_for_input`, and `Stop` reports `idle` for the matching live session until terminal program status activates. After activation, terminal status replaces attention hooks; identity reporting continues. `PreToolUse` and `PostToolUse` capture bounded, redacted diagnostic records only and do not change attention behavior. The capture-only events change the bundle fingerprint, so users re-approve through `/hooks` after the integration updates (see [ADR 0051](docs/adr/0051-codex-deterministic-attention-hooks.md) and [ADR 0068](docs/adr/0068-codex-subagents-share-owning-session-identity.md))
- Codex launch and exact resume use `--no-daemon` when the configured CLI advertises it, keeping each session's reporting environment independent of Codex's shared background server. Existing sessions need relaunch after this change (see [ADR 0072](docs/adr/0072-codex-session-process-isolation.md)).
- Harness hook configuration is machine-local and gitignored. orkwork installs its reporter entries into each coding tool's workspace-local configuration, while the shared `scripts/doc-check.sh` source remains committed and harness-neutral.
- Plan/spec path reporting uses a dedicated path-only sidecar route (`POST /sessions/:id/plan-path`) that canonicalizes the file and stores its workspace-relative form without changing session attention, superseding terminal-text inference when a harness reports a canonical file path; Codex remains on the conservative terminal fallback because its hook payload provides patch text (see [ADR 0037](docs/adr/0037-hook-reported-plan-paths.md))
- Claude Code's owned integration installs a synchronous `PostToolUse` `Write|Edit` hook whose shared reporter passes `--report-plan-path`, forwarding the hook payload's `tool_input.file_path` to `/sessions/:id/plan-path` and skipping the generic attention + harness-session POSTs. `ToolHookContract::reports_plan_path` declares the opt-in so the framework stays open to non-Claude harnesses (see [ADR 0038](docs/adr/0038-claude-plan-path-post-tool-use-hook.md))
- Session `label` (title) carries `labelSource` provenance: Peon and authenticated Codex native names may refine automatic labels, while explicit user labels win; it remains decoupled from the turn-by-turn summary/checkpoint log (see [ADR 0063](docs/adr/0063-codex-native-session-labels.md))
- Coding agents can record immutable `WorkflowObservation` evidence (repetition, obstacle, missing context, assumption, correction, workaround, or verification gap) through the authenticated `POST /sessions/:id/workflow-observations` route, gated by a per-session `ORKWORKS_REPORT_TOKEN` capability generated from OS randomness at session start/resume and never persisted, logged, or serialized. Peon-inferred recording and Taskmaster's dismiss-only `improve_workflow` correlation are also implemented; the separate current-summary migration remains pending (see [ADR 0042](docs/adr/0042-workflow-observations-replace-summary-checkpoints.md))
- Current source builds let the agent explicitly report its task worktree through the authenticated metadata helper. Details and Changes prefer that durable binding over harness-reported, process and launch directories, and identify the source. A missing reported worktree is unavailable rather than silently reverting to `main`; reporting does not change launch/resume CWD. Commands in another checkout do not automatically move the binding. See [ADR 0094](docs/adr/0094-explicit-session-worktree-binding.md). Details also shows uncommitted file and added/removed line counts, including staged edits and non-ignored new files; these are shared worktree totals, not per-agent authorship.
- Taskmaster consumes Peon reports and workspace context to propose the next session or user action; current source builds include reviewed, signed reference knowledge for **Analyze now**, **Assess workflow**, and background Brain inference, with independent durable-proof verification and an eligible offline starter. Assess workflow uses bounded repository-led discovery and one optional evidence follow-up through the selected model, returning a grounded next step, an explained no-proposal report, or a failure when strict validation rejects output. The [selected-model synthetic quality threshold](docs/validation/repository-assessment-runtime.md) passes with independently adjudicated proposals; this does not guarantee usefulness for arbitrary repositories or future model behavior. New analysis outcomes distinguish created, suppressed, and cached results. Older installers may retain the closed gate. Deterministic observation recommendations and Fix with AI remain available independently. Current source builds automatically load built-in Codex and Ollama model suggestions in Settings, offer a model dropdown and draft default while preserving custom IDs, and support manual refresh, and the Recommendations and Settings surfaces show the selected workspace's analysis run state separately from provider readiness (see [ADR 0071](docs/adr/0071-taskmaster-model-refresh-and-run-status.md))
- Taskmaster Fix with AI carries a stable recommendation ID into the active session; the agent can inspect the recommendation through the local sidecar and report verified completion through its session-scoped capability (see [ADR 0050](docs/adr/0050-taskmaster-recommendation-aware-agent-handoff.md))
- Taskmaster can audit its own observation-cited recommendation backlog on request (**Run audit** in the Recommendations panel, or `POST /taskmaster/audit/recommendations`): one `cleanup` card lists proposed exact-family recommendations that no longer qualify for their evidence (under-eligible, probable noise, duplicates, or stale) and, once you approve it with **Run cleanup**, dismisses those in one atomic batch — every entry still requires explicit approval, and changed entries are skipped rather than forced (see the "Recommendation audit" section of `specs/taskmaster.md`)
- PTY handles only text I/O; voice (native harness) bypasses PTY entirely

## Metadata protocol

From a trusted source checkout, run `python3 scripts/orkworks status --json`
inside a session with the supported metadata protocol. Use `session show` or
`metadata get` for scoped reads. Explicit `worktree report --path .` retains
its separate eligibility and changes the session's worktree binding.
See [ADR 0175](docs/adr/0175-scoped-agent-access.md) for fields and exit codes.

All metadata lives under `~/.orkworks/` (see [ADR 0018](docs/adr/0018-global-metadata-store.md)). Per-workspace data is keyed by a hash of the workspace path:

- `~/.orkworks/workspaces/<hash>/sessions/<id>.json` — session state
- `~/.orkworks/workspaces/<hash>/events/<id>.ndjson` — append-only event log with durable, exact consecutive-deduplicated summary checkpoints and accepted provenance
- `~/.orkworks/workspaces/<hash>/events/<id>.terminal` — recent raw terminal replay, bounded on append to the newest 1,000 lines and 1 MiB; existing oversized dormant files remain unchanged until their next append
- `~/.orkworks/workspaces/<hash>/events/<id>.terminal-size` — the PTY's `cols`x`rows`, used to render dead-session terminal replay at its recorded size instead of the current panel width. Written authoritatively at the moment a session reaches a terminal status (`killed`/`ended`/`error`), and best-effort on every live resize so a daemon restart mid-session still leaves a usable last-known size for orphan reconciliation. Absent for sessions that ended before this file existed, and for sessions whose in-memory runtime handle was already gone at the terminal-status transition — both cases fall back to fit-to-container replay. See [ADR 0046](docs/adr/0046-live-resize-persistence-for-terminal-size-sidecar.md).
- `~/.orkworks/workspaces/<hash>/workflow-observations/<session-id>.ndjson` and `.../sequence` — bounded (1,000 records/2 MiB per session), sequenced, immutable workflow-friction evidence recorded through one shared module from authenticated agent reports and Peon inference. See [ADR 0042](docs/adr/0042-workflow-observations-replace-summary-checkpoints.md); the separate current-summary migration remains pending under issue #313.
- `~/.orkworks/workspaces/<hash>/capacity/<id>.json` — capacity per model/harness
- `~/.orkworks/workspaces/<hash>/recommendations/<id>.json` — Taskmaster recommendation state and history
- `~/.orkworks/workspaces/<hash>/workspace.json` — workspace memory, including the last active session
- `~/.orkworks/workspaces/<hash>/.sidecar.lock` — retained lock file whose OS advisory lock identifies the sidecar currently owning workspace metadata (see [ADR 0052](docs/adr/0052-single-writer-workspace-lease.md))
- `~/.orkworks/workspaces/<hash>/codex-hook-observation.json` — last observed Codex hook fingerprint; the Settings status becomes active only when it matches the installed hook definition
- `~/.orkworks/harnesses.json` — version-3 global harness definitions, sparse overrides, and sidecar-owned compatibility-profile assignments; harness mutations use an opaque document revision for optimistic concurrency
- `~/.orkworks/hook-scripts/` — stable copies of harness reporter scripts, so installed hooks survive app updates and packaging path changes
- Priority: user > agent > peon > backend_inference > process > unknown > debug (see [ADR 0005](docs/adr/0005-metadata-source-priority.md))
- Current session records expose the canonical `creating → alive → stopping → dead` lifecycle. Only alive sessions have attention: `working`, `idle`, `needs_you`, `blocked`, `failed`, or `capped`.
- Peon reads terminal output and writes inferred metadata; Peon itself never types into terminals. The two explicit, user-confirmed exceptions that do are the session-plan review prompt ([ADR 0034](docs/adr/0034-user-approved-session-review-prompt.md)) and Taskmaster's `improve_workflow` "Fix with AI" accept action, which sends a generated fix prompt into the user's active session through the same mechanism ([ADR 0048](docs/adr/0048-improve-workflow-accept-sends-fix-prompt-to-active-session.md))
- Harnesses can write deterministic attention signals at `agent` priority via `POST /sessions/:id/attention`; generic workspace integration installation is explicit and user-confirmed only ([ADR 0026](docs/adr/0026-resolved-harness-capability-registry.md))
- `GET /sessions/:id/summary-log` returns checkpoints in append order as `{entries: [{timestamp, summary, source, confidence}]}`; `confidence` is nullable and missing data returns `{entries: []}`. Current source builds show these checkpoints under **Activity** in the Details session menu, alongside **Plan**, **Changes**, and collapsed **Session info**. Activity is distinct from the session's `label` (title), which carries provenance and is not this turn-by-turn activity log (see [ADR 0063](docs/adr/0063-codex-native-session-labels.md))
- Taskmaster v1 proposes passive `improve_workflow` and `cleanup` recommendations plus Brain-backed workflow analysis and assessments; every recommendation action requires explicit user approval (automatic ordinary-session transition/launch producers under #66/#67/#68/#69 were retired in favor of in-session coding-agent skills and GitHub PR review). (design, not yet implemented — see issue #313) A current-summary snapshot (`summary`, `summarySource`, `summaryConfidence`, `summaryObservedAt`) is planned to become the selected session's live situation headline, replacing the "Task history" checkpoint list and its `summary-log` route, alongside an `improve_workflow` Taskmaster recommendation correlated from `WorkflowObservation` evidence, which can be dismissed or explicitly accepted to send a generated fix prompt into the user's active session (see [ADR 0042](docs/adr/0042-workflow-observations-replace-summary-checkpoints.md), [ADR 0048](docs/adr/0048-improve-workflow-accept-sends-fix-prompt-to-active-session.md))

## Harness configuration

Settings keeps the existing Coding tools list, enable/disable controls,
detection, command-path editing, grouped integration status, confirmation, and
active-tool Save action. Its in-place editor adds three flows: a sparse JSON
override for a built-in, a complete JSON definition for a custom tool, and a
server-backed duplicate preview that does not persist or install anything until
the user saves. Compatibility profiles, native session signals, integrations,
hook paths, and reporter commands are read-only derived state.

The sidecar validates the editable document authoritatively. The renderer also
rejects oversized, duplicate-key, unknown-field, invalid-capability, and
unsupported-placeholder drafts locally with field paths and line/column parse
diagnostics. Saves, profile removal, reset, and deletion include
`expectedRevision`; a concurrent edit returns `409` and leaves the user's draft
in place. A custom command-path change uses the complete-definition update so
unrelated custom settings are preserved. Deleting an active custom tool is
rejected until it is disabled and the active Coding tools selection is saved.

The configuration API is `GET/POST /harnesses`, `POST
/harnesses/:id/duplicate`, `POST /harnesses/:id/remove-profile`, and
`PUT/DELETE /harnesses/:id`. Shared integration operations remain grouped by
adapter/target and continue through Electron main, so a shared Copilot hook is
kept while any active compatible Coding tool still consumes it. Harness-backed
model providers are projected from the resolved registry and retain independent
settings for custom tools.

## Setup

```bash
# from the repo root
apm install
```

## Build and release

Desktop builds include the native `fs-ext` workspace-history lock and rebuild it
for Electron. Native build tools are required. After building, run
`pnpm rebuild fs-ext` in `apps/desktop` before running the Node test suite.

The source wiring for stable-tag releases and daily `main` prereleases is
implemented in `.github/workflows/release.yml` and
`apps/desktop/electron-builder.yml`. The operator setup and external
credential boundary are documented in the [signed release runbook](docs/agents/release-signing.md).
This does not claim that a trusted signed release is ready until the protected
GitHub `release` environment is provisioned and a real native run passes.

```bash
# frontend + Electron build
cd apps/desktop && pnpm build

# Rust sidecar
cd apps/desktop && pnpm build:rust

# package a host-arch desktop artifact locally
cd apps/desktop && pnpm package:release
```

One unsigned alpha, `v0.3.0-alpha.1`, is approved outside the signed path. Its
[separate workflow](.github/workflows/unsigned-alpha.yml) only creates a draft;
see [ADR 0159](docs/adr/0159-unsigned-alpha.md).

Stable GitHub Releases are tag-driven: pushing a protected `vX.Y.Z` tag runs
`.github/workflows/release.yml`. The same workflow runs a serialized nightly
path from `main` at 03:23 UTC and by manual dispatch. An unchanged source exits
during preparation; stable releases and eligible nightly runs build:

- macOS arm64 on `macos-latest`
- Windows x64 on `windows-latest`

After credentials are provisioned, the workflow is intended to produce signed
macOS DMG and ZIP artifacts plus a signed Windows NSIS installer. Stable builds
stage `latest-mac.yml`/`latest.yml`; nightlies use isolated
`nightly-mac.yml`/`nightly.yml`. Both include blockmaps and `SHA256SUMS.txt`. Each
platform must pass packaged-artifact verification and native signature checks
before upload; the Windows job additionally runs the installer smoke test.
The stable publish job creates a draft GitHub Release after both platforms
pass. The nightly job uses an immutable source tag, uploads to a draft, verifies
the complete remote asset set, and only then publishes a prerelease. Nightly
tag/release writes require a repository-scoped GitHub App in the protected
`release` environment. Hosted release verification requires that configuration.

The Windows release job also silently installs and uninstalls its NSIS artifact
in a temporary directory, checking the installed executable, Rust sidecar, and
harness hook scripts before the artifact can be uploaded. The smoke test refuses
to start when an OrkWorks uninstall entry is already registered in either the
per-user or per-machine Windows uninstall registry data; if post-install
verification fails, it leaves the installation directory in place for diagnosis.

Normal pull requests use `.github/workflows/pr-ci.yml`. That workflow routes by changed surface:

- `apps/desktop/**` runs desktop type-check, tests, and build
- `crates/orkworksd/**` runs Rust tests
- PRs that touch neither surface get a lightweight passing no-op check for status clarity
- Agent code review (native `/code-review` or the `requesting-code-review` skill) defaults to lightweight effort; escalate to medium effort or higher only for bigger/riskier changes such as architecture/runtime, concurrency/lifecycle, protocol/schema/migration, security-sensitive work, or unusually large diffs

A third workflow, `.github/workflows/quality-audit.yml`, runs weekly on a schedule: it rotates through the audit skills in `skills/` (blind spots, test honesty, failure paths, board grooming, UI signal integrity) and files scoped quality issues. It authenticates with a Claude Pro/Max subscription via the `CLAUDE_CODE_OAUTH_TOKEN` repo secret (generate with `claude setup-token`; API-key alternative documented in the workflow header) and can be run manually from the Actions tab with a specific skill.

## Containerized dev environment (optional)

A Podman/OCI toolchain container lets you build, type-check, and test orkwork without installing Node, Rust, or the Electron toolchain on the host. It's an **alternative** to the native pnpm flow above, not a replacement — GUI runs still use the native flow (see [issue #80](https://github.com/Rambolarsen/orkworks/issues/80) Tier 2). Toolchain versions are pinned in `rust-toolchain.toml`, `.nvmrc`, and `packageManager` so the container and host agree.

Requires only Podman (or Docker) — no host Node/Rust install. Substitute `docker compose` for `podman compose` if you use Docker.

Follow the maintained, CI-tested Compose setup and smoke sequence in [Containerized development environment](docs/agents/project-context.md#containerized-development-environment-optional) (validated on hosted Linux Docker by `.github/workflows/compose-dev-smoke.yml`, alongside broader optional Rust checks).

`apps/desktop/node_modules` and `crates/orkworksd/target` live in **named volumes**, never bind-mounted from the host — Electron and native deps are platform-specific, so host and container caches must stay separate. Removing the volumes (`podman compose down -v`) forces a clean reinstall/rebuild.

**Windows:** Podman runs inside a `podman machine` (WSL2) VM, so bind-mounting the source tree from an NTFS path incurs a filesystem-perf penalty; keeping the repo on the Linux/WSL2 side is faster. Set `git config core.autocrlf input` (or use a `.gitattributes` `* text=auto`) so CRLF line endings from Windows checkouts don't break shell scripts inside the Linux container.

The Rust sidecar has one Windows-only dependency feature (`windows-sys` / `Win32_Storage_FileSystem`) so durable configuration writes use `ReplaceFileW` for an expected existing file and non-replacing `MoveFileExW` for an expected new file. This narrows external-edit races but is not portable compare-and-swap; Unix builds do not include the dependency.

## Peon configuration

Peon runs in the Rust sidecar as a background task. After a session's terminal goes quiet, Peon asks a model provider to classify the recent output and writes the result to `~/.orkworks/workspaces/<hash>/sessions/<id>.json`. User input into the terminal also resets this debounce window — typing counts as activity. While an inference is in flight for a session, a second one is not launched for the same session. Sessions quiet past `PEON_IDLE_TIMEOUT` are marked idle by timer, without an LLM call.

Which provider performs Peon inference is selected explicitly in the app's Settings. Selecting a provider verifies it before loading its models; the user then chooses a verified model or enters a manual model override, applies the selection, and saves it. Peon uses only that applied provider/model pair and does not fall back to another provider (see [ADR 0044](docs/adr/0044-peon-provider-first-selection.md)).

The observation loop itself is tuned via environment variables on `orkworksd`:

| Variable | Default | Purpose |
| -------- | ------- | ------- |
| `PEON_ENABLED` | `true` | Set to `false`/`0` to disable Peon entirely |
| `PEON_INTERVAL` | `5` | Seconds between Peon scan cycles |
| `PEON_IDLE_TIMEOUT` | `15` | Seconds of terminal silence before a session is marked idle by timer |
| `PEON_MAX_LINES` | `200` | Ring-buffer size of terminal lines fed to inference |

(`PEON_HARNESS`, `PEON_HARNESS_ARGS_JSON`, `PEON_MODEL`, and `PEON_TIMEOUT` are legacy — still parsed, but session inference no longer uses them.)

## Agent plugins

Managed via APM in `apm.yml` at the repo root. Running `apm install` from the repo root populates skills and hooks for all configured targets (claude, codex, copilot, opencode).

Development agents follow [`AGENTS.md`](AGENTS.md): read task-relevant context, use skills when their concrete phase applies, and size preparation to the change. Clear routine work proceeds after a brief approach; written designs and concise plans are reserved for meaningful design choices, coordination, handoff, and high-risk work. The root file routes subsystem work: read [`apps/desktop/AGENTS.md`](apps/desktop/AGENTS.md) before desktop changes, [`crates/orkworksd/AGENTS.md`](crates/orkworksd/AGENTS.md) before sidecar changes, and both for cross-component work.

OpenCode must be started from the repo root, or with the repo root as the project path, so it loads the project `opencode.json`:

```bash
opencode /Users/froomiebot/workspace/orkworks
```

| Plugin | Description |
| ------ | ----------- |
| [obra/superpowers](https://github.com/obra/superpowers) | Agentic skills framework & methodology |
| [DietrichGebert/ponytail](https://github.com/DietrichGebert/ponytail) | YAGNI-minimalist ruleset |
| [leonardomso/rust-skills](https://github.com/leonardomso/rust-skills) | Rust coding rules for work under `crates/` |

Claude Mem has been retired from the default workspace manifest; it is not an
orkwork dependency. See the [APM guide](docs/agents/apm.md#claude-mem).

## MCP servers

This repo manages project-scoped MCP server configuration through `apm.yml`, not by hand-editing per-client config files. None are currently declared; add entries under `apm.yml`'s `dependencies.mcp` and run `apm install` from the repo root to materialize client-specific config.

## Workspace and personal skill management

Current source builds include **Skills** in the left sidebar, below Recommendations, with separate Workspace and
Personal inventories, source paths, search and coding-tool filtering. The initial
APM add profile supports local standalone skills for Codex in either scope;
remote or broader packages show an explained terminal fallback. See the
[skill management contract](specs/workspace-skills.md) and
[qualification limits](docs/validation/skills-management.md). This does not claim
that published installers already include the feature.

Plugins, Local skills and their groups start collapsed. Below the inventory,
expand **APM configuration** to see APM's resolved executable, version and install
compatibility based on the required options, without an exact-version allowlist.
Automated fixtures check the latest stable APM release daily.
An optional executable-path override handles desktop PATH differences;
clearing it restores automatic detection. APM is installed and upgraded separately.

## Repo skills

The `skills/` directory contains repo-level agent skills that are committed with the project. These follow the [Agent Skills standard](https://agentskills.io/specification) — each skill is a directory with a `SKILL.md` file (YAML frontmatter + markdown body).

| Skill | Description |
| ----- | ----------- |
| [simplifying-repo](skills/simplifying-repo/SKILL.md) | Validates current source and investigates measured reductions with local SonarQube |
| [starting-work](skills/starting-work/SKILL.md) | Branch/worktree setup and per-checkout workflow for new code changes |
| [cutting-release](skills/cutting-release/SKILL.md) | Version bump, tag push, CI monitoring, and release verification workflow |
| [adding-harness](skills/adding-harness/SKILL.md) | Checklist for adding or changing a harness adapter (launch, resume, session ID capture, voice, capacity) |
| [writing-skills](skills/writing-skills/SKILL.md) | TDD-based skill creation following the Agent Skills standard |
| [clean-ddd-hexagonal](skills/clean-ddd-hexagonal/SKILL.md) | Clean Architecture + DDD + Hexagonal patterns, language-agnostic |
| [surfacing-blind-spots](skills/surfacing-blind-spots/SKILL.md) | Planning checkpoint, close-out, and quality-improvement audit workflow for investigated uncertainties and project blind spots |
| [babysitting-pull-requests](skills/babysitting-pull-requests/SKILL.md) | Keeps open PRs moving through complete comment, CI, and review-state inventories |
| [auditing-test-honesty](skills/auditing-test-honesty/SKILL.md) | Audits whether tests actually pin the behavior their names claim |
| [walking-failure-paths](skills/walking-failure-paths/SKILL.md) | Traces external failures (files, processes, ports) through code to the user-visible outcome |
| [grooming-the-board](skills/grooming-the-board/SKILL.md) | Sweeps for board/code/spec drift — duplicates, done-but-open issues, stranded branches, doc drift |
| [auditing-signal-vs-noise](skills/auditing-signal-vs-noise/SKILL.md) | Audits UI truthfulness of situational-awareness surfaces against their metadata sources |
| [consulting-the-brain](skills/consulting-the-brain/SKILL.md) | Routes agent-readiness analysis/improvement work through the owner's external "brain" knowledge repo |
| [orchestrating-task-graphs](skills/orchestrating-task-graphs/SKILL.md) | Multi-agent task-graph orchestration: fake-edge test before fan-out, separate diverse verifiers, one owned merge |
| [troubleshooting-github-connectivity](skills/troubleshooting-github-connectivity/SKILL.md) | Separates stale CLI output, network reachability, authentication, and permission failures |

## Issue board

[https://github.com/Rambolarsen/orkworks/issues](https://github.com/Rambolarsen/orkworks/issues)

- Prefer issues that restore or stabilize current functionality before starting new milestone feature work.
- Treat user-visible bugs, regressions, failing tests, and correctness or data-integrity bugs as stabilization work.
- When no meaningful stabilization work is open, pick from the lowest incomplete milestone and work forward in milestone order.
- If both a bugfix and a feature slice are plausible, break ties in favor of current usability and data correctness.

## Key naming

| Term | Meaning |
| ---- | ------- |
| `orkwork` | Desktop mission-control product (all-lowercase) |
| `orklore` | Research and verification-sharing product family member (all-lowercase) |
| `orkworksd` | Rust backend sidecar (internal identifier retained) |
| Peon | Low-cost session/repo metadata observer |
| Taskmaster | Workspace-level next-step coordinator |
| `.orkworks/` | Global metadata directory under `~/.orkworks/` |

User-facing UI says `Coding tool` for CLI coding applications. Internal code and metadata continue to use `harness` for that integration abstraction. `Model provider` is reserved for inference services and local inference runtimes.

Session metadata and session API payloads now accept canonical `harnessId`, `modelProviderId`, and `modelId` fields while remaining compatible with legacy `harness`, `providerId`, and `model` records during the migration window.

## Specs

- [Independent workspace instances](specs/multi-workspace.md) — proposed design for installation-scoped path history and one-workspace instances; not implemented
- `specs/orkworks-mvp.md` — full product scope, architecture, milestones, non-goals
- `specs/native-harness-voice-support.md` — voice support design
- `specs/release-pipeline.md` — alpha desktop packaging and GitHub Releases workflow
- `specs/review-queue.md` — superseded repo-local review inbox proposal
- `specs/session-plan-review.md` — selected-session plan/spec review and explicit review prompt handoff
- `specs/taskmaster.md` — cross-session coordination and next-step recommendations

### Local complexity analysis

For free, local SonarQube analysis through Podman, see the
[setup and scan runbook](docs/agents/local-sonarqube.md). Agents can use
[the simplification skill](skills/simplifying-repo/SKILL.md) to investigate
behavior-preserving reductions against verified before/after evidence.
