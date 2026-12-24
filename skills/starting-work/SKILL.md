---
name: starting-work
description: Use when starting a new piece of work in OrkWorks — picks the right branching strategy (main vs branch vs worktree), creates the working environment, and primes the per-checkout setup so parallel agents do not collide.
---

# Starting Work

## Overview

Use this skill before editing. Skip it for discussion and read-only work.
Check task ownership first, then choose an isolated checkout.

## Session scope and supported handoff

One coding session owns at most one active logical task from its prompt
through its PR reaching a terminal state (merged or closed) or an explicit
handoff — a task is not complete just because it opened a PR. A session may
keep checking its own PR (CI, comments, reviews) rather than handing off
immediately. Let the coding tool manage conversation context; a completed
task does not require a fresh conversation.

Bound that self-babysitting so it never runs unattended waiting on human
review: use `ScheduleWakeup` on a spaced cadence (20-30 minutes) up to a
2-hour wall-clock budget measured from when the PR opened. If the PR has not
reached a terminal state when that budget expires, stop automatic check-ins
and report the handoff point. The user may explicitly authorize a finite
continuation in the same session or hand the PR to another session.

When another session explicitly adopts an already-open PR, start a new bounded
2-hour babysit budget at adoption rather than inheriting the prior session's
elapsed time. A same-session continuation requires explicit finite user
authorization; do not reset the budget merely because a new turn begins.
Still require ownership or explicit authorization before modifying the PR
branch, and preserve the PR's shared feedback-cycle budget.

