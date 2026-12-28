# OrkWorks — Agent Guide

Local-first mission control for AI coding sessions. Peons observe sessions;
Taskmaster recommends next steps. OrkWorks observes and recommends before it
controls; it does not replace the coding tools it integrates with.

## Working approach

Read this guide once, then load only the instructions, spec sections, and source
files relevant to the task. Follow links when their trigger applies; the
[knowledge index](docs/agents/index.md) is a map, not a reading checklist.
Use **pnpm** for all Node.js package management, including desktop and docs.
At session start, load `using-superpowers` when available: the Superpowers
skills are installed without automatic bootstrap hooks. This guide's concrete
skill triggers and preparation sizing take precedence.

If a repo-owned skill is missing from the harness catalog, open its
`skills/<name>/SKILL.md` directly. To populate this checkout's discovery
directories offline, run `node scripts/sync-repo-skills.mjs` from the repo root.
See [repo-level skills](docs/agents/apm.md#repo-level-skills) for setup and checks.
For an explicit request to prepare a fresh-session handover, use
[handing-off-sessions](skills/handing-off-sessions/SKILL.md); it does not grant
launch, task-transfer, or context-management authority.

For implementation requests, start coding once you know the desired outcome,
where to make the change, and how to check it. Use a focused test or small
experiment to answer local questions. Ship working behavior and its tests
in the same PR by default. Split out preparation only when the user asks or
a concrete dependency or approval blocks implementation. Name that blocker
and what would clear it. Respect requests for analysis, docs, or tests alone.

Size preparation to the actual decisions and risks:

| Work | Preparation before implementation |
| --- | --- |
| Routine: clear bugfix, docs/config edit, or bounded adjustment to existing behavior | Inspect the affected flow, state a brief approach and relevant checks, then proceed within the user's authorization. No separate design, written plan, complexity rubric, or repeat approval. |
| Feature with meaningful design choices | Resolve those choices and outline a short plan in chat. Save a plan only when needed for coordination, handoff, or the user's request. |
| Architecture, protocol/schema migration, security-sensitive change, or explicitly gated work | Use a written design and concise implementation plan; reuse approved artifacts. Resolve compatibility, recovery, evidence, and required approvals before dependent implementation. |

Multiple steps or files alone do not require the heavier path. Investigate a
specific uncertainty before escalating; reduce ceremony when evidence resolves
it. Ask when missing information changes scope, behavior, or authorization.
An existing approval remains valid within its scope. Get user approval of a
new or materially changed architecture, migration, or security design before
dependent implementation; one approval of the concrete design is sufficient.
Product-specific approval and capability gates remain binding.

This sizing policy **overrides conflicting skill defaults**, including blanket
design approval, speculative skill loading, mandatory plan files, full code in
plans, and fresh review of unchanged artifacts. Load a skill when its concrete
task/phase trigger applies; reuse already-loaded instructions. Use
`brainstorming` for unresolved design choices, `systematic-debugging` for bugs,
and `test-driven-development` for feature/bugfix code unless the user opts out.
Docs/config-only changes do not require TDD. Use `receiving-code-review` when
responding to feedback and `requesting-code-review` for substantial code work
before PR handoff.

Follow the [writing standard](docs/agents/development-workflow.md#writing-standard)
when drafting or reviewing plans, specs, issues, PRs, reviews, and handovers.
Prefer [Gherkin scenarios](docs/agents/development-workflow.md#behavioral-acceptance-criteria)
for new or changed behavior. Use them to guide implementation and tests, not
as a separate preparation phase.

For written plans, use `writing-plans` under the
[local plan policy](docs/agents/development-workflow.md#plan-complexity-and-quality)
and [reviewing-plans](skills/reviewing-plans/SKILL.md). Review once before
execution or handoff; review revisions only where scope, risks, or acceptance
criteria changed. Plans contain decisions, boundaries, deliverables, and checks;
use links and small contract examples instead of prewriting implementation.

## Task-specific context

For code cleanup, simplification, complexity/duplication reduction, or
repository-health requests (including "more code cleanup" and "simplify the
repo"), load [simplifying-repo](skills/simplifying-repo/SKILL.md) **before
selecting work**. Follow its local SonarQube evidence workflow; if analysis is
unavailable, report the limitation before proceeding with authorized inspection.

Before changing a subsystem, read its canonical instructions:

| Scope | Read |
| --- | --- |
| Desktop | [apps/desktop/AGENTS.md](apps/desktop/AGENTS.md); preserve the `electron/` / `src/` boundary |
| Rust sidecar | [crates/orkworksd/AGENTS.md](crates/orkworksd/AGENTS.md) and `rust-skills` |
| Cross-component | Both scoped guides |
| Runtime, metadata, or integration behavior | Relevant [runtime contracts](docs/agents/runtime-contracts.md), [architecture](docs/agents/architecture.md), and [harness contracts](docs/agents/harness-integration-contracts.md) sections |
| UI behavior or terminology | [Product boundaries](docs/agents/product-boundaries.md) |
| Public docs | [Site maintenance](docs/agents/site-maintenance.md); claims must distinguish source behavior from published installers |
| Agent setup, APM, MCP, or OpenCode | [Agent plugins](docs/agents/apm.md); OpenCode must load root `opencode.json`, use plugins, and verify Superpowers discovery before implementation |

Read the applicable authoritative spec sections **before implementation**.
Follow referenced contracts where they constrain the change; do not read every
spec for every task. Stop if a required authoritative source is missing or
unreadable. Specs define product scope; issues track progress.

| Subject | Authoritative spec |
| --- | --- |
| Product scope, architecture, milestones, non-goals | [MVP](specs/orkworks-mvp.md) |
| Ordinary-session storage and history | [Session storage](specs/session-storage.md); SQLite available in opted-in development and personal builds; signed-release activation pending. Follow the [rollout plan](docs/superpowers/plans/2026-12-22-sqlite-activation.md#10-roll-out) for workspace switches and release gates. |
| Concurrent workspaces | [Multi-workspace](specs/multi-workspace.md); proposed, written-spec review required |
| Native coding-tool voice | [Voice support](specs/native-harness-voice-support.md) |
| Packaging and releases | [Release pipeline](specs/release-pipeline.md) |
| Selected-session plan/spec review | [Session plan review](specs/session-plan-review.md); supersedes [review queue](specs/review-queue.md) |
| Coordination and recommendations | [Taskmaster](specs/taskmaster.md) |
| Signed knowledge and independent analysis | [Taskmaster knowledge](specs/taskmaster-knowledge.md) |

## Scope and authority

Validate assumptions that change scope, target, permissions, or expected
behavior against the task and relevant authoritative sources. Investigate
before deciding. Do not resume, reopen, or modify another session based on
stale metadata or inferred status. Resolve a named or implied PR to a concrete
number/URL before acting using the
[PR reference procedure](docs/agents/development-workflow.md#resolving-a-pr-reference).

Track implementation on the [issue board](https://github.com/Rambolarsen/orkworks/issues).
Before picking work, read the [current priority and scope rules](docs/agents/development-workflow.md#issue-prioritization-and-scope).
If the board is inaccessible, stop rather than guess priorities or close work.
For work outside spec coverage, comment on the issue and request a spec update;
create an issue for untracked work unless it qualifies for the
[routine path](skills/starting-work/SKILL.md#standalone-routine-work).

Reuse successful availability checks within the same agent execution environment;
follow [session availability checks](docs/agents/development-workflow.md#session-availability-checks).
Before GitHub work, use
[troubleshooting-github-connectivity](skills/troubleshooting-github-connectivity/SKILL.md)
to confirm an authorized path to the exact target. A sandbox block or failed
connection is not an authentication failure and leaves remote state unknown — it
never establishes that a remote issue, branch, or pull request is absent. Read
access does not establish write permission, and historical use of another
application capability does not establish current availability or authorization;
preserve existing network and access restrictions. Preview event-subscription
warnings establish neither operation failure nor remote state; rely on actual
exit status and independently verified remote state.

A Git warning that the user-level ignore file is unreadable does not by itself
establish command failure. Check the command's exit status and actual output;
qualify findings that depend on ignore rules (such as untracked/ignored file
classification). Leave user-level Git configuration and access permissions
unchanged without owner authorization.

If the verified diff implements an active Taskmaster recommendation, complete
it through the authenticated sidecar API **before the PR reaches a terminal
state**, following [recommendation tie-off](docs/agents/development-workflow.md#taskmaster-recommendation-tie-off).
Use `working-on-recommendation` when starting from one; never edit
`~/.orkworks/` recommendation files directly.

## Branch and PR workflow

Every change, including docs, uses a branch and PR. Invoke
[starting-work](skills/starting-work/SKILL.md) before editing. Check for
overlap on every task. Publish and recheck a scoped issue claim unless the
routine path applies. Checkout isolation alone cannot establish ownership.
Default to an owned sibling worktree; the primary-checkout exception requires
the skill's residue check and explicit confirmation that it stays unshared. Do
not commit on another owner's branch without authorization. Only the primary
checkout may
hold `main`; never detach or force another worktree to recover it.
When cooperative task-worktree reporting fails, keep actual checkout location,
unsuccessful reporting, and authoritative session binding separate using the
[worktree reporting failure guidance](docs/agents/development-workflow.md#when-worktree-reporting-fails).

One session owns at most one active logical task through its PR's terminal
state or a bounded, explicit handoff. After completion or handoff, a user may
authorize another task in the same session; repeat task preflight and keep
branch/PR ownership separate. After merge, summarize verified work and suggest
evidence-grounded follow-up tasks without starting them. Let the coding tool
manage conversation context. Do not launch another coding harness. For
delegation, apply `orchestrating-task-graphs` and the current lower-cost model
tier first; use explicit task ownership and isolated worktrees for concurrent
writers.
See [branch procedures](docs/agents/development-workflow.md#branch-and-pr-workflow)
for session budgets, review evidence, recovery, and cleanup.

PRs touching `apps/desktop/` or `crates/orkworksd/` require a completed
low-effort code review of the current code diff before merge, recorded in the PR
([review gate](docs/agents/development-workflow.md#review-gate)). A harness's
slash command is optional; if unavailable, use `requesting-code-review`. Escalate
only for documented size/risk conditions; automated reviews do not replace this gate.
Docs-only PRs are exempt. The single-maintainer admin merge path requires
passing required checks and the applicable review gate; no direct-to-main
pushes. Squash by default. Use `babysitting-pull-requests` after opening/adopting
a PR, with the bounded budget and complete comment inventory. Clean up owned
merged worktrees using `bash scripts/finish-pr.sh <PR_NUMBER_OR_URL>`.
If cleanup fails, follow the [worktree cleanup failure procedure](docs/agents/development-workflow.md#when-worktree-cleanup-fails) before retrying.

GitHub rejects approval from the PR author; do not retry `gh pr review --approve`.
Non-maintainers stop at the external approval gate. As maintainer, wait for every required status check to pass,
complete the applicable code review, confirm the head SHA with `python3 scripts/maintainer-override-preflight.py "$repo" "$pr"`,
and merge only that exact head with `gh pr merge <PR_NUMBER> --squash --admin --match-head-commit <HEAD_SHA>`.
This per-PR exception is checked by `scripts/branch-protection-policy-check.sh`.

## Verification and documentation

All Markdown under `docs/` follows the [OKF 0.3 authoring profile](docs/agents/documentation-format.md).
Add new concepts to their directory index; `pnpm --dir docs docs:check` and
the docs build enforce metadata and index coverage, including historical plans.

Use `verification-before-completion` before completion claims, commits, pushes,
and PRs. Run checks appropriate to the changed surface; after code
implementation use `bash scripts/verify-repo.sh`. Required CI routing lives in
[project context](docs/agents/project-context.md#ci-routing).
Run `bash scripts/doc-check.sh` and `bash .claude/hooks/worktree-check.sh` at
close-out. Review warnings against the actual diff; update changed claims or
record why a warning needs no edit. Only clean up branches/worktrees you own.

Keep durable detail in its canonical concept or scoped guide. Change this root
guide when a universal rule or routing entry changes; dependency bumps and new
ADRs alone do not need new root prose. Follow the
[ADR lifecycle](docs/agents/development-workflow.md#architecture-decision-records)
before architecture/stack/protocol implementation. Update domain entities when
session metadata or lifecycle vocabulary changes. Never hand-edit generated
APM assets to establish repository policy.

Troubleshooting is loaded on demand: [Claude hooks](docs/agents/claude-hook-troubleshooting.md),
[Codex API](docs/agents/codex-api-troubleshooting.md),
[Peon timeouts](docs/agents/peon-timeout-troubleshooting.md),
[Peon/model-detection or repeated recommendation noise](docs/agents/peon-model-detection-troubleshooting.md),
and [Serena startup](docs/agents/serena-mcp-startup-troubleshooting.md).
