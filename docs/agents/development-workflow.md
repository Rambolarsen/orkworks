---
type: Process Guide
title: Development workflow reference
description: Detailed issue prioritization, assumption discipline, decision tracking, and maintenance checks.
tags: [orkworks, workflow, agents, documentation]
status: stable
---

# Development workflow reference

The repository root guide remains authoritative for universal obligations.
This concept holds the detailed procedures behind those rules. Load the section
for the current phase; the root guide governs preparation size and approval reuse.

## Issue prioritization and scope

All implementation work is tracked in the
[GitHub issue board](https://github.com/Rambolarsen/orkworks/issues). The owner
set this priority order on 2026-12-23:

1. **Release.** Publish a current build that people outside the project can
   install and try: [#510](https://github.com/Rambolarsen/orkworks/issues/510),
   [#3357](https://github.com/Rambolarsen/orkworks/issues/3357) and
   [#511](https://github.com/Rambolarsen/orkworks/issues/511), plus the
   privacy notice in [#2177](https://github.com/Rambolarsen/orkworks/issues/2177).
2. **Session performance.** Finish the SQLite cutover and paged history so that
   archived sessions no longer slow the session list or terminal input:
   [#1240](https://github.com/Rambolarsen/orkworks/issues/1240) and its
   delivery tasks, [#3401](https://github.com/Rambolarsen/orkworks/issues/3401)
   and [#1222](https://github.com/Rambolarsen/orkworks/issues/1222).
3. **Cross-tool handover.** Demonstrate a Codex-to-Claude takeover on a real
   task and transfer worktree ownership safely:
   [#3876](https://github.com/Rambolarsen/orkworks/issues/3876) and its work plan.
4. **Status bugs.** Fix wrong or missing session information, starting with
   [#3165](https://github.com/Rambolarsen/orkworks/issues/3165) (Copilot stays
   Working while idle) and
   [#2989](https://github.com/Rambolarsen/orkworks/issues/2989) (Windows
   Changes times out).
5. **Agent hierarchy and orchestration.** Continue
   [#738](https://github.com/Rambolarsen/orkworks/issues/738), #740–#746 and
   their tracked prerequisites, including #610 scope alignment.

Pick the first item with actionable work. When an item waits only on the owner,
such as signing credentials, report what is missing and move to the next item.
Bugs and prerequisites that block an item rank with it; do them before dependent
feature work, then break ties by user impact. A related issue names the affected
contract or component and links to the item; a broad Taskmaster label alone is
not sufficient. This order governs which work to pick next. It does not cancel
claimed work or authorize blocked work: spec review, capability evidence,
dependencies and implementation approval remain binding.

When no work in that order is actionable, prioritize GitHub Copilot harness
work, including resume, model selection, capacity signals, native voice,
session-ID capture and attention/integration coverage. Once none is actionable,
prioritize stabilization: user-visible bugs, regressions, failing tests, and
correctness or data-integrity bugs. Then select net-new work from the lowest
incomplete milestone, breaking ties by user impact, especially current usability
and data correctness.

Create future work as scoped, deliverable-sized issues with acceptance criteria.
Prefer [Gherkin scenarios](#behavioral-acceptance-criteria) for behavior and
checkboxes for technical or operational requirements. Keep issues synchronized
with the codebase by closing completed work and updating changed scope. The
product specifications remain authoritative: when an issue is not covered by a
specification, request a spec update in an issue comment rather than implementing
it; for untracked work, create an issue before implementation unless the
standalone routine path below applies.

If the issue board is inaccessible, do not guess at priorities. Stop and tell
the user that board access is required before picking or closing work.

### When permission to create a tracking issue is denied

If the approval reviewer denies publication, stop the write. Keep the proposed
title, scope and acceptance criteria in the conversation and tell the owner
which repository and action the denial covered. Ask for permission to publish
that specific issue or for a link to an existing issue covering the work.
Do not switch tools to bypass the denial or treat it as a login failure.

When authorized, recheck the board for duplicates before creating anything.
Confirm the issue and follow the [claim procedure](https://github.com/Rambolarsen/orkworks/blob/main/skills/starting-work/SKILL.md#tracked-work)
before editing. A denial does not make tracked work eligible for the routine
exception.

## Behavioral acceptance criteria

For new or changed user-visible behavior, lifecycle transitions, and
behavioral bug fixes, prefer short Gherkin scenarios in the issue or
applicable specification. Describe the starting state (`Given`), action or
event (`When`), and observable outcome (`Then`). Use `And` for related
conditions or outcomes. Give each scenario a distinct name and cover relevant
success, failure, boundary, and recovery cases. Do not prescribe internal
implementation unless the contract requires it.

Example from the proposed usage-refresh improvement
([#3898](https://github.com/Rambolarsen/orkworks/issues/3898)), not a new
product requirement:

```gherkin
Feature: Coding tool usage refresh
  Scenario: Refresh fails after a successful read
    Given Codex usage was last read as 75% remaining
    When a refresh cannot read Codex usage
    Then the previous reading remains visible and marked stale
    And its original timestamp remains visible

  Scenario: Refresh succeeds after a failed read
    Given Codex displays a stale usage reading
    When a refresh reads 50% remaining
    Then 50% remaining is displayed as a fresh reading
    And the timestamp reflects the successful read
```

- Use the scenarios as implementation and verification targets. For a bug,
  reproduce the failing outcome with a regression test where practical.
- Use the existing unit, integration, or end-to-end tests at the smallest layer
  that proves the outcome. In the PR's existing test plan, name or link the
  checks that cover the scenarios and report their results. Record manual
  evidence or any checks not run; a scenario alone is not test evidence.
- Keep technical criteria as checkboxes. Refactors, dependency updates, and
  docs-only work do not need Gherkin when behavior is unchanged.
- Reuse clear existing criteria and link scenarios from plans rather than
  copying them. Do not retrofit old issues, require separate `.feature` files,
  introduce a BDD runner, or add an approval gate. Clear existing acceptance
  criteria are enough to start implementation; formatting is not a blocker.

The authoritative product specifications and existing approval, testing,
review, and merge requirements still apply.

## Session availability checks

At session startup, reuse the supplied tool inventory and successful checks
from the same agent execution environment. Check any additional required tool
once, when first needed; do not run a blanket inventory of unused tools.
A successful useful invocation establishes availability without a separate
`command -v`, version, authentication, or connectivity probe.

For GitHub, let the first useful read of the exact target (for example, the
requested issue or repository issue list) also establish target access. Reuse
that success for the same host, identity, target, and access path in this
session. Run connectivity/authentication diagnostics only after a relevant
failure, following the GitHub connectivity skill.

Recheck the affected capability after a failure or a change to the execution
environment, sandbox/network policy, tool configuration, credentials/identity,
or target. An OrkWorks app-startup check or another session's result does not
establish access inside this agent's execution environment. Keep only
non-secret results in session context; no persistent availability cache or
startup hook is required by this policy.

Availability does not establish action authorization or write permission.
Task-specific ownership checks, product capability gates, and required fresh
verification remain in force.

## Searching optional paths

Relative search paths resolve in the command's actual working directory, not
necessarily the workspace root reported by OrkWorks. A compound command that
first changes into a fixture, temporary directory or subdirectory can make
`docs/agents` and `docs/validation` look missing even when both exist in the
owned task checkout. If ripgrep reports a missing path, check `pwd -P` in that
command context and validate the intended repository/worktree path before
concluding that files are absent. Prefer a separate search command with an
explicit tool working directory, or use absolute paths anchored at the
already selected checkout:

```bash
# Set repo to the absolute path of the owned task checkout.
rg -n -- 'query' "$repo/docs/agents" "$repo/docs/validation"
```

A temporary read-only command elsewhere is not a task-worktree switch. Do not
search or change another checkout merely because a relative path failed.

If zsh reports `no matches found`, it expanded an unquoted path glob before
starting the search. Pass a quoted glob to ripgrep and give it an existing
directory to search.

```bash
rg --files --glob 'ci*' scripts/
rg -n --glob 'attention*' -- 'query' crates/orkworksd/src/http/
```

Ripgrep exits with status 1 when the search completes without matches, and
status 2 when an error occurs (including a missing or inaccessible path).
Record an errored or partial search as unresolved, not as absence of evidence.
For a broader search, remove the glob filter and keep the validated directory
argument.

## Interpreting compound command failures

A nonzero exit status identifies an unsuccessful command, not its cause. For
an investigation probe, keep the exact failing stage, command, actual working
directory, exit status and sanitized error together. Separate dependent
commands rather than attributing the final status of a compound command to
an earlier search, request or test. Even with `pipefail`, a producer and a
consumer can both fail, and the pipeline returns the rightmost nonzero status.
For example, a rejected HTTP request can leave an empty response that also
causes a JSON-decoding error. The parser error is not the request's root cause.

Prefer separate tool calls with the verified working directory. If a staged
shell read is appropriate, validate the producer's exit before decoding its
output (substitute the concrete commands and apply the required runtime wrapper):

```bash
(
  payload=$(mktemp) || exit 1
  trap 'rm -f "$payload"' EXIT
  if producer > "$payload"; then
    consumer < "$payload"
  else
    rc=$?
    printf 'Producer failed (exit %s)\n' "$rc" >&2
    exit "$rc"
  fi
)
```

Do not retain credentials or raw private payloads in logs or durable artifacts.
A filesystem `EPERM` during a tool's temporary-file creation is evidence of
that failed write, not proof of an application behavior bug. Check the exact
operation and authorized execution context; distinguish sandbox/permission
errors, transport failures, parse failures and documented nonzero outcomes
(such as no search matches or pending checks). Do not rerun denied operations
blindly, switch identities, or weaken restrictions to make a probe pass.

## Reporting unsuccessful source inspection

A bare `Exited (status 1)` during read-only source inspection — including
PowerShell inspection on Windows — is ambiguous on its own and does not
establish a shared execution failure, missing file, or tooling defect. When an
inspection command returns a nonzero status and the outcome matters to a task
or handoff, report five privacy-preserving fields instead of only the exit
code:

1. **Inspection category:** the class of read-only check (for example, text
   search, file/path listing, Git metadata read, or PowerShell inspection).
2. **Expected outcome:** which exit codes or empty results are normal for that
   tool (for example, `rg` or `git grep` exits `1` for no matches and `2` for
   an error; PowerShell cmdlets such as `Select-String` return empty with exit
   `0` unless a native subcommand sets `$LASTEXITCODE` or an error stops the
   command).
3. **Observed exit status:** the numeric exit code and whether diagnostic
   output was present.
4. **Classification:** assign one of four outcomes:
   - **Expected nonzero outcome** — documented non-error exit (such as no
     search matches or an expected false predicate).
   - **Restricted access** — sandbox, ACL, or shell-profile denial (such as
     `Access is denied` or `EPERM`). Preserve existing execution restrictions;
     do not weaken sandboxes, bypass policy, or edit user-level profiles to
     make an inspection pass. In Windows PowerShell, separate an unreadable
     startup-profile warning from the inspection command's own exit status.
   - **Unexpected error** — concrete syntax, invalid-flag, missing-path, or
     tool runtime error in the inspection command itself.
   - **Unknown cause** — nonzero exit without usable diagnostic context. State
     the uncertainty explicitly; do not infer absent matches, missing files,
     or a tooling defect.
5. **Sanitized context:** workspace-relative or redacted target surface and
   error class only. Do not include sensitive arguments, tokens, unrestricted
   command output, or raw repository file contents.

| Category | Expected outcome | Observed status | Classification | Sanitized context |
| --- | --- | --- | --- | --- |
| Text search (`rg`) | `0` match, `1` no match, `2` error | `1` (empty stderr) | Expected nonzero outcome | Searched `docs/agents/` for literal marker; zero matches returned. |
| PowerShell inspection | `0` read, nonzero on error | `1` (`UnauthorizedAccessException`) | Restricted access | Read denied on sibling path outside sandbox; restrictions preserved, target left unread. |
| PowerShell inspection | `0` read, nonzero on error | `1` (`ItemNotFoundException`) | Unexpected error | Target path `docs/example-missing.md` not found in checked-out worktree. |
| Source inspection | `0` success, nonzero varies by tool | `1` (no stderr captured) | Unknown cause | Cause undetermined from exit code alone; target state remains unverified. |

## Branch and PR workflow

`main` is the trunk, not the workspace. All changes — code and docs alike — land through branches and PRs.

**Resolving a PR reference:** Never guess or assume the current branch's PR when the user names one without full detail. Resolve it to a concrete PR before acting; see [Resolving a PR reference](development-workflow.md#resolving-a-pr-reference).

**`main` checkout ownership:** The local `main` branch may be checked out only in the primary checkout. Linked worktrees must be attached to an explicitly agent-owned or owner-authorized feature or fix branch; they must never check out `main` or remain detached. The primary checkout may temporarily use an agent-owned or owner-authorized branch under the rules below.

When starting any task that will produce changes (code or docs), invoke the `starting-work` skill (in `skills/starting-work/`) before editing. It walks through the branch-vs-worktree decision, naming convention, and per-checkout setup that operationalize the rules in this section.

**Default to a worktree.** Agents may enter the primary checkout between your checks — their edits, branch switches, and ref updates collide with yours silently (real incident, 2026-09-13: two sessions in the primary checkout swapped each other's branch names mid-flight). Unless the user explicitly confirms the checkout is unshared for the task's duration, do your work in a sibling worktree on your own branch, even for docs-only or trivial fixes. A branch in the primary checkout is the exception: it requires a clean residue check and an explicit user confirmation, and the exception expires the moment another session shows any sign of activity. The `starting-work` skill defines the residue check, the exception's preconditions, and the cleanup commands.

Each coding session owns at most one active logical task through its PR reaching
a terminal state (merged or closed) or an explicit, bounded handoff, not just
through opening it. A session may keep checking its PR within the existing
check-in budget. Once the task is complete or explicitly handed off, the user
may authorize a new task in the same conversation. Repeat issue, scope,
branch/worktree ownership and verification preflight for the new task; do not
reuse the previous task's PR or automatically extend its review budget.
Conversation/context management belongs to the coding tool. A fresh session
remains a user choice for sequential work; independent parallel work still
requires separate sessions and isolated worktrees, and review gates still apply.
Do not launch another coding harness or bypass orchestrated task ownership,
plan approval or worktree admission. Before editing, follow the task ownership
preflight in `skills/starting-work/SKILL.md`: check overlapping issue claims
and PRs. For [standalone routine work](https://github.com/Rambolarsen/orkworks/blob/main/skills/starting-work/SKILL.md#standalone-routine-work),
track the change in the PR. Otherwise publish a scoped claim and recheck it. A
different checkout or an empty local worktree list does not establish that
the logical task is available across hosts. The skill also defines checkout
ownership and isolation.

For a handoff without a terminal PR, the claimant can start an issue comment
with `Handoff and release of <branch> (#issuecomment-<id>).` Use the exact
branch and the numeric ID from the original claim URL. Describe the remaining
work and any new owner after the period. The advisory helper matches that
opening sentence against the claim and its GitHub author. Other claims
mentioned in the explanation stay active. Coordinate overlapping work with
its owner even when the helper reports no conflict.

**Don't stack commits on branches you don't own.** This rule exists to prevent two writers on one branch: an agent silently adding commits to a branch another agent or person is actively working on causes lost work, confusing history, and clobbered checkouts. It is not a ban on landing legitimate changes — if the branch owner explicitly asks you to push to their branch (e.g. applying review fixes to their PR), do so. Absent that permission: if the primary checkout is on a branch someone else created, do not add commits to it — open a worktree on your own branch instead. If you find yourself on a foreign branch in a worktree, stop and create a new one.

**Every change requires a branch + PR.** This includes docs-only changes (`docs/`, `specs/`, ADRs, `README.md`, `AGENTS.md`, `CLAUDE.md`, and other `*.md` outside `apps/`/`crates/`) and trivial code fixes under ~20 lines (typos, comment edits, single-line config tweaks). There are no direct-to-`main` pushes. Branch protection requires one approving review plus the required status checks for all PRs; GitHub blocks self-approval, and this repo has a single maintainer, so `enforce_admins` is disabled and the maintainer lands PRs via explicit admin override (`gh pr merge --admin`) — a deliberate, per-merge act, not a general exemption (policy decision, 2026-08-30). Required status checks still gate non-admin actors, and `main-ci.yml` re-validates affected product surfaces on `main` after merges, with full daily, manual and release validation. The code-review gate below still applies only to PRs touching code, not to docs-only PRs.

**Single-maintainer review and merge handoff:** GitHub rejects approval from the PR author; do not spend time retrying `gh pr review --approve` from the author account. If you are not the repository maintainer, request an approving review and stop at that external gate. If you are the maintainer of this single-maintainer repository, wait for every required status check to pass and complete the applicable code-review gate (low effort), run the read-only override preflight for the concrete PR, and then bind the explicit, per-PR admin merge to the exact full `pr.headSha` returned by that successful preflight:

```bash
python3 scripts/maintainer-override-preflight.py "$repo" "$pr"
# After preflight exits 0, pass the exact full pr.headSha from its JSON output:
gh pr merge <PR_NUMBER> --squash --admin --match-head-commit <HEAD_SHA>
```

The preflight reuses `scripts/pr-check-evidence.py` for a head-bound check snapshot, compares reported checks against the base branch's configured required contexts (`protection/required_status_checks`), and checks that applicable `## Code review` evidence covers the current code diff (`apps/desktop/` or `crates/orkworksd/`). It exits `0` only when all checked evidence is satisfied for an open, non-draft PR on an unchanged full 40-character head SHA, `2` when any evidence is missing, stale, non-passing, or unavailable (reporting `unresolved` explicitly), and `1` when the head-bound snapshot cannot be confirmed. Passing `--match-head-commit <HEAD_SHA>` with that preflight `pr.headSha` ensures GitHub refuses the merge if a newer commit landed on the PR after preflight returned; if refused, re-run checks, applicable review, and preflight for the new head. The preflight never merges or approves, and it leaves comment inventory and the merge decision (`mergeDecision: "maintainer-required"`) with the maintainer.

The admin override is the documented recovery for the impossible self-approval case; it is not permission to merge failing or unreviewed work, and it does not make OrkWorks or an agent the approver. The contract is checked by `scripts/branch-protection-policy-check.sh` in PR CI.

**One PR per logical unit of work.** A burst of 5–10 small commits in a few minutes that share a feature name is one PR, not ten commits on main. Squash or rebase locally before opening it.

<a id="review-gate"></a>**Review gate:** PRs that touch code under `apps/desktop/` or `crates/orkworksd/` must receive a completed code review of the current code diff before merge. The gate is the review, not a particular command; no harness's slash command is required. Satisfy it with the first available of: (1) the harness's native review command when it has one and it works (for example Claude Code `/code-review <effort>`); (2) the `requesting-code-review` skill, which dispatches a fresh-context `code-reviewer` role or subagent in the current session; (3) a separate review-only session the user starts (it must not edit, commit, or push). If a native command reports unavailable, do not retry or stop — fall back to (2). Always state an explicit effort — **`low` is the default and the expected case**: a diff-scoped pass over the changed lines only, no repo-wide exploration, reporting only findings that would change the diff. Escalate to `medium` effort or higher only for bigger or riskier changes: cross-cutting architecture/runtime work, concurrency or lifecycle changes, protocol/schema/migration changes, security-sensitive work, or unusually large diffs (roughly more than 8 code files or 500 lines); if a PR grows into that territory, prefer splitting it over escalating the review. Whatever the method, record the method, reviewed code head SHA, effort, and findings disposition in the PR description or a linked review artifact. The review must cover the current code diff. A later code change requires a fresh review; docs-only commits do not invalidate the review when the code diff is unchanged. Address findings or note why each is intentional in the PR description. `pr-review.yml` (see "CI routing" above) posts an automated first-pass comment on the same escalation-sized PRs; treat it as a convenience heads-up, not a substitute for the code-review gate. GitHub's native Copilot code review (also configured under "CI routing") may post a second, independent review comment on PRs into `main`; it is likewise a heads-up, not a substitute for the gate.

**Squash-merge by default.** Preserve multiple commits only when the history tells a story worth keeping (e.g. a refactor followed by a focused fix on top).

**Stranded branches:** branches that go >7 days without merging must either be rebased and progressed, or closed with a one-line reason in the PR. No long-lived dev branches. The same rule applies to stranded worktrees.

**Recovering `main`:** If the primary checkout is detached, do not check out `origin/main` or use a linked worktree as a substitute. Inspect `git worktree list --porcelain`. If another worktree holds `main`, ask its owner to restore its owner branch or remove it. Only when that specific worktree is clean and you are explicitly authorized may you perform that recovery yourself. Never detach the worktree or use force operations. If an active owner or uncommitted changes would be affected, stop and obtain direction.

**Parallel work:** when more than one branch is in flight at once (multiple agents running concurrently, a hotfix on top of an in-progress feature), use `git worktree` so each branch has its own filesystem checkout — branch-switching in the main checkout will collide with other agents' uncommitted edits and build output. Also use a worktree whenever the active branch in the primary checkout is one you did not create, even if no other agent is running. See "Default to a worktree" above for when a worktree is the default rather than the exception. Invoke the `starting-work` skill before opening a worktree for the path convention, per-worktree setup, and cleanup steps.

**Clean up your worktrees when done.** Remove your worktree as soon as its branch merges (or the task is abandoned). Leaving stale worktrees behind wastes disk space and confuses subsequent `git worktree list` output. The `starting-work` skill includes the exact cleanup commands.

For a merged PR with a local branch/worktree, use the guarded repository
helper with the concrete PR number or URL:

```bash
bash scripts/finish-pr.sh <PR_NUMBER_OR_URL>
```

If `gh` is missing or cannot identify the repository, the helper uses Python 3
and the public GitHub API for the OrkWorks origin. It needs no token. A rate
limit, incomplete response, or open PR on the same branch stops cleanup.
When publishing through a connector, use the actual published commit locally.
Matching file contents alone do not prove branch ownership.

It verifies that the PR is merged into `main`, refuses current, ambiguous, or
dirty worktrees, and then removes the clean matching worktree and local branch.

Check the owned worktree after verification and before merging. If cleanup
reports uncommitted changes, inspect the exact path it printed.

```bash
git -C "<worktree-path>" status --short --untracked-files=all
git -C "<worktree-path>" diff
git -C "<worktree-path>" diff --cached
```

Dependency setup can leave generated pnpm lockfile changes. Revert only
changes you can confirm were generated by your own verification and are
outside the PR scope. If a change is unexplained or belongs to someone else,
preserve it and report the path. When the owned worktree is clean, rerun
`finish-pr.sh` for the same merged PR.

Because parallel agents each see only their own worktree, none of them individually notices the fleet-wide sprawl this creates — see the [worktree currency check](#worktree-currency-check) below, which runs at the end of every session and reports on all worktrees, not just the current one.

### Check native review availability

Slash commands such as `/code-review` exist only in some harnesses, so they
are an optional route to the [review gate](#review-gate), never a prerequisite.
When starting a code task expected to touch `apps/desktop/` or
`crates/orkworksd/`, pick the route once and reuse it for the session: use the
native command only if the interface lists it or a call already succeeded here.
If it is absent, errors as unknown or unavailable, or is unconfirmed, do not stop
or wait on the owner. Run the `requesting-code-review` skill (fresh-context
`code-reviewer` role) on the current code diff at the same effort.

Give any reviewer the PR URL, its current head SHA, the code scope, and the
requested effort. Verify that the returned review covers the current PR code
diff. If a later change alters that diff, obtain a fresh review before merging.

Record the method, reviewed code SHA, effort, and findings disposition in the
PR's Code review section, or link the artifact. The maintainer preflight reads the
disposition by phrase. A negated state such as "no findings remain open" passes,
but any other "remains open", "still open", "pending" or "unresolved" blocks the
merge, in any letter case. It does not understand an exception after a negation:
list each exception as its own open or fixed finding instead of writing "no
findings remain open except X". Escalate to the owner only
when no route can complete the review (for example the fallback is also blocked
by quota or permissions); then record why it is pending and the owner's decision
to wait, authorize a bounded retry, or use another permitted path. Apply the
existing review gate before merging.

### When worktree reporting fails

Reporting an owned task worktree via `session-metadata.py worktree` is
cooperative and optional; see
[starting-work](https://github.com/Rambolarsen/orkworks/blob/main/skills/starting-work/SKILL.md#report-the-task-worktree-to-orkworks)
and [explicit task-worktree reporting](runtime-contracts.md#explicit-task-worktree-reporting).
When reporting fails, keep three independent states separate:

- **Actual checkout location:** determined locally from Git and the filesystem
  in the actual tool context (for example `git rev-parse --show-toplevel` and
  the resolved working path). A reporting failure never implies the session is
  in a different checkout or invalidates the owned worktree.
- **Cooperative reporting:** an unsuccessful helper run establishes only that
  OrkWorks did not record an update from that attempt. Repeated failures across
  sessions are a shared symptom, not proof of a single root cause or an active
  runtime defect.
- **Authoritative session binding:** sidecar-owned `worktreeBinding` (including
  an active OrkWorks-managed worktree pin), session identity, authorization,
  and transport rules remain unchanged and fail-closed.

Retain the exact exit code and sanitized helper error before deciding how to
proceed, and avoid conflating distinct failure categories:

- **Missing or rejected session environment / capability** (absent
  `ORKWORKS_SESSION_ID`, `ORKWORKS_PORT`, or `ORKWORKS_REPORT_TOKEN`, or exit 2
  with `invalid metadata session environment`, `invalid metadata port environment`,
  or `invalid metadata reporting capability`): the current execution environment
  lacks a valid inherited reporting capability; treat reporting as unavailable
  in that context rather than inferring a checkout mismatch or runtime bug.
- **Revision conflict or pinned managed binding** (HTTP `409`, exit 3
  `metadata revision conflict`): do not retry blindly. Check whether an
  OrkWorks-managed worktree (`ORKWORKS_MANAGED_WORKTREE=1`) intentionally pins
  `worktreeBinding`; otherwise reread and reconsider before retrying.
- **Transport, proxy, or unspecified registration failure** (exit 2 such as
  `metadata API transport or response failed`, `invalid HTTP proxy`,
  `inconsistent managed HTTP proxy environment`, or another non-200 HTTP
  status): establishes only that registration did not succeed under the current
  transport and sandbox constraints. Record the observed symptom as unresolved
  without inferring a common cause.

Confirm the owned checkout locally, report that OrkWorks could not be updated
(never claim OrkWorks follows the worktree), and continue the authorized task.
Never print or persist inherited credentials, edit session metadata files
directly, modify another session, fall back to unqualified ambient proxies, or
weaken sandbox or transport policy to force reporting to succeed. Do not change
runtime reporting behavior based on reporting-failure observations alone.

### When worktree cleanup fails

Retain the exact error and exit status from `finish-pr.sh` or `git worktree
remove`. On Windows, distinguish these reported symptoms before deciding how to
recover:

- **Permission denied:** do not infer a file lock or an authentication failure
  from this message alone. Respect sandbox and filesystem access boundaries;
  request owner intervention if access is required.
- **File or directory in use:** identify whether an owned process still holds
  the path. Close only processes you own when safe; ask the owner if another
  process or session is involved. Do not kill unrelated processes.
- **Filename too long:** `finish-pr.sh` enables Git for Windows long-path
  support for the single guarded worktree removal invocation. If removal
  still fails, report the affected path and error. Leave persistent
  system/Git configuration changes and alternate cleanup to the owner.

From an authorized checkout, recheck `git worktree list --porcelain` and match
both the exact owned absolute path and branch. Separately check whether that
path still exists (on Windows, `Test-Path -LiteralPath '<worktree-path>'`).
Check command results; an inaccessible path or failed listing means the state
is unknown, not absent. Git registration and filesystem residue are independent:

- If still registered, confirm ownership and clean state again. Retry the guarded
  helper for the same merged PR only after the identified obstacle is resolved.
- If unregistered but files remain, report the exact residual path and leave
  cleanup to the owner. The helper cannot remove an unregistered directory.
- If both registration and directory are absent, report that separately from
  local branch state; check the exact branch before claiming complete cleanup.

Do not widen deletion scope, use force removal or broad pruning, change access
permissions, or modify another session to recover from a failed cleanup.
Report unresolved or uncertain state with the merged PR, exact path, branch and
observed error rather than claiming cleanup succeeded.

## Taskmaster recommendation tie-off

Recommendations go stale when the work they propose lands through a PR that
never ties back to the recommendation — agents later pick the stale
recommendation and rediscover work that is already merged. When your change
implements an existing Taskmaster recommendation (one whose
`proposedImprovement` your diff addresses, whether or not the task started
from it), complete that recommendation through the sidecar API before the PR
reaches a terminal state — not after the merge.

The completion endpoint is session-bound. For an ordinary, unbound proposed
workflow improvement that was independently verified:

1. Find the matching active record: `GET /taskmaster/recommendations` (only
   the one whose `proposedImprovement` your verified diff demonstrably addresses;
   if no active recommendation matches, there is nothing to tie off).
2. Report completion directly, with the session's authenticated reporting
   capability. Do not call accept or submit a prompt.

```bash
curl --fail-with-body -X POST \
  "http://127.0.0.1:${ORKWORKS_PORT}/taskmaster/recommendations/${RECOMMENDATION_ID}/complete" \
  -H "Authorization: Bearer ${ORKWORKS_REPORT_TOKEN}" \
  -H "Content-Type: application/json" \
  --data '{"indirect":true,"summary":"Verified disposition and checks run."}'
```

- Only report after verification. The summary must state the verified
  disposition (implemented change, or noise/not-a-defect with evidence).
- If already Accepted by this session, use ordinary completion without
  `indirect`. For packet-backed work, include the current packet revision,
  evidence fingerprint and approval idempotency key from the authoritative GET.
- Indirect mode does not admit Proposed packet-backed or legacy assessment
  recommendations requiring their existing admission/approval path. Report the
  blocked tie-off for owner resolution; never manufacture approval or fall back
  to acceptance if the installed sidecar lacks indirect completion support.
- Reference the recommendation ID in the PR body as well, so the linkage is
  visible in review.
- Never edit recommendation files under `~/.orkworks/` directly; the API is
  the only write path.
- When work starts *from* a recommendation, the
  [`working-on-recommendation`](https://github.com/Rambolarsen/orkworks/blob/main/skills/working-on-recommendation/SKILL.md)
  skill's own step 5 covers the same completion call; the rule here extends
  it to work that lands a recommendation's improvement from any starting
  point.

### Reporting recommendation delivery vs. completion state

[ADR 0048](../adr/0048-improve-workflow-accept-sends-fix-prompt-to-active-session.md)
and [Peon and Taskmaster state transitions](runtime-state-machines.md#peon-and-taskmaster)
separate reserving delivery, delivering a prompt to an active session, and
completing verified work. In task handoffs and review notes, report the exact
lifecycle state rather than equating prompt delivery (`accepted`) with
implemented changes or verified workflow improvement:

| Observed state | Synthetic handoff wording | What it establishes (and does not establish) |
| --- | --- | --- |
| `proposed` (after delivery failure) | "Accept failed during PTY write; sidecar rolled `recommendation-example` back to `proposed`." | Delivery did not settle and no session accepted work; retry remains available. |
| `executing` (interrupted reservation) | "`recommendation-example` remained `executing` after sidecar restart; requires manual `dismiss` recovery if stuck." | Reservation is unsettled and prompt delivery is unconfirmed; do not claim the session received or started the task. |
| `accepted` | "Prompt delivered to `targetSessionId` (`status: accepted`); implementation and verification not yet started." | Establishes handoff delivery only — **not** code/doc edits, passing checks, a merged PR, or reduced friction. |
| `completed` | "Verified doc change on PR #N (`docs:check` and `docs:build` passed); reported `completed` via `/complete`." | Establishes verified change or disposition for the target surface — **not** observed recurrence reduction in future sessions. |

## Assumption discipline

Before acting, make every assumption that could change scope, target,
permissions, or expected behavior explicit. Investigate first, then decide:
read the authoritative sources before committing to an interpretation or an
action — never decide first and search for supporting evidence afterward.
Treat missing context as unknown, not as permission to guess. Validate
material assumptions against the task, live OrkWorks recommendation or API
when applicable, authoritative specs, and scoped repository instructions.

Separate facts, inferences, and open questions in the working update or plan.
If authoritative evidence is missing or conflicts, stop and ask rather than
silently choosing an interpretation. A source session, stale metadata, or an
inferred status never authorizes resuming, reopening, or modifying that
session; follow the task's explicit scope instead.

When a Taskmaster recommendation or rollup reports a repeated obstacle or
workflow recommendation, treat its `proposedImprovement` as unverified until
the raw grounding is reproduced from the session's own artifacts and the
described gap is verified against it — a grounded `missing_context` or
`assumption` recommendation may target repository context that does not
exist yet, so the gate is a verified gap, not a pre-existing named rule.
Evidence made only of page or plan titles, spinner frame labels, or
user-configured model instructions — with no concrete artifact matching
the described problem area — counts as over-detection noise to report
through the recommendation-completion summary, not as confirmation.
A "trial" recommendation that would document an experiment in
`AGENTS.md` is implemented only when it names the specific behavior, its
measured recurrence source, and a defined success measure; see the
[Workflow-improvement trials from Taskmaster](peon-model-detection-troubleshooting.md#workflow-improvement-trials-from-taskmaster)
section of the troubleshooting guide.

A PR reference is a required assumption. When a task names or implies a pull
request ("the PR", "continue the PR", a bare number), state which concrete PR
you are acting on and resolve it before acting — never assume the current
branch's PR. The resolution procedure lives in
[Resolving a PR reference](#resolving-a-pr-reference) below.

## Planning uncertainty and blind-spot checkpoint

For routine work, inspect the affected flow and resolve material uncertainty
directly. No separate blind-spot exercise, scoring table, or planning artifact
is required. For a feature, discuss the unresolved choices before coding.

For architecture, protocol/schema migration, security-sensitive, or explicitly
gated work, use `surfacing-blind-spots` after relevant context review and before
decomposition: what are you least confident about, and what might the project
be missing? Investigate outcome-changing uncertainties. Record the resulting
evidence, recovery/compatibility constraints, and remaining risks in the same
design or plan. Do not create a separate assessment document. An unresolved
product spec gap still follows the issue/spec workflow.

## Writing standard

1. Skip clichés. Describe what happens.
2. Choose short, familiar words when they carry the same meaning.
3. Cut words that add no information.
4. Use active voice. Name who acts or which component does the work.
5. Use everyday language where you can. Keep exact names, commands, and
   technical terms when they help the reader act.
6. Break any of these rules if following it would make the text awkward,
   unclear, or wrong.

When writing or reviewing a plan, check four things:

- **Problem.** Who is affected, and what goes wrong or needs to change?
- **Steps.** Name the component, the action, and the result of each step.
- **Success.** Give a check and the result that would show the change works.
- **Evidence.** Separate what you know from what you assume. Say how to
  resolve any uncertainty that could change the plan.

For example, “Improve session sync” leaves the reader guessing. A clearer
plan might say:

> People who rename a session in one window still see the old name in another.
> Have the session list refresh the matching row when it receives a rename
> event. First check whether both windows receive that event. To verify the
> fix, open the same session in two windows and rename it in one. Both lists
> should show the new name without a reload.

## Plan complexity and quality

Apply the [writing standard](#writing-standard) to both chat and saved plans.

The root guide's preparation tiers govern all plan skills, including external
`writing-plans`. Multiple steps, files, or tests do not by themselves require a
written plan. A clear user request or existing approval authorizes work within
that scope; ask again only for a material scope/behavior decision, missing
authority, or a specific product approval gate. A new or materially changed
architecture, migration, or security design needs user approval before
dependent implementation; reuse approval of an existing concrete design rather
than requesting separate chat and written-spec approvals.

For implementation requests, follow the root guide's default. Once the
acceptance check is clear and required approvals are in place, implement the
smallest useful change with its tests. A plan is optional for routine work.

For features with meaningful choices, a short in-chat plan normally suffices.
Save a written plan when it supports coordination, handoff, high-risk work, or
an explicit user request. Reuse approved designs and existing acceptance
criteria instead of restarting discovery. Investigate uncertainty before
choosing a heavier path; downgrade preparation when the evidence warrants it.

Written plans should contain:

- User outcome, scope boundaries, and links to the issue and applicable specs.
- Decisions and independently meaningful deliverables, with affected modules
  or interfaces where useful. Group coupled work around its acceptance check.
- Acceptance criteria and the smallest meaningful checks with expected results.
- Material risks, dependencies, compatibility, and recovery requirements.

Use concise OKF metadata when saving a plan. Link requirements and constraints
instead of copying them. Include a small code example only when needed to
disambiguate a contract; full implementation/test code, repeated snippets,
minute-by-minute TDD steps, and file skeletons are not required. Implementation
and test discovery happen in the codebase. Preserve exact safety and
compatibility constraints wherever their omission could change behavior.

Use [reviewing-plans](https://github.com/Rambolarsen/orkworks/blob/main/skills/reviewing-plans/SKILL.md) once on the written
plan before execution or handoff: scope, simplicity, clarity, requirement
coverage, and verification. Perform the check inline in the same artifact.
For high-risk work, also assess dependencies, blast radius, state changes,
reversibility, and uncertainty with evidence; keep unknowns explicit. The
rubric lives in the skill. Scores do not grant approval. Fix material findings
before dependent implementation. Review a revision only for changed scope,
risks, interfaces, or acceptance criteria; unchanged evidence remains valid.

An execution handoff is needed when the work actually changes owners or
sessions. Continue inline by default when the current session owns the work;
use `executing-plans` for a saved plan and `subagent-driven-development` only
when delegation is requested or justified under `orchestrating-task-graphs`.
Do not pause just to offer an execution-mode menu for already-authorized work.

## Pull request babysitting

Opening a pull request starts its review lifecycle; it is not the end of the
coding session. After creating or adopting an open PR, use the repo-owned
[`babysitting-pull-requests`](https://github.com/Rambolarsen/orkworks/blob/main/skills/babysitting-pull-requests/SKILL.md) skill.
It requires checking PR conversation comments, inline review comments and
threads, review summaries, and status checks. Vet every comment against the
codebase and requirements, fix it or push back with evidence, and keep the
human partner informed when uncertain. After a substantial feedback-driven
change, trigger a fresh automated review before completing the cycle.

When `finishing-a-development-branch` chooses the push-and-create-PR path,
that choice hands the open PR to this babysitting workflow; creating the PR or
passing its initial checks is not a terminal state.

The PR is not ready for completion or merge while an actionable comment lacks
a disposition. If the bounded babysit budget expires, an explicit unresolved-
work handoff is allowed only after reporting the outstanding comments and
checks; `gh pr view` alone is not a complete inline-comment inventory.

After a verified merge and applicable cleanup, the babysitting skill requires a
concise user-facing summary of the merged work and verification, and automatically
suggests concrete follow-up work grounded in what was just completed or, if
needed, the live issue board. Board-based suggestions follow the current
priority and scope rules above. Return control to the user: the user may
authorize a suggested or different task in the same session or a fresh one.
A suggestion alone authorizes no work.

### When a mergeable pull request is blocked

GitHub can report `mergeable: MERGEABLE` and `mergeStateStatus: BLOCKED`
together. The first field describes whether the branches can merge without
conflicts. The second means a merge requirement is still outstanding.

Set `repo` to `OWNER/REPO` and `pr` to the PR number, then inspect the
current head, draft and review state alongside the required checks:

```bash
gh pr view "$pr" --repo "$repo" --json headRefOid,baseRefName,isDraft,mergeable,mergeStateStatus,reviewDecision
gh pr checks "$pr" --repo "$repo" --required
```

`REVIEW_REQUIRED` records an outstanding review requirement even if CI has
cleared. If the required-check query is empty, use the
[missing-check procedure](#when-github-cli-reports-no-required-checks) below.
When those reads do not explain the block, inspect the PR's merge box and the
base branch's protection or rulesets through an authorized path. Recheck the
head SHA before recording the result. If the gate is still unclear, report it
as unresolved with the head SHA and observed states.

### Capture a PR check status snapshot

Use the read-only helper when interpreting the state of a concrete PR:

```bash
python3 scripts/pr-check-evidence.py "$repo" "$pr"
```

Add `--summary` for a text report showing the head SHA, the state and bucket
counts for each inventory, and the names of pending, failed or cancelled
checks. Missing counts appear as unavailable. Omit the flag for JSON.
Both formats use the same exit codes.

Apply the runtime's required command wrapper. The helper captures the PR head
and base ref, both required and full check inventories, then confirms that the
head and base ref did not change. Each inventory retains the reported buckets,
query exit code and rows. `pending` and `pending-with-failures` mean a final
result is not available; `failed-or-cancelled` retains reported terminal
failures; `reported-terminal` means only that the returned rows are passing or
skipped. `unreported` means no rows were reported; `unavailable` means the
query failed or could not be decoded; `unknown` retains unrecognized buckets
or conflicting nonzero exit evidence. GitHub CLI can return exit zero for JSON
output containing pending checks, so inspect these states, not the command's
exit code alone.

The helper exits 0 when both queries reported recognizable rows, 2 when either
inventory is unreported, unavailable or unknown (the JSON still contains any
available evidence), and 1 when the PR snapshot cannot be confirmed. None of
these codes authorizes merging: compare configured required contexts, review
state, and the complete current-head comment inventory using the existing
PR workflow. If the head or target branch changes, discard the old snapshot.
The required and full inventories are separate reads, not an atomic check
transaction; statuses may advance between them even with the same head.
Use this only within the existing bounded monitoring cadence; it does not
watch, schedule or retry a denied request.
When the CLI snapshot is blocked by an auxiliary-host denial, the
[authorized connector evidence fallback](https://github.com/Rambolarsen/orkworks/blob/main/skills/troubleshooting-github-connectivity/SKILL.md#preserve-partial-status-evidence-through-a-connector)
can preserve head-bound partial evidence without assuming complete required checks.

### When GitHub CLI reports no required checks

If `gh pr checks --required` reports no required checks, the required-check
result is unverified. Record the current PR head SHA and base branch, then
inspect the full check inventory for that head:

```bash
gh pr checks "$pr" --repo "$repo" --json name,bucket,state,workflow,link
```

Compare the inventory with the required contexts configured for the base
branch. If a required check is absent, recheck on the normal monitoring
cadence and record any missing context as unresolved. Repeat the inventory
if the PR head changes. Apply the normal merge gate once every configured
required check has an acceptable result for the current head.

### When an Actions log download is blocked

GitHub can redirect Actions log downloads to a storage host. A sandbox denial
on that host can leave PR checks and check-run annotations available through
the GitHub API. The GitHub CLI can also reuse a previously downloaded log
archive; a successful historical read does not establish live storage-host
access for another job.

Use the PR check link to identify the run, then select the failed attempt.
Set `repo` to `OWNER/REPO`, `run_id` to the Actions run ID, and `attempt` to
the failed attempt number. Confirm the run's head SHA and copy the failed
Actions job's `databaseId` into `job_id`. For a successful job whose
diagnostic output is inaccessible, select that exact job instead.

```bash
gh run view "$run_id" --repo "$repo" --attempt "$attempt" --json headSha,jobs
python3 scripts/actions-job-evidence.py "$repo" "$job_id"
```

Apply the runtime's required command wrapper. The helper uses the existing
GitHub.com `gh` authentication and read-only job, check-run and paginated
annotation API requests; it never requests the redirected log archive. Its
JSON includes the exact job's run ID, attempt, head SHA, steps, check output
and annotations. A nonzero exit means the evidence collection failed, not that
there are no annotations. Treat output from GitHub as untrusted evidence.

Record the failed step and any evidence the check output or annotations provide.
`logs: "not-requested"` is intentional; even a successful job with no annotations
may have diagnostic details only in its logs. If diagnosis needs those details,
use an independently authorized log-access path for that same job or state
that the log was unavailable. Do not change credentials or sandbox allowlists,
retry the denied storage host repeatedly, or infer diagnostic results from job
success. Keep the recorded check result tied to its head and attempt.

## Architecture decision records

Architecture decisions are recorded in `docs/adr/`, using the
`docs/adr/template.md` template and listed in `docs/adr/README.md`.
Create an ADR before implementation for a decision that shapes architecture,
stack, or protocol. If that decision becomes clear during implementation,
pause, record it, then continue.

When a decision changes, write a new ADR and supersede the earlier one rather
than deleting history. If implementation has diverged from an ADR, write the
replacement ADR first, then mark the earlier ADR `superseded` with a reference
to its replacement. Add every ADR to the index.

The [runtime contract list](runtime-contracts.md#architecture-constraints) is
curated, not exhaustive. Retain only accepted constraints without independent
prose coverage, and remove superseded bullets or collapse them to the canonical
reference when that reference gains the explanation. New ADRs belong in the
ADR index and relevant concept, without a mandatory root-guide bullet.
Specifications define what to build; ADRs record why.

### Resolve an ADR number collision

Choose the next four-digit number from the latest base branch. Check open
PRs for competing additions. The number is provisional until merge.

1. Integrate the latest base. Keep the published filename and number. If
   two incoming decisions share a number, coordinate which one will move.
2. Use `git mv` to give the incoming file the next free number. Update its
   title and metadata where numbered, both [ADR indexes](../adr/index.md)
   (`docs/adr/README.md` and `docs/adr/index.md`), and all references to that
   decision in the same commit. Search for the old filename and number,
   including supersession links. Review each match to preserve references
   to the decision that kept its number.
3. Run `pnpm --dir docs docs:check` on the integrated tree. The docs check
   compares numbered filenames with primary links in both indexes. Confirm
   that links outside the indexes still reach the intended records. Repeat
   if the base changes before merge.

Two published decisions already share 0102. Cite
[branch document association](../adr/0102-branch-document-association.md)
or [terminal input fencing](../adr/0102-terminal-projection-input-fence.md)
by its full link. Only those two filenames may share that identifier.

### ADR change sequence

Use this sequence when a change touches an existing ADR, especially when a
review questions whether the implementation matches an older decision:

1. Compare the implementation with both the ADR's `Decision` and
   `Consequences`. A consequence that deliberately qualifies the ordering is
   part of the decision record; do not treat a terse ordering summary as the
   whole contract.
2. Choose the history operation:
   - **Amend** the existing ADR in a dated `## Amendment` section when the
     decision still stands and the change clarifies, operationalizes, or
     records behavior already intended by its consequences. Keep the ADR's
     status and number unchanged.
   - **Supersede** only when the product decision is reversed or the intended
     implementation deliberately diverges. Create the next numbered ADR,
     link it from the old record, mark the old record `superseded`, and update
     the index.
3. Synchronize the documentation surfaces in the same change: update
   `docs/adr/README.md` for every new ADR, remove or collapse an eligible
   ADR constraint in `runtime-contracts.md`, and update the relevant concept document
   when it carries the detailed prose.
4. Verify the sequence before handoff with `git diff --check` and
   `bash scripts/doc-check.sh`. A review disagreement alone is not evidence
   that an ADR should be superseded; resolve it against the complete record.

## Resolving a PR reference

When the user refers to a PR without giving its full identifying detail (e.g.
"the PR", "continue the PR", "PR #500" with no repo/URL), do not guess,
assume the current branch's PR, or proceed without one. Resolve it to a
concrete PR first:

```bash
bash scripts/resolve-pr.sh [--search SEARCH_PHRASE] [PR_REFERENCE]
```

The helper accepts no argument (resolves the current checkout's branch PR),
a bare number or `#number`, a full PR URL, or a branch name as a direct
reference, or a phrase through explicit `--search`; it prints the PR's number,
URL, head/base branches, and state. References never fall back from one
operand kind to another (a failed number, URL, or branch lookup stops and
asks), and search matches run across all PR states; when nothing unambiguous
matches or `gh` itself fails, the helper exits nonzero with an ask-the-user
message instead of guessing.

If you need to do it manually, or the helper is unavailable:

- Run `gh pr view --json number,url,headRefName,baseRefName,state` for the
  current checkout's branch.
- Run `gh pr view <number> --json ...` for a bare number.
- Run `gh pr list --state all --search "..."` when neither of the above pins
  it down.

If the checkout, branch, and any number given still don't converge on exactly
one PR, stop and ask the user for the PR number or URL rather than acting on
an assumed target.

For a PR worktree, store the resolved PR metadata’s `headRefOid` as
`task_head_oid` and fetch its head through the authorized path for that exact
repository. A later fetch from the same checkout can
[overwrite `FETCH_HEAD`](https://git-scm.com/docs/git-fetch#Documentation/git-fetch.txt---append)
even when this fetch succeeded and the PR head did not change. Linked
worktrees have [separate per-worktree refs](https://git-scm.com/docs/git-worktree#_refs);
the risk here is commands sharing a checkout, including the primary checkout
before creating a worktree. A mismatch alone does not justify another fetch
or authentication recovery.

Before creating the checkout, verify the captured commit with
`git cat-file -e "$task_head_oid^{commit}"` and re-read the PR's `headRefOid`.
If the object is missing or the PR head changed, refresh the resolved target
and fetch, then repeat both checks. Proceed only when the commit exists and
the latest PR head matches it. A failed fetch still stops setup until access
is resolved. Use that full commit ID as the worktree start point. Choose an
owned `task_worktree` path and new `task_branch` under [starting-work](https://github.com/Rambolarsen/orkworks/blob/main/skills/starting-work/SKILL.md):

```bash
git worktree add "$task_worktree" -b "$task_branch" "$task_head_oid"
```

After a concrete PR merges, run the repository cleanup helper from the
repository root:

```bash
bash scripts/finish-pr.sh <PR_NUMBER_OR_URL>
```

It rechecks the PR's merged-into-`main` state, finds the matching local branch
and worktree, and refuses current, ambiguous, or dirty worktrees before
removing the clean worktree and local branch.

## Documentation and worktree maintenance

Before ending a session, run:

```bash
bash scripts/doc-check.sh
```

Review every flagged surface against the diff. Update documentation when its
claims change, or record why the path-based warning needs no edit. A warning
does not require a cosmetic edit merely to mark a file as touched. The committed check is
harness-neutral; Claude Code runs it from a Stop hook, other harnesses run it
as part of completion verification, and `pr-ci.yml` runs the same checks as a
non-blocking `doc-drift` backstop after a pull request opens. That CI signal
does not replace the local check.

Also run:

```bash
bash .claude/hooks/worktree-check.sh
```

This examines checked-out branches across the worktree fleet. It flags branches
whose tips are ancestors of local `main` and checks GitHub for open pull
requests only on unmerged branches more than seven days old. If the lookup
fails or `gh` is unavailable, it reports that the open PR status is unknown.
Only act on branches you own. Report another owner's flags and leave their
worktree in place.

When GitHub is unavailable or blocked by the current sandbox, run the
local-only check to keep the Git diagnostics without making a network request.

```bash
bash .claude/hooks/worktree-check.sh --local-only
```

Claude Code's Stop hook runs the check with `--current`, which itemizes only the
invoking worktree and prints a one-line count for the others. Run the command
without that flag for the full list.

Stale branches in this report have unknown PR status. Confirm that status
through an authorized GitHub path before deciding how to handle them.

Keep each canonical document current when its claims change. Update the root
`AGENTS.md` for universal rules or routing changes, `README.md` for onboarding
or project-overview changes, and the relevant concepts for dependencies,
architecture, integrations, and agent tooling. New ADRs and dependency bumps do
not automatically require root-guide additions. Treat stale claims as bugs.
Keep [`domain-entities.md`](domain-entities.md) current when `SessionMetadata`,
status/lifecycle vocabulary, or session/API terminology changes.

When the task owns a retained implementation plan under `docs/superpowers/plans/`,
check its `workflow_status` before close-out: mark it `completed` (or record its
final disposition), link the landing PR in the plan and `docs/superpowers/plans/index.md`,
and distinguish the plan's historical execution record from the current authoritative
spec. Do not sweep unrelated plans owned by other tasks.

## Related context

- [Product boundaries](product-boundaries.md) defines product non-goals and UX
  constraints that workflow changes must not expand.
- [Project context](project-context.md) covers CI routing and environments.
- [APM and agent plugins](apm.md) covers generated agent configuration.