For tasks expected to touch desktop or Rust code, choose a
[review route](../../docs/agents/development-workflow.md#check-native-review-availability)
during task preflight. If a native `/code-review` command is unavailable or
unconfirmed, plan on `requesting-code-review` instead of waiting.

Do not launch another coding harness from an active session. The user may
start a separate remote Codex session for review only; it must not edit, commit,
or push. Give it the PR and current code head, and have it return a completed
review result that identifies the reviewed code SHA, effort,
findings, and dispositions. Record or link that evidence in the PR description.
The owning session must verify that the reviewed code diff matches the current
code diff. A later code change needs a fresh review; a docs-only follow-up does
not when the code diff is unchanged.

After a verified merge, provide the post-merge summary and suggested
follow-up described in `babysitting-pull-requests`, then return control to the
user. The user may authorize another task in this session, including a task
different from the suggestion. If the previous task is unresolved, explicitly
hand it off and stop its check-ins before starting unrelated work. Do not
carry its branch, PR, review or implementation approval into the new task.

On each newly authorized task, repeat the issue/scope checks and checkout
preflight below, select a fresh branch from the appropriate refreshed base,
and report the owned task worktree before editing. Reuse an existing checkout
only if clean and permitted by its ownership and managed-worktree rules.
Parallel independent tasks require separate sessions and isolated worktrees.
Orchestrated tasks remain bound to their approved plan and ownership rules.
When review is required, use the repository's
[review gate](../../docs/agents/development-workflow.md#review-gate) (native command if
it works, else `requesting-code-review`) in this session or verify the user-started
remote Codex review as described above.

## Preflight: establish task ownership

Before editing, identify the exact deliverable. Check for overlap even in
a pre-provisioned worktree. Reuse current results across the checks below.

### Standalone routine work

For a directly requested, bounded fix within existing spec coverage or a
routine docs or config edit, search open issues, PRs (including drafts),
remote branches and local worktrees for the affected behavior and scope.
Use the PR alone to track the work only if all checks succeed and show no
related issue or competing work. Exclude high-risk, gated, coordinated,
delegated and Taskmaster work. A spec gap still requires the issue workflow.

If eligible, skip issue creation and the claim. Continue to checkout ownership
below. Describe the change and its verification in the PR. Recheck overlap
before opening it. If scope grows or related work appears, pause and resolve
ownership through the tracked path before continuing. Missing evidence never
qualifies. All isolation, verification and review rules still apply.

### Tracked work

For all other changes, use the existing issue or create one if needed.
Resolve missing evidence or unclear ownership before editing.

1. Read the issue and its comment history, look for open PRs referencing the
   issue (including drafts and branch names), and inspect local
   `git worktree list --porcelain`. You can collect this read-only inventory in
   one pass with `python3 -B scripts/task-ownership-preflight.py --issue <N>`
   (or `--recommendation <ID>` before proposing/claiming a recommendation); it
   is advisory-only and fails closed (`unresolved`) when local or GitHub
   evidence is unavailable. Verify candidate references against the
   issue and their stated scope; a matching number is not proof of ownership.
   A local worktree inventory cannot establish what is happening on other hosts.
   Treat a credible overlapping local branch without a claim or PR as unresolved.
2. If an open PR or unreleased claim covers the same slice, do not start a
   competing implementation. Report the issue, claim/PR and overlap; obtain
   explicit scope separation or handoff from the owner before proceeding.
   A separate subtask on the same issue is fine when the scopes are explicitly
   disjoint and coordinated. An old claim without a terminal PR or release is
   ambiguous, not automatically abandoned. Never infer authorization to resume
   another session or modify its branch.
3. Confirm the proposed slice is still needed on the refreshed base and in
   the current issue; a released claim is not proof of unfinished work. If a
   terminal PR addressed or superseded it, verify that disposition first.
   When the slice is available, publish a brief issue comment before editing:
   `Task claim: <owned or intended branch> — <exact deliverable/slice>; owned
   through linked PR terminal state or explicit handoff.` Use the comment URL
   as the claim reference. In a managed worktree, use its actual owned branch;
   note any later rename. Do not include session tokens, private paths or
   sensitive context. A GitHub assignee shared by several sessions is not a
   per-task claim.
4. Re-read the issue comments and relevant open PRs after publishing, before
   editing. Verify the claim was published and no earlier active claim or
   overlapping open PR exists. If two claims were published concurrently,
   defer to the earlier unambiguous claim (the later claimant releases its
   claim); if order, scope, or ownership is uncertain, stop for coordination.
   Recheck before expensive verification and before opening/updating the PR.
   If overlap appears, stop the duplicate work rather than trying to merge first.

Use the claim link and issue reference in the PR description so the release
can be verified. A linked merged/closed PR ends that claim; if abandoning or
handing off before terminal state, record an explicit release or handoff on
the issue, identifying the claim and remaining work (and the new owner for
a handoff). Do not release or edit someone else's claim. Review-only work
should not claim another owner's implementation slice.

This is an advisory discovery and coordination procedure, not an atomic lock,
product ownership protocol, or permission grant. Missing or incomplete evidence
(e.g. inaccessible issue comments or PR inventory) means ownership is unresolved;
report the limitation and obtain explicit coordination before editing. Follow
existing approved orchestration ownership and worktree admission rules.

## Opening the PR

Read [the PR template](../../.github/pull_request_template.md) before opening
a PR, including through a CLI or API. Fill in the required sections and
include exactly one standalone [privacy declaration](../../privacy/README.md#on-each-pull-request-to-main)
that describes the change.

## Preflight: establish checkout ownership

### OrkWorks-managed worktree check

Before checking the primary checkout for residue or creating a sibling worktree, check whether OrkWorks already provisioned an isolated managed worktree for this session:

- If `ORKWORKS_MANAGED_WORKTREE=1` is set and `$(pwd -P)` matches (or sits inside) `ORKWORKS_MANAGED_WORKTREE_ROOT` in a linked worktree on a non-`main` branch:
  1. **Skip primary-checkout residue checks and worktree creation.** This session already owns an isolated worktree on its own branch; do not create a second nested or sibling worktree.
  2. **Keep repo-specific bootstrapping.** Run offline skill sync (`node scripts/sync-repo-skills.mjs`) and scoped dependency installs (`pnpm install --frozen-lockfile`) as needed for the task.
  3. **Skip worktree self-removal at close-out.** After the PR merges, do not run `scripts/finish-pr.sh` or `git worktree remove` against the managed worktree (which `finish-pr.sh` already refuses for the current worktree). OrkWorks owns removing the worktree cleanly when the session is archived.
  4. **Branch naming:** You may rename the auto-generated `orkworks/...` branch (e.g. `git branch -m <descriptive-slug>`) before pushing; OrkWorks tracks the worktree by path, not branch name.
- When `ORKWORKS_MANAGED_WORKTREE` is absent, continue with the standard agent-owned workflow below.

Run `git worktree list --porcelain` before selecting a checkout. The local `main` branch may be checked out only in the primary checkout; linked worktrees must be attached to an explicitly agent-owned or owner-authorized feature or fix branch.

If the primary checkout is detached, do not check out `origin/main`. If another worktree holds `main`, ask its owner to restore the owner branch or remove the worktree. Only if that worktree is clean and you are explicitly authorized may you perform the recovery; never detach it or use force operations. Stop for direction if recovery would affect an active owner or uncommitted changes.

### Detect a shared checkout

The primary checkout can look idle while another session is mid-task — agents enter it between your checks, and their edits, branch switches, and ref updates collide with yours silently (real incident, 2026-09-13: two sessions working in the primary checkout swapped each other's branch names mid-flight). `git worktree list` only shows live worktrees; it says nothing about who used this checkout. Before trusting that the primary checkout is yours alone, check for residue another session leaves behind:

```bash
git status --short                          # untracked files or edits you didn't make
git reflog --date=iso | head -20            # checkouts/commits you didn't perform
git branch -v --sort=-committerdate | head  # foreign branches, very recent activity
```

**Default to a worktree.** Unless the user has explicitly said no other agent will use this checkout, do your work in a sibling worktree on your own branch — even for docs-only or trivial fixes. A worktree is cheap (seconds to create); a mid-session branch swap, clobbered index, or interleaved uncommitted edits are not. Working on a branch in the primary checkout is the exception, not the default.

**Residue rule:** any reflog entry, branch, or untracked file not created by this session counts as residue — there is no recency or relevance exemption, and you cannot cheaply prove the session that left it is done. Residue found means worktree, no exceptions. Do not delete, clean up, or "adopt" residue; it may be another live session's uncommitted work — flag it to the user and leave it in place.

**The exception's full preconditions** (all required, checked in order):
1. The residue check above comes back clean — no residue of any kind, per the residue rule.
2. The user affirmatively confirms — in response to a question that names this checkout and this moment ("is anything else running against `~/workspace/orkworks` right now?") — that no other agent or human is working in this checkout and none is expected while the task runs. A vague "should be fine" or an unsolicited assumption does not count; ask.
3. The confirmation covers the task's whole duration. If another agent appears mid-task (new worktree, foreign branch updates, edits you didn't make), the exception expires: stop, commit or stash nothing further in the primary checkout, and move to a worktree.

Even with all three met, a mid-task entry by another session stays possible — that residual risk is why the worktree is the default and the exception should be rare.

## Decide where the work lives

Use a worktree on your own branch for any change, including docs. The only primary-checkout exception is a branch you own or are explicitly authorized to use, with **all** shared-checkout exception preconditions above satisfied. Foreign residue rules still apply; flag it and touch nothing. Change size or type does not waive those checks.

Parallel independent tasks always require separate worktrees. If planning or dispatching multi-agent work, use `orchestrating-task-graphs` first to decide whether to fan out and how to verify and merge the results.

## Path and naming convention

- Branches: short kebab-case, scoped to the unit of work. Examples: `app-settings-hotkeys`, `peon-status-lifecycle`, `taskmaster-spec`.
- Worktrees: sibling directory next to the primary checkout, named `../orkworks-<branch-slug>`.
  - Keeps `ls` legible.
  - Prevents Vite, Electron, and `pnpm` from following symlinks into nested worktrees.
  - Cleanup tooling and agent prompts can assume this path.

## Create a branch (no worktree)

```bash
git switch -c <branch-slug>
```

That is it. The primary checkout's `node_modules` and Cargo `target/` are reused.

## Create a worktree

For a new task, fetch the remote base and name it explicitly. The caller's
`HEAD` may be an old local `main` or another owner's feature branch; creating
from `origin/main` leaves that checkout and local `main` in place. If the fetch
fails, stop and resolve access rather than silently using a stale base. Use a
different start point only when the task explicitly calls for it.

```bash
git fetch origin main &&
  git worktree add ../orkworks-<branch-slug> -b <branch-slug> origin/main &&
  cd ../orkworks-<branch-slug>
```

Notes:

- Install dependencies in the new worktree. For scoped checks, install only
  the dependencies those checks need. A docs build needs the `docs/` install.
  If you plan to run `bash scripts/verify-repo.sh`, prepare both
  `apps/desktop/` and `docs/` before verification, even for a desktop-only
  change. Follow the [local verification prerequisites](../../docs/agents/project-context.md#local-repository-verification)
  for the pinned Node version and install commands.
- Run `node scripts/sync-repo-skills.mjs` inside the new worktree (fast, offline, no `apm install` required) so Claude Code (`.claude/skills/`), Codex/Antigravity (`.agents/skills/`), and Copilot (`.github/skills/`) auto-discover all committed repo-owned skills from `skills/`. Run `apm install` as well if you need external APM skills in the worktree.
- Cargo manages its own `target/` per worktree automatically; no extra step.
- If the branch already exists and its owner has explicitly authorized your work (for example, review fixes), drop `-b <branch-slug>` and use `git worktree add ../orkworks-<branch-slug> <branch-slug>`.
- Run any agent (Claude Code, Codex, OpenCode, Copilot) from inside the worktree directory, not the primary checkout. Treat the worktree as the project root for that task.

## Report the task worktree to OrkWorks

When running inside an OrkWorks session with its installed worktree-reporting
helper and inherited reporting capability, report the owned task worktree after
selecting it and before editing there:

```bash
python3 "$HOME/.orkworks/hook-scripts/session-metadata.py" worktree "$(pwd -P)"
```

Run this in the actual agent tool context from the selected worktree. Report
intentional task-worktree switches; temporary read-only commands elsewhere do
not change this binding. Only the owning agent reports; subagents must not
replace their owning session's binding. `worktree --clear` explicitly withdraws
the binding when appropriate. Do not change another session, print inherited
credentials, edit metadata files, or weaken sandbox policy if reporting fails.
If the helper or capability is unavailable, report that limitation and continue
the authorized development work; do not claim OrkWorks has followed the worktree.
When reporting fails, follow the [worktree reporting failure guidance](../../docs/agents/development-workflow.md#when-worktree-reporting-fails) to separate actual checkout location, cooperative reporting, and authoritative session binding.
The current helper automatically selects Codex's runtime `HTTP_PROXY` for
`worktree` only when `CODEX_NETWORK_PROXY_ACTIVE=1` qualifies it and the strict
loopback URL validation passes. A present lowercase `http_proxy` must match.
Unmarked proxy variables remain ignored; selected-relay failure never falls
back. Older installed helpers still require explicit `--http-proxy` with the
verified, owner-authorized relay. Never infer trust from a loopback URL alone.
The source transport amendment does not establish that a running install has
received the helper; use normal integration reconciliation for installation.

## While the work is in flight

- Commit frequently inside the worktree or branch; rebase onto `main` rather than merging `main` in.
- Do not edit the same files from the primary checkout and a worktree at the same time — git will let you, the build tools will not.
- Do not start a second concurrent task in this session. Independent parallel sessions need separate worktrees. Do not branch-switch inside an existing worktree mid-task.

## Wrapping up

**Always clean up your worktrees when done.** Leaving stale worktrees behind wastes disk space and creates confusion for future sessions.

When the branch merges (squash-merge by default per `AGENTS.md`):

```bash
# from the repository root, after resolving the concrete merged PR
bash scripts/finish-pr.sh <PR_NUMBER_OR_URL>
```

The helper verifies the PR is merged into `main`, refuses the current,
ambiguous, or dirty worktree, and performs the matching worktree removal
and local branch cleanup as one guarded operation.

Also clean up worktrees for abandoned tasks — if you decide not to pursue a task, remove the worktree immediately. Do not leave it "just in case."

Stranded worktrees follow the 7-day stranded-branch rule. If a worktree has gone >7 days without progress, either rebase and continue or remove it and close its PR with a one-line reason.

## Red flags — stop and use a worktree

- "It's just a small docs/trivial fix, the primary checkout is fine" — small fixes are exactly where the ownership check gets skipped under pressure; the fix's size says nothing about who else is in the checkout.
- "The checkout was clean when I started" — clean at session start does not mean unshared mid-session; other agents enter between your checks, which is why the exception expires on any mid-task sign of another session.
- "The reflog commits are from an old session, it's abandoned" — the residue rule has no recency exemption; you cannot cheaply prove the session that left it is done.
- "A worktree means a full pnpm install, too slow" — the install is minutes once, not per-commit; a clobbered index or swapped branch costs far more.
- "There's no evidence anyone else is running" — absence of evidence at one instant is not evidence of absence for the session's duration; that is why the default is the worktree, not more checking.
- "The user said hurry, that's permission" — urgency satisfies none of the exception's preconditions; the speed-preserving move is the seconds-cheap worktree.
- "I'll just clean up the stray files first" — residue may be another live session's uncommitted work; flag it, never delete or adopt it.

## Quick reference

```bash
# list active worktrees
git worktree list

# create a new worktree on a new branch and expose repo-owned skills offline
git fetch origin main &&
  git worktree add ../orkworks-my-feature -b my-feature origin/main &&
  node ../orkworks-my-feature/scripts/sync-repo-skills.mjs --root ../orkworks-my-feature

# create a worktree on an existing branch
git worktree add ../orkworks-my-feature my-feature

# remove a finished worktree after its PR merges
bash scripts/finish-pr.sh <PR_NUMBER_OR_URL>
```
