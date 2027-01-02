---
type: Agent Guide
title: APM and agent plugins
description: APM-managed agent dependencies, generated configuration, and repository skill operations.
tags: [apm, agents, plugins, skills, configuration]
status: stable
---

# APM and Agent Plugins

Dependencies are managed by [APM](https://github.com/microsoft/apm) at the repo root. The root `apm.yml` defines targets (claude, codex, copilot, opencode) and dependencies. Running `apm install` from the repo root populates generated agent assets:

| Path | Contents |
| ---- | -------- |
| `.apm/agents/` | Committed project-owned role source definitions (not generated) |
| `apm_modules/` | Cloned dependency sources (gitignored) |
| `apm.lock.yaml` | Resolved lock file (gitignored) |
| `.agents/skills/` | Skills for all targets (APM external skills plus synced repo-owned skills) |
| `.claude/` | Claude Code hooks + skills (APM external skills plus synced repo-owned skills) |
| `.codex/` | Generated/local Codex hook configuration and adapters (gitignored) |
| `.github/hooks/` | Copilot hooks |
| `.github/skills/` | Copilot workspace skills synced from `skills/` (gitignored) |
| `.opencode/` | OpenCode target |
| `.mcp.json` | Claude Code MCP server config |
| `.vscode/mcp.json` | VS Code MCP server config |
| `.codex/config.toml` | Codex MCP server config (gitignored, local-only) |

The committed `scripts/doc-check.sh` is the harness-neutral doc-diff detector. The committed `scripts/codex-doc-check-stop.sh` adapter wraps that output into valid Stop-hook JSON so Codex can surface the message without rejecting the hook output; the Codex hook configuration and its local adapter entry remain gitignored because OrkWorks installs machine-specific hook entries.

The APM lifecycle in `apm.yml` removes the incompatible Superpowers
`SessionStart` registration from generated Codex hooks and materializes committed
repo-owned skills from `skills/`. Lifecycle commands are trust-gated; on a new
checkout, review the commands before running `apm lifecycle trust` if you want
post-install and post-update scripts to run automatically. A successful no-op
`apm update` can skip post-update; a previously installed checkout may also
predate the sync helper. Neither an up-to-date version nor a successful APM
command proves skill discovery is current.

After installing or updating, check the owned checkout explicitly:

```bash
node scripts/sync-repo-skills.mjs --check
```

If it reports drift, run the two repository helpers directly and recheck:

```bash
bash scripts/repair-codex-session-start-hooks.sh
node scripts/sync-repo-skills.mjs
node scripts/sync-repo-skills.mjs --check
```

This is an offline recovery for generated repo-owned skills, not an update of
external dependency pins. Do not modify another session's shared checkout.

PRs affecting the workspace skill installation surface run the inert local
fixture (`python3 scripts/qualify-workspace-skills.py --lifecycle-only --apm /path/to/apm`)
on macOS and Linux through
[APM compatibility](../../.github/workflows/apm-compatibility.yml). It exercises
the repository's trusted install lifecycle and no-op update recovery without
third-party packages, verifies the committed Claude Stop hooks remain intact,
and refuses automatic SessionStart bootstrap registrations. The standalone
Superpowers fixture separately checks for unexpected generated hook/plugin output
in a pristine project. This is independent of the daily desktop install contract.

For full dependency qualification, run the same script without
`--lifecycle-only`, or manually dispatch APM compatibility on the candidate
branch. It installs the pinned manifest in an isolated home with lifecycle and
bin deployment disabled, checks the external skill paths and APM integrity audit, repairs/syncs the
repository-owned files, and verifies that existing external skill documents are
preserved. A failed full run remains a blocker for the manifest and for local
CLI migration; an inert-fixture pass cannot substitute for it. Require a passing
full-manifest run before closing the dependency maintenance series.

On 2026-12-03, [full qualification with APM 0.39.4](https://github.com/Rambolarsen/orkworks/actions/runs/47208569622)
failed on both Linux and macOS: Superpowers 7.0.0's legacy filename-based hook
routing would broaden execution to an unintended target, and Claude Mem 14.0.1
was blocked by APM's critical hidden-character scan. APM rolled back installation.
The inert lifecycle fixture passed. The Superpowers blocker was resolved by
[#2866](https://github.com/Rambolarsen/orkworks/issues/2866) with standalone
skills. The rejected Claude Mem integration was removed under
[#2869](https://github.com/Rambolarsen/orkworks/issues/2869) and is now retired
(see [Claude Mem](#claude-mem)). Do not disable security checks or force
installation. The full qualification remains an explicit manual gate. No successful local CLI upgrade is claimed by CI evidence.

Both fixtures check files and OpenCode's configured search paths; neither
launches harnesses or establishes native invocation, adherence or plugin
activation.

The [2026-12-04 full qualification](https://github.com/Rambolarsen/orkworks/actions/runs/47398494301)
passed on both platforms with APM 0.39.4 and the qualified pins:
Superpowers 7.0.2 (15), Ponytail 5.3.3 (6), Rust Skills 1.7.0 (1),
Matt Pocock 1.3.2 (3), and Addy Osmani 0.6.19 (2). The 27 distinct external
skills plus 17 repo-owned skills give the verified file-discovery inventory:

| Discovery directory | External | Repo-owned | Total |
| --- | ---: | ---: | ---: |
| `.agents/skills/` | 27 | 17 | 44 |
| `.claude/skills/` | 21 | 17 | 38 |
| `.github/skills/` | 0 | 17 | 17 |

These are workspace file counts, not usage telemetry or proof of native
invocation. The four project-owned role definitions per configured target are
separate from the skill counts. The subsequent [#2865 native qualification](https://github.com/Rambolarsen/orkworks/issues/2865)
verified discovery and explicit skill loading in Claude Code, Codex, Copilot
and OpenCode using isolated native clients and local-only endpoints. Claude
project hooks were suppressed for those probes; automatic startup behavior,
external inference and model adherence were not qualified. The committed Claude
settings retain the repository Stop hooks and unrelated plugin setting, not the
obsolete Addy or Superpowers SessionStart registrations. Root `AGENTS.md` still
routes explicitly to `using-superpowers`. Claude Mem is no longer a planned
workspace dependency. The local developer CLI and its disposable-checkout
installation have been qualified separately (see
[upgrade and rollback](#development-cli-upgrade-and-rollback)).

## Product skill management

The [workspace and personal skills proposal](../../specs/workspace-skills.md)
defines the approved user-facing inventory and qualified APM additions.
See [qualification evidence](../validation/skills-management.md) for the initial
local-only profile and discovery gaps. The rest of this guide describes this
repository's development setup, not a universal installer configuration.

The desktop Skills page includes a collapsed APM configuration section below the
inventory: resolved executable,
CLI version, compatibility, Check again, and an optional absolute executable-path
override stored in desktop settings. Clearing the path restores desktop PATH
discovery; an unavailable override never falls back silently. Saving checks the
selected executable as the current user. Changing selection invalidates pending
installation reviews, including during native confirmation. Local discovery is
available without APM. Reviewed installation remains limited to local standalone
skills targeting Codex when APM exposes the required install options; OrkWorks does not install or upgrade APM.
Status and preview share capability discovery; version is informational. Missing
install options or probe failures disable reviewed adds with a specific reason.
The daily/manual [APM compatibility workflow](../../.github/workflows/apm-compatibility.yml)
and relevant PRs exercise the latest stable source CLI with disposable fixtures.
See [ADR 0105](../adr/0105-apm-capability-compatibility.md) for the accepted
tradeoff: help advertises capabilities; it cannot prove future CLI semantics.

## Dependency freshness report

The [dependency freshness workflow](../../.github/workflows/dependency-freshness.yml)
implements the [reviewed #973 contract](https://github.com/Rambolarsen/orkworks/issues/973#issuecomment-6948481712).
It runs Mondays at 07:41 UTC or manually against `main`, independently of
Taskmaster and the daily APM compatibility qualification. It reports APM ref
changes, desktop advisory findings, and explicit dismissal follow-up conditions.
It does not update dependencies, execute coding agents, or mutate alerts.

The workflow pins [APM 0.39.4](https://github.com/microsoft/apm/releases/tag/v0.39.4) to source commit
`b6aa9f39542eaacf364aca02b2971de65e3062fc`. Before collection, a fresh-checkout
qualification trusts harmless lifecycle markers, then proves `APM_NO_SCRIPTS=1`
prevents their execution during dry-run and leaves files unchanged. APM 0.35.0 was observed executing trusted lifecycle scripts during dry-run;
retain the environment guard and require the qualification for every new pin. PRs changing the sweep or APM
manifest run the fixtures and this qualification without publishing a live audit.
The collector runs `apm update --dry-run --verbose` with a disposable manifest
and isolated APM home, with `APM_NO_SCRIPTS=1` enforced. The report distinguishes proposed ref changes from
retained pins; a missing eligible upstream tag is not evidence of freshness.

The Ponytail standalone skill group is checked separately against the latest
published stable GitHub release and its resolved commit. APM 0.39.4 ignores
lightweight release tags: [the v5.3.3 qualification](https://github.com/Rambolarsen/orkworks/actions/runs/47376310237)
proposed the older annotated v4.2.0 commit, which lacks three of the new skill
paths. The current immutable v5.3.3 pin installs and audits successfully; the
proposed downgrade is not a valid update. The report partitions only the six
explicit Ponytail standalone declarations out of the disposable APM update plan,
retains the filtered manifest and raw release/tag evidence, and compares exact
commit identities without applying any changes. A different published commit is
for manual review, not proof of compatibility. Invalid metadata, mixed pins or
an unavailable release source fail collection; this does not suppress a finding
or permit tag-based automatic updates. Review the exception when APM's resolver
or upstream tag practice changes. All other dependencies retain the guarded APM
dry-run path. Full installation, including Ponytail, remains separately gated.

Desktop collection runs `pnpm with 12.18.0 audit --json` against the committed
lockfile. The [explicit version invocation](https://pnpm.io/cli/with) bypasses
package-manager bootstrapping that can otherwise rewrite the lockfile; no dependency install or native build is required. Resolved pnpm
overrides annotate findings but never suppress them. An audit finding is a
triage item, not a claim that production code is exploitable. Source failures,
malformed output and unexpected file changes fail collection and are reported
separately from advisories. The Actions summary and raw evidence are retained
as artifacts for 30 days. The workflow has read-only repository permissions,
requires no new secrets, and creates no issues or PRs.

The versioned [watch list](../../.github/dependency-review.json) starts empty;
withdrawn alert #79 is historical context, not an active dismissal. Add entries
through a reviewed PR with these fields:

```json
{
  "advisory": "GHSA-aaaa-bbbb-cccc",
  "package": "example",
  "manifest": "apps/desktop/pnpm-lock.yaml",
  "rationale": "Evidence supporting the reviewed disposition",
  "evidence": "https://example.com/review",
  "reviewed_at": "2026-11-17",
  "condition": { "kind": "patched" }
}
```

Use `{"kind":"date","date":"2026-12-01"}` for a dated human review instead.
Patch conditions query public GitHub advisory metadata and distinguish an
available patch, no reported patch, withdrawal and inability to verify.
Watch entries record review reminders and explicit dispositions, not current
GitHub alert status. Matching advisories remain visible with the disposition;
conditions that become due require human review. This initial sweep covers
APM and desktop dependencies; docs and Rust audits remain outside its scope.

Run deterministic fixtures with `python3 scripts/dependency-freshness.test.py`.
Set `ORKWORKS_FRESHNESS_APM` to the absolute pinned APM executable to include
live fresh-checkout qualification. On a clean disposable checkout, run
`python3 scripts/dependency-freshness.py --output /tmp/dependency-freshness`.
The collector exits nonzero for incomplete collection or checkout changes;
advisory findings alone do not fail it.

## Development CLI upgrade and rollback

Upgrade the development CLI separately from the dependency pins in `apm.yml`.
APM 0.37 introduced [lockfile version 4](https://github.com/microsoft/apm/releases/tag/v0.37.0),
which older CLIs cannot read. Coordinate the CLI upgrade across developers and
CI; the repository lockfile and generated assets are local and ignored. Test a
fresh, disposable checkout before upgrading a shared checkout. After installing
0.39.4, run `apm install` (not `apm update`) to re-render sibling-skill links,
then verify `apm --version` and `node scripts/sync-repo-skills.mjs --check`.
Retain the pre-upgrade CLI and its matching local lockfile until qualification is
complete; if rollback is needed, restore that matching pair and regenerate
assets with the unchanged manifest in an owned checkout. Do not use this
procedure to update the desktop user’s APM installation automatically.

On 2026-12-04 the maintainer qualified the Homebrew `apm` 0.39.4 formula
on Apple Silicon with `python3 scripts/qualify-workspace-skills.py --apm
/opt/homebrew/bin/apm` from a disposable checkout at `576f5863`. The isolated
lifecycle/install/update, full 25-dependency install and APM audit (15 checks),
17 repo-owned skills across all three directories, and prior Addy bundle
uninstall/reinstall all passed. No third-party lifecycle scripts or binaries
were activated. The older root-owned `/usr/local/bin/apm` (0.35.0) was retained;
`~/.local/bin/apm` was linked to `/opt/homebrew/bin/apm`. Fresh interactive zsh
resolved 0.39.4. Managed non-interactive shells can still order `/usr/local/bin`
first: check `command -v apm` and `apm --version` in each actual context or
use the qualified executable explicitly. Homebrew reported a Certifi link
collision with pre-existing Python files; those files were not overwritten,
and APM's linkage and full qualification passed. Do not force-link that
unrelated formula.

This does not migrate an existing shared checkout, its lockfile, or its live
harness sessions. Use the matching old CLI/lockfile pair when rolling back;
remove only an owned user-local selection link if it still points to the
qualified Homebrew executable. Native skill discovery and invocation must be
observed in user-started harness sessions; file checks alone are insufficient.

## Superpowers

[obra/superpowers](https://github.com/obra/superpowers) provides the development
methodology. The manifest pins all 15 standalone skill directories at
[v7.0.2](https://github.com/obra/superpowers/releases/tag/v7.0.2), not the root
plugin. APM 0.39.4 refused the old root plugin's filename-based hook routing
because it would widen executable reach to Codex; the new upstream release
still contains generic and Cursor hook manifests. Using the documented APM
subpath packages omits those hooks entirely rather than bypassing the check.

The intended delivery is `.claude/skills` for Claude Code and `.agents/skills`
for Codex, Copilot and OpenCode. The root `AGENTS.md` explicitly routes agents
to `using-superpowers` at session start; automatic Superpowers bootstrap hook
injection is deliberately absent for all four targets. The separate OrkWorks
reporter and other integrations are unchanged. OpenCode uses the configured
skill paths and bare skill IDs, such as `using-superpowers` and `brainstorming`.
Although v7.0.2 includes V2 plugin implementation updates, the repository does
not install or wire it. File-path qualification does not establish native
invocation or adherence.

Relevant PRs run `scripts/qualify-workspace-skills.py --superpowers-only` with
the latest stable APM source CLI, in an isolated home without lifecycle scripts
or bin deployment. This checks the distinct 15 immutable subpaths, deployed
support files and sibling links, absence of Superpowers project hook/plugin
output, APM integrity audit and repo-owned sync. The full manifest gate remains
separate until the other blocked package is resolved.

For existing development checkouts, do not assume a fresh install proves stale
hook cleanup on older installations. Keep the legacy Codex SessionStart repair;
use APM's ownership-aware reconciliation and inspect the previous Superpowers
hook/plugin declarations before starting a harness. Resolve any retained stale
entries explicitly without touching unrelated user configuration. Rollback uses
the previous manifest and matching CLI/lockfile pair in an owned checkout.
Do not force an installation or weaken APM's executable and integrity gates.

## Ponytail

[DietrichGebert/ponytail](https://github.com/DietrichGebert/ponytail) provides
minimalist development guidance. The manifest pins six standalone skill paths
at [v5.3.3](https://github.com/DietrichGebert/ponytail/releases/tag/v5.3.3),
commit `7801d061243d7b753bad0e0b3c057cd250b11755`:

- `ponytail`, `ponytail-help`, `ponytail-review` — minimal solutions, reference
  help and review of changed code (the new review scope is broader than just
  over-engineering).
- `ponytail-audit`, `ponytail-debt`, `ponytail-gain` — explicit whole-repo audit,
  shortcut/debt inventory and upstream benchmark report. These are skill
  invocations, not automatic monitoring or proof of local savings.

All six retain `targets: [copilot, opencode]` in `apm.yml`. APM deploys loose
skills in the shared `.agents/skills` directory; that target declaration is not
an isolation guarantee against other harnesses reading the same directory.
No Claude-specific Ponytail skills, native plugin, bootstrap hooks, automatic
ledger, webhook or band integration are delivered by the new manifest.
Upstream v5.3.3 provides an OpenCode 2 entrypoint, but the repository intentionally
does not install or activate it; the qualified scope is file-path discovery,
not a claim about native invocation. The upstream plugin defines automatic
ledger writes and optional webhook configuration, so switching to the root
plugin would require separate scope review and approval.

Root `AGENTS.md` governs concrete skill triggers, preparation sizing, immutable
pins, pnpm and review/approval gates. Use the skills when relevant; do not follow
`ponytail-help` instructions for automatic plugin updates, global installs or
native commands not delivered by this manifest. `ponytail-review` does not
replace the repository's required code review. Existing developer checkouts
must reconcile any stale APM-owned Ponytail native plugin declarations using
matching lockfile ownership; do not modify unrelated user settings. A rollback
restores the previous manifest and matching CLI/lockfile pair, rather than
force-installing executable plugin content.

The manual full-manifest fixture checks the six immutable skill-only declarations,
exact shared/Claude skill inventories, absence of automatic plugin/hook output,
APM integrity audit and repository-owned sync.

## Claude Mem

[thedotmack/claude-mem](https://github.com/thedotmack/claude-mem) is a persistent
memory integration, **retired from the default APM workspace manifest**. APM
0.39.4 rejected the old v14.0.1 package and independently rejected
[v17.2.2](https://github.com/thedotmack/claude-mem/releases/tag/v17.2.2)
at immutable commit `0f31e4d29772958e7886bfaaf5546d0f0720fa3a` on both macOS and
Linux in [the 2026-12-04 qualification](https://github.com/Rambolarsen/orkworks/actions/runs/47285924302).
The guarded install reported critical hidden-character findings and committed no
installation transaction. This is an integrity-gate result, not a determination
that the package is malicious.

The candidate also expands data handling: its [README at the pinned commit](https://github.com/thedotmack/claude-mem/blob/0f31e4d29772958e7886bfaaf5546d0f0720fa3a/README.md)
describes default screenshot retention and optional cloud sync; the SQLite memory
store and associated data need a separate compatibility, retention and rollback
review before activation. No hooks, memory worker, cloud connection, screenshot
capture, migration or live data access were exercised during qualification.

A source-only [v17.2.4 reassessment](https://github.com/Rambolarsen/orkworks/issues/2914#issuecomment-7435819227)
returned the same eight critical findings and 32 warnings as v17.2.2 with the
unmodified APM content scanner; no candidate installation was attempted.
The owner then chose to retire the dependency rather than continue release
requalification ([#2914](https://github.com/Rambolarsen/orkworks/issues/2914)).
Keep it out of the workspace manifest; reintroduction would require a new
owner decision and independent integrity, capture/data-policy and rollback
qualification. Do not use force to override the scanner.

Manifest removal affects future default workspace installs, not separately
managed plugins or memory stores. Do not automatically uninstall, delete,
migrate or alter user-owned memory data or configuration as part of repository
setup. On an existing checkout, inspect APM-owned stale declarations and
reconcile them only within the owned workspace.

## rust-skills

[leonardomso/rust-skills](https://github.com/leonardomso/rust-skills) is pinned at
[1.7.0](https://github.com/leonardomso/rust-skills/commit/0e94a9e517cb2539bfd30694f5d785f610c27374):
268 rules across 26 categories, with merged duplicate rules, a task-to-category
index and support for Rust 1.100 / edition 2024. Invoke `/rust-skills` for Rust
work under `crates/`. Check the installed `rustc --version` and the affected
crate's edition before applying examples: the observed local toolchain on
2026-12-04 was Rust 1.96.0 and `orkworksd` uses edition 2021. The repository
tracks stable Rust; this skill update does not change the toolchain or edition.
Do not assume APIs or lint advice for newer compilers/editions are available.
Use the installed, pinned `rules/` files rather than falling back to a mutable
upstream branch if a reference is missing.

## mattpocock/skills (pinned subset)

[mattpocock/skills](https://github.com/mattpocock/skills) at
[v1.3.2](https://github.com/mattpocock/skills/releases/tag/v1.3.2) retains exactly
three selected skills in `apm.yml` rather than the entire bundle:

- `improve-codebase-architecture` — scans for deepening opportunities, presents them as a visual HTML report, then hands off to `grilling` for the one picked
- `codebase-design` — shared deep-module vocabulary (module, interface, seam, adapter, leverage, locality) the above skill designs against
- `grilling` — one-question-at-a-time decision-tree interview, used to walk a chosen deepening candidate to a shared understanding before implementation

## addyosmani/agent-skills (pinned subset)

[addyosmani/agent-skills](https://github.com/addyosmani/agent-skills) at
[0.6.19](https://github.com/addyosmani/agent-skills/releases/tag/0.6.19) is pinned
as two standalone skill directories at commit
`57d90c8b288b6d87787e6451f24af6e095ef4488`:

- `context-engineering` — optimizes agent context setup: rules files, project context, and session/task-switch hygiene
- `doubt-driven-development` — subjects non-trivial decisions to a fresh-context adversarial review before they stand

The old 0.6.13 bundle also delivered four review roles. Its `skills:` subset
was not a filter on other primitives. The 0.6.19 root adds an Agent Plugins v1
schema; the [failed root-package qualification](https://github.com/Rambolarsen/orkworks/actions/runs/47372206724)
registered a native Copilot plugin instead of materializing the two selected
loose skills. APM 0.39.4 supports standalone skill directories and individual
`.agent.md` packages, but Addy's upstream agent files are plain `.md` and the
`agents/` directory is not a standalone APM package.

To retain the same four review role IDs and responsibilities without native
plugin delivery, OrkWorks owns the concise source definitions in
`.apm/agents/`. APM renders them for Claude, Codex, Copilot
and OpenCode. These are local adaptations, not byte-identical upstream prompts;
the owner session controls dispatch, scope and any test implementation.
Security review is defensive and review roles do not launch another harness,
commit, push or merge. The additional upstream accessibility role is not
part of the selected scope. Maintain the local definitions as source rather
than editing generated target files. They do not replace required PR review.

Existing checkouts need an ownership transition, not just a new manifest:
a direct reinstall rendered the local roles but left the prior dependency's
claims in the audit ledger. In a clean, owned checkout using the matching APM
0.39.4 CLI, back up the prior manifest and local lockfile and inspect any local
role/skill edits. While the old 0.6.13 declaration is still present, run
`apm uninstall addyosmani/agent-skills` (with package lifecycle commands
reviewed or disabled). Then adopt the committed new manifest and role sources,
run `apm install` and `apm audit --ci`, and check repository skill sync.
Do not run uninstall against another session's checkout, discard local edits,
hand-edit the ledger, or force overwrite. In CI use `--no-frozen` only for the
intentional manifest change, not as an integrity-check bypass.

The full-manifest qualification checks exact external skill names, the Rust
rule index, Matt Pocock support files, Addy's skill-local shared references,
and exactly four rendered roles per target. It also verifies the isolated
uninstall-and-reinstall transition, audits the result and checks for absence
of automatic plugin/hook output. Native role/skill invocation and adherence
are not established by these tests.

## MCP servers

MCP servers are declared in `apm.yml` under `dependencies.mcp` and materialized per-client by `apm install` — not by hand-editing `.mcp.json`, `.vscode/mcp.json`, `.codex/config.toml` (gitignored, local-only), or `opencode.json`'s `mcp` key directly. None are currently declared.

## Repo-level skills

The `skills/` directory is the canonical committed source for repo-level agent skills. These follow the Agent Skills standard: each skill is a directory with a `SKILL.md` file using YAML frontmatter and a markdown body.

Because `.claude/skills/`, `.agents/skills/`, and `.github/skills/` are gitignored, run `node scripts/sync-repo-skills.mjs` (automatically triggered by `apm.yml` `post-install`/`post-update` when lifecycle commands are trusted, and fast/offline in freshly created sibling worktrees) to copy every repo-owned skill from `skills/` into those three discovery directories as real files (not symlinks, preserving Windows portability and Codex symlink-denial boundaries), rewriting relative Markdown links that leave the skill directory so repository references still resolve from the deeper target path. Managed entries are tracked per target in `.orkworks-repo-skills.json` so unrelated APM skills stay untouched, removed repo skills are pruned, legacy symlinks pointing directly to `skills/<name>` are migrated to real copies, and unmanaged name collisions fail closed before modifying any target. Use `node scripts/sync-repo-skills.mjs --check` for read-only drift verification.

Skill creation guidance (`writing-skills`) is supplied by the APM-pinned `obra/superpowers/skills/writing-skills` dependency rather than duplicated under `skills/`.

| Skill | Description |
| ----- | ----------- |
| `starting-work` | Branch/worktree setup and per-checkout workflow for new code changes |
| `using-orkworks` | Discover source CLI commands, check current session access and report a selected worktree |
| `handing-off-sessions` | User-requested compact continuation notes with evidence and ownership checks (no automatic launch or context management) |
| `cutting-release` | Version bump, tag push, CI monitoring, and release verification workflow |
| `adding-harness` | Checklist for adding or changing a harness adapter |
| `working-on-recommendation` | Resolves a Taskmaster recommendation, scopes the work, and reports verified completion |
| `reviewing-plans` | Delivery complexity assessment and scope, simplicity, clarity, and verification checks before plan handoff |
| `reviewing-maintainability` | On-demand diff review for needless indirection, complexity, dependencies, and recurring fixes |
| `diagnosing-harness-upgrades` | Isolates executable, capability and approval changes after a coding tool update |
| `troubleshooting-github-connectivity` | Separates stale RTK output, network failures, and GitHub authentication errors |
| `clean-ddd-hexagonal` | Backend domain and dependency boundary decisions; not routine CRUD |
| `surfacing-blind-spots` | Planning checkpoint, end-of-session self-critique, and quality-improvement audit for investigated quality risks |
| `babysitting-pull-requests` | Repo-owned post-PR workflow for complete comment, CI, and review-state inventories |
| `auditing-test-honesty` | Finds passing tests that would survive the bug they're named after |
| `walking-failure-paths` | Traces external failures (files, processes, ports) through the code to the user-visible outcome |
| `grooming-the-board` | Board/code/spec consistency sweep: duplicates, done-but-open issues, stranded branches, doc drift |
| `auditing-signal-vs-noise` | UI truthfulness audit of the situational-awareness surfaces against their metadata sources |
| `consulting-the-brain` | Routes agent-readiness analysis/verification/improvement work through the owner's external "brain" knowledge repo (`Rambolarsen/brain`) instead of re-deriving it |
| `simplifying-repo` | Validates current repository evidence and investigates behavior-preserving reductions using local SonarQube |
| `orchestrating-task-graphs` | Multi-agent task-graph orchestration: fake-edge test before fan-out, separate diverse verifiers, one owned merge |

The five audit skills (`surfacing-blind-spots` plus the four above) share the guardrail filter and issue format defined in `skills/surfacing-blind-spots/` and rotate weekly via `.github/workflows/quality-audit.yml`.

### Repository workflow overrides

Root `AGENTS.md` governs preparation size and overrides heavier defaults in
installed skills. Load skills for concrete task/phase triggers and reuse
already-loaded context. Routine work proceeds after a brief approach within
the user's authorization. Written plans follow the
[local plan policy](development-workflow.md#plan-complexity-and-quality),
including concise artifacts, one review before execution/handoff, and no
mandatory full implementation code. Use the repo-owned
[reviewing-plans](https://github.com/Rambolarsen/orkworks/blob/main/skills/reviewing-plans/SKILL.md) for that review.
Approved scope does not need repeated approval; specific product gates remain
binding.

Keep these overrides in committed repository instructions and owned skills.
Do not edit external/generated `.agents/skills/` copies; `apm install` replaces
them. Instruction delivery follows the
[harness entry points](harness-instruction-coverage.md); this is policy, not
proof that a harness complied at runtime.

### Anthropic Agent Skills (standard)

[anthropics/skills](https://github.com/anthropics/skills) — reference implementation of the Agent Skills standard. Defines the `SKILL.md` format (YAML frontmatter with `name` + `description`, markdown body). OpenCode has native built-in skill discovery from `.opencode/skills/`, `~/.config/opencode/skills/`, and Claude-compatible paths.

## Update triggers

Update this file when:

- `apm.yml` changes (new targets, new plugins, removed plugins)
- `opencode.json` changes (new plugin paths or configuration)
- A new APM plugin is added or removed
- Generated path layout changes after `apm install`
- A new agent target is added (codex, copilot, gemini, etc.)

## OpenCode requirement

OpenCode must load the project-level `opencode.json` at the repo root. Start OpenCode with the repo root as the project, for example:

```bash
opencode /Users/froomiebot/workspace/orkworks
```

Do not use `--pure` for development work in this repo; it disables external plugins. The root `opencode.json` exposes both `.agents/skills` and committed repo skills from `skills/`. Superpowers and Ponytail are deliberately skill-only; no framework bootstrap or native plugin is wired by the APM manifest — see the corresponding sections above.

Before OpenCode implementation work, verify that the skill tool lists Superpowers skills such as `using-superpowers` and `brainstorming`. If they are missing, stop, run `apm install` from the repo root, restart OpenCode from the repo root, and verify again before editing code.

## Task-specific skill routing

Use `adding-harness` before harness adapter changes; preserve its launch,
resume, identity, voice, capacity, generated-command fixture, and readiness
checks. Use `working-on-recommendation` when work starts from a Taskmaster
recommendation. Use `orchestrating-task-graphs` before planning or dispatching
multi-agent work, and `babysitting-pull-requests` after opening/adopting a PR.
Use `surfacing-blind-spots` for high-risk planning, relevant close-out risks,
or a requested quality audit; routine work needs no separate planning ritual.
Use `consulting-the-brain` when the owner requests analysis through the brain
knowledge repo. Use `simplifying-repo` for requested repository validation and
behavior-preserving complexity reductions; see [local analysis](local-sonarqube.md).
Before GitHub work, use `troubleshooting-github-connectivity` to establish the
authorized target access path.
