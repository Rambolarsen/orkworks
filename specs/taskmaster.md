# Taskmaster — Cross-Session Coordination Spec

Status: accepted
Date: 2026-06-19

## Summary

Taskmaster is the workspace-level coordination layer in OrkWorks.

Peons observe individual sessions and normalize what is happening. Taskmaster consumes those reports together with Git context, capacity, harness configuration, recommendation history, and user preferences, then proposes the best next action.

The core relationship is:

```text
AI session
    ↓ terminal output and explicit agent metadata
Peon
    ↓ normalized session state and events
Taskmaster
    ↓ evidence-backed next-step recommendation
User
    ↓ explicit approval
OrkWorks
    ↓ starts, focuses, or resumes a session
```

Taskmaster does not perform implementation or review work itself. It decides what kind of work should happen next, recommends the most suitable harness/model, and prepares the handoff for user approval.

This spec introduces **Taskmaster** as an approved OrkWorks product term. It supersedes the earlier naming restriction in `specs/orkworks-mvp.md` that Peon must be the only fantasy-themed product term. Normal engineering terminology should still be used for all other concepts.

## Motivation

Session observability is useful, but observation alone still leaves the user coordinating the workflow manually.

A Peon may report:

- implementation is complete
- tests passed
- the session is waiting for review
- a command failed repeatedly
- the session needs a product decision

Without a coordination layer, the user must interpret every report, choose the next workflow step, select a harness/model, create the next session, and write the handoff prompt.

Taskmaster turns normalized session state into an actionable recommendation.

Example:

> The implementation session reports that the change is complete and tests pass. No independent review exists. Start a read-only review session using Codex with a strong model before involving the user.

The intended outcome is not full autonomy. It is fewer unnecessary interruptions and better use of cheap and strong models throughout a development workflow.

## Product roles

### Peon

Peon is session-scoped or repo-scoped observation.

A session Peon answers:

- What is this session doing?
- What phase is it in?
- Is it working, blocked, failed, stale, or waiting for input?
- What changed?
- What tests ran?
- What should probably happen next inside this session?
- How confident is the observation?

A repo Peon may summarize repo-level signals (the repo-scoped Peon from ADR 0012), but it does not coordinate sessions.

### Taskmaster

Taskmaster is workspace-scoped coordination.

Taskmaster answers:

- What should happen next across the workspace?
- Does completed work need independent review or verification?
- Should the next action use a cheap model or a strong model?
- Does the next action require a separate session for independent review, verification, or an evidence-backed escalation?
- Is a session blocked on the user, or can another agent perform the next pass first?
- Can another session safely start in parallel?
- Is the suggested action still relevant, or has it been superseded?

### User

The user remains the authority.

The user:

- approves or dismisses Taskmaster recommendations
- decides product and architectural questions
- accepts completed work
- controls merges and destructive actions
- may override model, harness, prompt, or working directory before starting a recommended session

### OrkWorks runtime

The OrkWorks runtime performs approved actions using existing session-management capabilities.

It may:

- focus an existing session
- start a new session after explicit approval
- prepare a handoff prompt
- link the new session to the source session and recommendation
- mark the recommendation as executing or completed

## Design principles

### Peons report facts; Taskmaster recommends transitions

Peons should not decide the cross-session workflow. Taskmaster should not independently reinterpret raw terminal output when normalized Peon metadata is available.

### Recommendations must be explainable

Every recommendation must include evidence and plain-language reasoning.

Bad:

> Start Codex.

Good:

> Start Codex for an independent review. The implementation session reports completion, all 42 tests passed, the change affects retry behavior, and no review session is linked to this work.

### Review-handoff preview design (#1899)

> **Status: retired (2026-12-06).** [#1899](https://github.com/Rambolarsen/orkworks/issues/1899),
> [#2353](https://github.com/Rambolarsen/orkworks/issues/2353), and PR
> [#2737](https://github.com/Rambolarsen/orkworks/pull/2737) were closed as
> `not planned` alongside the ordinary-session transition/launch chain (#66,
> #67, #68, #69). The dormant sidecar Codex capture/custody stack was removed
> in PR [#3090](https://github.com/Rambolarsen/orkworks/pull/3090), and the
> unbundled Desktop preview fixture and offline ordinary-review JS/JSON
> fixtures were removed; [ADR 0122](../docs/adr/0122-startup-sealed-codex-custody.md)
> is marked superseded. Historical design records below are retained for
> provenance.

Before approving a review transition, the user should be able to inspect the
exact source session, proposed reviewer/tool/model, source and reviewer work
locations, selected anchored plan/spec or explicit missing state, and complete
proposed instruction in the existing Recommendations detail. Inspection is
read-only and preserves selected-session, unread and attention state. A shared
branch never substitutes for session or artifact identity.

The [review-handoff preview proposal](../docs/superpowers/specs/2026-11-18-review-handoff-preview-design.md)
contains synthetic wide/narrow mockups and changed/missing-plan behavior.
Material source, reviewer, worktree, artifact or instruction changes invalidate
the inspected approval context; the consuming authenticated action must reject
stale inputs before effects. Refresh is inspection, never approval or retry.

Status: interaction design owner-accepted on 2026-11-18; implementation pending.
Acceptance covers the in-place detail layout, full instruction expanded by
default and refresh-before-approval behavior, not runtime implementation.
This changes neither the existing selected-session fixed review prompt nor
#610's exact-plan, capability and implementation gates. It adds no launch route;
ordinary session creation remains subject to its explicit Start contract.

The [production preview binding proposal](../docs/superpowers/specs/2026-11-19-review-handoff-binding-design.md)
defines the authenticated read and consuming Start design accepted by the
owner on 2026-11-19. Acceptance covers ordinary plan-review/current-root scope,
volatile inspection/cache bounds, visible status validation and reference-only
artifact transport; source/attempt codecs and runtime implementation remain gated.
It does not implement a review recommendation type or change passive accept.

The [source/admission contract](../docs/superpowers/specs/2026-11-19-review-source-qualification-design.md)
is owner-accepted with offline logical epoch/registry/admission fixtures; it does
not qualify actual source custody, physical storage or runtime Start. The
[typed launch-input contract](../docs/superpowers/specs/2026-11-19-review-launch-input-design.md)
defines the owner-accepted ordinary plan-review proposal, narrow configuration
and prepared-input byte/digest rules with offline logical qualification. Actual
source/native/storage and Start integration remain unqualified; automatic #66 intent producers, effective configuration
leaf codecs, capability evidence and actual launch behavior remain gated.

The [effective configuration-leaf contract](../docs/superpowers/specs/2026-11-20-review-configuration-leaves-design.md)
defines the owner-accepted stock-catalog bytes, owned integration resource
coverage and exact command/source joins with offline logical qualification.
No collector, adapter inventory, native profile or launch path is qualified
by that logical component evidence.

The [Codex capture inventory/custody proposal](../docs/superpowers/specs/2026-11-22-review-codex-capture-design.md)
and [staged qualification roadmap](../docs/superpowers/plans/2026-11-22-review-codex-capture-qualification.md)
under #1966 define the architecture owner-accepted on 2026-11-22: a complete
first-profile resource set, retained read-only observation and shared checked
owner. Initial native descriptor evidence leaves concurrent-spawn custody
unqualified under #1981. No actual collector, mutation coverage, native role or
prepared Start is enabled. A [startup-sealed custody-owner amendment](../docs/superpowers/specs/2026-11-22-review-codex-custody-owner-design.md)
records the owner-approved process-lifetime and bootstrap design for bounded
macOS qualification under #1981. [ADR 0122](../docs/adr/0122-startup-sealed-codex-custody.md)
records the decision. The actual worker boundary and production activation
require separate evidence and approval.

### Independence is valuable

When recommending review, Taskmaster should prefer a new session and, where practical, a different harness or model family from the implementation session.

Independence is a preference, not a hard requirement. Capacity, cost, local availability, and user configuration may justify reusing the same provider.

### Strong models should be used deliberately

Taskmaster should preserve expensive or premium models for work where they provide disproportionate value, such as:

- architecture review
- high-risk code review
- difficult debugging after cheaper attempts fail
- security-sensitive analysis
- resolving conflicting findings

### The user should be interrupted at the right time

Taskmaster should route mechanical review, verification, and summarization through agents before asking the user to inspect work.

It should still involve the user immediately for:

- product decisions
- ambiguous requirements
- credentials or permissions
- destructive actions
- merge approval
- conflicting high-confidence reviews
- acceptance of high-risk changes

## Scope for v1

Taskmaster v1 ships passive deterministic workflow-improvement recommendations
(`improve_workflow`, from recurring Peon/agent observations) and simplified
read-only CLI Brain analysis (see
[ADR 0133](../docs/adr/0133-simplified-read-only-brain-analysis.md) and
[#3045](https://github.com/Rambolarsen/orkworks/issues/3045)) on the fixed
desktop Recommendations surface.

**Owner decision (2026-12-06, ADR 0133 / #3045):** The legacy multi-engine
Brain analysis pipelines — background/manual proactive discovery
(`/taskmaster/analyze`), manual workflow assessment (`/taskmaster/assess-workflow`),
legacy run-status polling (`/taskmaster/run-status`), multi-call readiness and
improvement engines (`/taskmaster/readiness`, `/taskmaster/assess-readiness`,
`/taskmaster/assess-and-suggest`, `/taskmaster/improvement`,
`/taskmaster/improvement/cancel`), recommendation audit generation
(`/taskmaster/audit/recommendations`), and LLM rollup clustering — are **retired**
and removed in favor of the single read-only CLI Brain analysis engine
(`/taskmaster/brain-analysis`, `/taskmaster/brain-analysis/cancel`). Historical
persisted `cleanup`, rollup, and legacy assessment records remain deserializable
for backward compatibility (with fail-closed access-narrowing redaction in
`assessment_access.rs`), but no new legacy records are generated.

**Owner decision (2026-12-06):** The automatic ordinary-session transition and
session-launch recommendation chain — [#66](https://github.com/Rambolarsen/orkworks/issues/66)
(ordinary verification and independent-review advice),
[#67](https://github.com/Rambolarsen/orkworks/issues/67) (launch-oriented card
fields), [#68](https://github.com/Rambolarsen/orkworks/issues/68) (editable
session creation from recommendations), and
[#69](https://github.com/Rambolarsen/orkworks/issues/69) (ordinary review-result
follow-up) — is **retired** (`not planned`). Ordinary verification,
independent review, fix loops, and PR follow-up are owned inside the coding
session by skills (`verification-before-completion`, `/code-review low`,
`requesting-code-review`, `receiving-code-review`, `babysitting-pull-requests`,
`finishing-a-development-branch`) and GitHub PR review rather than automatic
Taskmaster recommendation producers. Separately gated orchestrated multi-agent
runs and run-scoped evaluation remain under
[#610](https://github.com/Rambolarsen/orkworks/issues/610),
[#738](https://github.com/Rambolarsen/orkworks/issues/738), and
[#744](https://github.com/Rambolarsen/orkworks/issues/744).

Historical ordinary-transition scope below is retained for provenance:

- consuming normalized session metadata and events
- evaluating deterministic coordination rules
- ranking suitable harness/model choices
- proposing the next workflow action
- preparing a handoff prompt
- persisting recommendation lifecycle and history
- presenting recommendations in the desktop UI
- starting or focusing a session only after explicit user approval
- linking recommended sessions back to their source session and recommendation chain
- preventing duplicate and looping recommendations

## Out of scope for v1

Taskmaster v1 does not:

- start sessions without user approval
- type into existing terminals
- approve commands
- merge, rebase, reset, stash, or delete work
- declare work accepted on behalf of the user
- perform arbitrary task decomposition
- maintain a Jira-style task board
- replace Peon session observation
- manage the coding tool’s conversation context, compaction, or refresh, or recommend a replacement session merely because of conversation size, age, compaction, or suspected stale context (any future manual/opt-in fresh-session continuation stays under the separately gated [#3509](https://github.com/Rambolarsen/orkworks/issues/3509) extension, without reopening automatic ordinary-session recommendations)
- parse all raw terminal output independently of Peon
- run an unrestricted autonomous multi-agent swarm
- create or clean up Git worktrees outside the separately gated proposed ordinary-child orchestration extension
- send review findings into a running terminal automatically
- keep chaining sessions indefinitely

## Coordinator design gate

The data-only coordinator foundation from
[#604](https://github.com/Rambolarsen/orkworks/issues/604) and
[#606](https://github.com/Rambolarsen/orkworks/issues/606) is implemented.
It persists definitions and approvals without runtime authority. The former
brokered coordinator and confined runner are historical proposals, retained in
[ADR 0064](../docs/adr/0064-bounded-taskmaster-coordinator.md) and the
[old runner design](../docs/superpowers/specs/2026-09-25-master-session-parallel-runner-design.md).

### Proposed ordinary-child orchestration extension

[ADR 0077](../docs/adr/0077-taskmaster-orchestrated-child-sessions.md) and
[#610 scope alignment](../docs/superpowers/specs/2026-10-04-taskmaster-orchestration-scope-design.md)
record the replacement direction. This section is a proposed extension to the
accepted v1 recommendation contract. Its product/architecture scope is accepted;
detailed component review, capability evidence and scoped execution-plan
approval remain required.
It enables no runtime API and does not change v1's per-action approvals.

#### First milestone — one Codex research round trip

Prioritize one observable round trip before parallel batches, execution tasks,
parent rotation or production recovery qualification. Use a disposable fixture
and a pinned Codex build. Keep the approval, identity, isolation, evidence and
cleanup rules below. This milestone grants no native run or production authority.

1. Verify one scripted parent turn first. On a correlation rejection, distinguish
   an event before turn start, a missing turn ID and a mismatched ID. Record only
   fixed reason and event categories, with an unknown fallback. Keep strict
   rejection and omit raw frames, identifiers and message content.
2. In a separately approved trial, the parent proposes one read-only research
   task. After exact-plan approval, OrkWorks launches one ordinary child with
   a live-child ceiling of one. Ask it to read a fresh value from a fixture file
   in its assigned worktree. Keep the value out of both prompts.
3. Verify the child report belongs to that assignment and the same parent
   receives it through the verified event channel. Require the parent to return
   the value in its version-bound result. Compare it with the fixture and check
   that the worktree is unchanged. Show the child under its parent in OrkWorks
   with the matching result state. Finish through the research-only UI action.
4. Repeat in a fresh approved run with a different value. Require both runs to
   succeed with one child each. In offline controls, deny approval and verify
   zero launches, then replay a stale report and verify no result advances.

A parent-only probe, simulated child or terminal transcript cannot satisfy this
milestone. Record the last verified step on failure and stop without automatic
retry. Passing demonstrates this path only. The remaining #610 release criteria
still apply.

#### Research execution strategy

[ADR 0163](../docs/adr/0163-native-delegation.md) defines an approved offline
selection model for research. The first milestone above and existing plans always
use ordinary sessions. No native launch, schema or UI change is enabled.

Before approval, prefer a native subagent only for one read-only research
task in the parent's harness. Writing, independent resume, a separate worktree,
a different harness or an independent review requires an ordinary session.
Use the ordinary route when native evidence is incomplete. That choice
still requires all ordinary-session checks and approval.

For the exact harness build and configuration, require verified evidence of
all six capabilities together.

- Block unapproved spawns, nested delegation, new instructions and follow-up
  turns before they take effect, including when the approval hook is unavailable.
- Bind one child to the current parent generation, run, revision and assignment.
- Restrict reads to approved inputs and prevent writes.
- Enforce the approved concurrency and resource limits.
- Confirm termination after cancellation. An interrupt request alone is insufficient.
- Deliver a verifiable child result to the same parent. A completed spawn,
  idle notification or parent-authored summary alone cannot settle the task.

Bind the route and qualification evidence to the reviewed plan. Revalidate
before dispatch. If evidence changes or the route becomes unavailable, stop
and require a new review. Never switch routes under an existing grant.
After an ambiguous dispatch, hold capacity until reconciliation proves the
child has stopped. Reject stale or duplicate reports without repeating work.
Keep native activity under the parent and omit raw tool arguments and
messages from diagnostics.

#### Run and plan authority

A user explicitly creates an orchestrator run with an immutable reviewed
bootstrap, goal and live-child ceiling. The parent coordinates; investigation,
implementation, review and verification are delegated to ordinary sessions in
the existing selected-workspace sidecar and metadata store. One terminal is
selected. No child sidecars or cross-instance authority are introduced.

Each exact immutable plan revision declares tasks, prompts/configuration and
input digests, harness/model identities, ordered batches, dependencies, the
clean repository/base revision, worktree paths/branches and concurrency cap.
Electron-main approval is required before any plan-owned branch, worktree or
child is created. A run planning bearer cannot approve work; launches require
the separate server-held grant for that exact revision and fresh revalidation.
The [preparation contract](../docs/superpowers/specs/2026-10-04-orchestrator-preparation-design.md)
governs run/grant identity, numeric bounds, admission fencing and recovery.

Successful research ends that plan's launch grant while the same parent's
planning authority continues to synthesis and an execution proposal. Every new execution plan needs its own exact-plan approval; research
completion never transfers approval into that new plan. Only one
revision holds a launch grant per run. All nonterminal children from every plan
and unattached reservations consume the run cap, even after a task/plan result.
Final execution completion or run cancellation revokes run authority. After
completed research, exact version-bound UI finish can complete a research-only
run or decline execution, including a no-go conclusion; it revokes all authority,
is allowed only before execution approval, invalidates pending proposals and
requires settled reservations and no interrupted allocation. This is coordination completion, not result acceptance. Parent
end and workspace/sidecar changes revoke volatile authority and pause the run.
Exact-identity UI resume restores fresh authority, with exact-plan reapproval
before launches and no automatic replacement parent or child relaunch.

Independent chains use separate approved worktree groups. Dependent reuse
within a plan requires a terminal predecessor and explicit user quiescence
acknowledgement, not OS proof; no cross-plan reuse or automatic integration is
introduced. Owned-child resume serializes with successor admission and enforces
current group ownership and live-child capacity. Successor reservation durably
transfers ownership and denies predecessor resume thereafter, even once the
successor ends; a pre-handoff resume invalidates earlier quiescence evidence.
Resume cannot retry a task or revive a grant. Allocation intent and one task reservation are durable before
mutation/spawn. Duplicate requests cannot launch twice; ambiguous recovery
blocks admission rather than guessing or retrying. A failed/blocked task pauses
launches. Added/retried work requires a new approved revision.

Repository family identity is governed by [ADR 0080](../docs/adr/0080-repository-identity-across-worktrees.md)
and tracked as a separate registry substrate in [#810](https://github.com/Rambolarsen/orkworks/issues/810).
It supplements rather than replaces the selected workspace path identity and
lease: every run binds both the registered repository family and the exact
source worktree. The immutable bootstrap and child assignments carry complete
descriptors; the run definition and every exact plan binding retain their
digests. Fresh discovery must revalidate those bindings at every admission,
allocation, mutation, spawn and resume boundary. Missing, unsupported, changed
or mismatched identity fails closed. #810 does not enable orchestration; the
consumer contract and platform evidence remain gated before #610 runtime work.

An authenticated turn receipt, the explicit UI ready-for-review action, or
terminal reconciliation permits an exact version-bound parent result. Only
that explicit coordination result advances declared dependencies. Process exit,
terminal text, hooks and research reports alone do not prove success; a parent
result is neither independent quality review nor user acceptance. Missing,
stale, conflicting or oversized evidence cannot advance undeclared work.

The [role contract](../docs/superpowers/specs/2026-10-04-agent-role-configuration-design.md)
requires version-specific evidence for correctly applied native guardrails and
content delivery under [#740](https://github.com/Rambolarsen/orkworks/issues/740).
The owner-approved [practical assurance amendment](../docs/superpowers/specs/2026-11-02-native-role-guardrails-design.md)
permits explicitly disclosed instruction-only limits and residual ordinary-user
access; it does not require proving every bypass impossible. Unknown required
mapping/delivery still blocks support; no existing profile is promoted to
implemented support by this clarification. Unverified profiles block launch
without silently widening access. Automatic
parent continuation needs a verified machine-readable event/wait channel; a
live PTY is insufficient. Roles, skills and scoring do not grant authority.
Collection, persistence, replay, retention and deletion must obey the reviewed
finite contracts and preserve referenced ownership/evidence; exhausted bounds
block admission instead of dropping recovery proof.

This is a workflow/coding-tool boundary, not native confinement or OS process
authentication. Ordinary host permissions and logins remain; same-user
processes may inspect/replay environment bearers and may directly call the
unauthenticated ordinary `POST /sessions` route. The UI token remains in
Electron main and the sidecar, withheld from renderer and coding-tool
environments. Native confinement, credential isolation, hard resource budgets,
recursive delegation and automatic integration are outside this slice.
ADR 0060's independent-instance cleanup/replacement proof remains unchanged.

Worktrees and children remain for ordinary management/manual integration after
plan completion, cancellation or parent exit. Orchestration never transfers
edits, commits, merges, rebases, pushes, changes existing branches or deletes
branches. The initial slice does not automatically clean up worktrees; any
later separately reviewed removal must be clean, quiescent and plan-owned.
Product/architecture decisions, ambiguous requirements, credentials/permissions,
destructive actions, Git mutation or merge approval, conflicting high-confidence
results and high-risk acceptance remain mandatory user escalations.

#### Proposed bounded fresh-session continuation extension (#3509)

[ADR 0146](../docs/adr/0146-bounded-fresh-session-continuation.md) and the
[bounded fresh-session continuation design](../docs/superpowers/specs/2026-12-16-bounded-fresh-session-continuation-design.md)
propose an opt-in extension for rotating long-running tasks to a fresh native
conversation at a natural checkpoint using a compact, digest-bound handover
artifact grounded in [#3508](https://github.com/Rambolarsen/orkworks/issues/3508).
Within an orchestrated child task, continuations preserve one logical
reservation (`reservationId`), frozen `assignmentTaskVersion`, exact plan/role
configuration, and worktree ownership across ordered `continuationIndex` slots,
permanently fencing predecessor capabilities and resume once a successor slot
is reserved. Default orchestrated rotation remains manual (`manual_only`) with
explicit user quiescence acknowledgement; opt-in exact-plan
`auto_on_terminal_checkpoint` (bounded `maxContinuations` 1–4, default `0`)
rotates only after a valid handover commit, observed predecessor terminal exit,
and atomic capability revocation, explicitly disclosing the coding-tool-exit
boundary. Ordinary sessions remain manual/assisted through existing explicit
Start authority with no Taskmaster recommendation producer. Handover commits
and predecessor exits never advance task dependencies; fresh orchestrator-parent
rotation is specified separately in [#3534](https://github.com/Rambolarsen/orkworks/issues/3534)
([ADR 0147](../docs/adr/0147-bounded-orchestrator-parent-rotation.md),
[parent-rotation design](../docs/superpowers/specs/2026-12-16-orchestrator-parent-rotation-design.md))
as explicit UI-only replacement (`manual_only`) keeping durable run state
authoritative and permanently fencing prior parent authority. Both extensions
are proposed only and grant no runtime implementation or adapter launch approval.

The [ordinary-child baseline](../docs/superpowers/specs/2026-09-26-taskmaster-orchestrated-child-sessions-design.md),
[hierarchy work specification](../docs/superpowers/plans/2026-10-04-agent-hierarchy-work-specification.md)
and [scoped baseline handoff](../docs/superpowers/plans/2026-09-26-taskmaster-orchestrated-child-sessions.md)
define the review sequence. Documentation alignment is not launch eligibility
or approval of runtime implementation.

The [pair resource-assurance contract](../docs/superpowers/specs/2026-11-24-pair-resource-assurance-design.md#scoped-resource-assurance-acceptance--2026-11-24)
and [ADR 0118](../docs/adr/0118-pair-resource-assurance.md) record the owner-accepted
2026-11-24 resource reduction for further qualification: hierarchy 1 GiB and one
shared auxiliary 2 GiB logical file-length high-water capacities, plus a fixed
8 MiB SQL arena. Total native disk/memory costs are outside these guarantees.
This does not qualify the mechanism, change source/commit authority, select the
research physical profile or enable runtime work. The [qualification plan](../docs/superpowers/plans/2026-11-24-pair-resource-assurance-qualification.md)
keeps actual coverage, native recovery/durability and activation separately gated.

The [accepted pair build/startup recipe](../docs/superpowers/specs/2026-11-24-pair-build-startup-design.md#scoped-build-and-startup-acceptance--2026-11-24)
and [ADR 0119](../docs/adr/0119-pair-build-startup-custody.md) select, for further
qualification only, a shared Windows candidate with memory-management macro
undefinition and one early allocator bootstrap. Unpaired SQLite memory
reclamation can change and requires compatibility evidence. No compiler flag,
bootstrap or runtime behavior is enabled by recording this decision; actual
build/startup/source/native/activation gates and spent execution budgets remain.

## Inputs

Taskmaster evaluates workspace-level state from the following sources.

### Session snapshots

From `.orkworks/sessions/<session-id>.json` and the backend session registry:

- lifecycle status
- observed status
- phase
- task description
- summary
- next action
- question and suggested options
- files touched
- commands run
- test status and summary
- metadata source and confidence
- working directory
- branch and worktree context
- harness and model
- context usage where available
- source recommendation or parent session

### Session events

From `.orkworks/events/<session-id>.ndjson`:

- meaningful progress
- waiting and blocker transitions
- test runs
- failures
- completion
- review findings
- user decisions

### Git context

- repository root
- branch
- working directory
- worktree identity
- dirty state
- changed file count
- shared-working-directory conflicts

### Capacity and cost

- healthy, degraded, capped, unknown, or disabled state
- reset time where known
- local, low, medium, high, or premium cost tier
- current active sessions per harness/model

### Harness configuration

- task fit
- model capabilities
- configured commands
- review suitability
- cost preferences
- provider availability

### Recommendation history

- active and completed recommendations
- prior review attempts
- prior verification attempts
- dismissed recommendations
- chain depth
- model/harnesses already used

### Workflow observations

From the shared workflow-evidence module (`workspace_observations`), not from raw event or terminal text:

- immutable `WorkflowObservation` records: `id`, `sequence`, `sessionId`, `observedAt`, `kind`, `description`, optional `problemArea`, `evidence`, `reportedImpact`, `source`, `confidence`, `fingerprint`
- accepted within the active workspace only, ordered by `sequence`

Taskmaster reads workflow observations for a different purpose than session snapshots: session snapshots (including the current-summary snapshot — `summary`/`summarySource`/`summaryConfidence`/`summaryObservedAt`, see `specs/orkworks-mvp.md`) describe current work for coordination and handoff prompts; workflow observations describe durable friction used only to propose workflow improvements. Taskmaster never parses activity-summary prose to manufacture workflow evidence, and it never mutates or amends a stored observation. See [ADR 0042](../docs/adr/0042-workflow-observations-replace-summary-checkpoints.md) for the full rationale.

The accepted [SQL observation-origin contract](../docs/superpowers/specs/2026-11-08-sql-observation-origin-capture.md)
keeps the public immutable observation value and existing store authority.
Its private strict codec/data reader, sealed original final-scan claim and shared
SQL read admission are implemented. SQL opening/legacy refusal is qualified
separately from producer persistence and Workflow deletion integration, which
remain pending. Parsed records and checked data reads do not mint assessment
input authority. No production producer, observation backfill or SQL assessment
activation is enabled.

### User preferences

Examples:

- preferred reviewer harness
- whether independent model families are preferred
- maximum recommendation chain depth
- maximum premium-model usage
- whether low-risk verification suggestions should be suppressed
- actions that always require direct user involvement

## Evaluation triggers

Taskmaster reevaluates when:

- a session snapshot changes materially
- a session lifecycle state changes
- a Peon changes `observedStatus`
- a new session event is appended
- a recommendation is accepted, dismissed, completed, or superseded
- capacity state changes
- Git context changes materially
- a linked child session finishes
- a workspace is opened and persisted recommendations are restored
- a periodic stale-state check runs

Cosmetic metadata changes should not cause reevaluation.

## Recommendation types

Initial recommendation types:

- `start_review_session` — create an independent, read-only review pass
- `start_verification_session` — run tests, checks, or evidence gathering without changing implementation
- `start_fix_session` — address findings from a review or verification session
- `resume_source_session` — return findings to the original session for continued work
- `wait_for_capacity` — postpone a model-specific action until capacity resets
- `avoid_parallel_session` — warn against starting more work in a shared dirty workspace
- `archive_completed_session` — suggest clearing completed runtime clutter after downstream work is complete
- `improve_workflow` — passive, evidence-backed suggestion to update instructions, a skill, a test, tooling, or documentation, derived from correlated `WorkflowObservation` records (see "Workflow-improvement recommendations" below)
- `cleanup` — passive, audit-derived proposal to dismiss proposed workflow recommendations that no longer qualify for their evidence (see "Recommendation audit" below)

Recommendation types describe intent. The shared recommendation engine selects the best available harness/model for intents that require a new session.

## Initial coordination rules

> **Status: retired for ordinary sessions (2026-12-06).** The ordinary-session
> transition and launch chain ([#66](https://github.com/Rambolarsen/orkworks/issues/66),
> [#67](https://github.com/Rambolarsen/orkworks/issues/67) launch fields,
> [#68](https://github.com/Rambolarsen/orkworks/issues/68), and
> [#69](https://github.com/Rambolarsen/orkworks/issues/69)) was closed as
> `not planned` without runtime producers. Ordinary verification, independent
> review, review-finding fixes, and PR follow-up are handled in-session by
> coding-agent skills and GitHub PR review. The rules and evidence audits below
> are retained as historical design provenance; separately gated orchestrated
> multi-agent runs remain under #610 / #738 / #744.

### Transition ownership (#66)

The following transition rules are proposed **ordinary-session advice** under
[#66](https://github.com/Rambolarsen/orkworks/issues/66), not a second
orchestrator. They do not create obligations, execute work or give a session
new authority. The [ordinary-child orchestration extension](#proposed-ordinary-child-orchestration-extension)
is the sole owner of declared run tasks and dependency advancement.

| Intent | Ordinary session advice | Approved orchestrator obligation |
| --- | --- | --- |
| Independent review | Recommend a read-only review of the current change when eligible evidence supports it and no current review satisfies the need. | The orchestrator schedules only the review task and subject declared by its exact approved plan; assignment evaluation remains separate from coordination success. |
| Verification | Propose a verification pass when required current evidence is missing or insufficient. The user can verify in the source session rather than launch another. | Only declared verification tasks and their evidence/result obligations may satisfy plan dependencies; inadequate evidence cannot be treated as success. |
| User decision | Existing direct Needs you attention and explicit focus of the exact session; no separate #66 recommendation producer. | Surface the run's mandatory user escalation through its existing plan/approval workflow; no ordinary recommendation resolves or bypasses it. |
| Stronger-model escalation (deferred) | Show existing observed blockage; the user may choose a different model through normal controls. No automatic retry advice in #66. | Failure or blockage pauses launches. Any added/retried task or changed model requires the applicable new exact plan revision and its own approval; no ordinary retry or replacement. |
| Review findings / fix | Propose source-session follow-up or a fresh fix session from current actionable findings, without submitting findings automatically. | A declared fix dependency may proceed only under the exact plan/result contract; undeclared remediation requires a new approved revision. |

For subjects currently governed by a run or with unsettled run ownership,
do not also propose an ordinary launch, resume, fix or retry for that work.
Use the authoritative ownership and result bindings; a session label, branch,
process exit, or inferred parent link is not ownership or completion proof.
If ownership is unknown or conflicting, withhold an ordinary transition until
it is resolved. Existing direct attention and read-only evidence remain
available; this scope does not change their contracts. Run children remain
eligible for ordinary management after the run according to its existing
ownership and terminal-state rules.

Responsibility follows the existing issues: #66 selects evidence-backed
ordinary verification and independent-review intents; [#9](https://github.com/Rambolarsen/orkworks/issues/9)
owns shared tool/model selection;
[#67](https://github.com/Rambolarsen/orkworks/issues/67) owns applicable
recommendation presentation; #68 owns editable preparation and explicit Start;
[#69](https://github.com/Rambolarsen/orkworks/issues/69) owns review-result
follow-up from the applicable current result and correction/invalidation
contract in [#744](https://github.com/Rambolarsen/orkworks/issues/744).
[#610](https://github.com/Rambolarsen/orkworks/issues/610) and
[#738](https://github.com/Rambolarsen/orkworks/issues/738) own orchestration
and its gated component contracts. Do not duplicate the result schema,
selection engine, launch path or coordinator. The existing improve_workflow
and cleanup producers and their type-specific approval effects remain
unchanged.

This scope mapping authorizes no runtime implementation. Each retained intent
still needs a reviewed exact evidence/identity, confidence/unknown,
eligibility, invalidation, explanation and finite chain/retry/deduplication
contract before implementation. Ordinary advice requires per-action approval;
a recommendation or readiness indication alone cannot advance a declared
dependency, accept results or approve a merge.

### Independent review

```text
WHEN an implementation session reports review-ready or completed work
AND applicable current verification evidence is sufficient (or verification is demonstrably not required)
AND no independent review is active or completed for the current change
THEN recommend start_review_session
```

Prefer a strong, healthy model. Prefer a different model family from the implementation session where practical.

### Verification before review

```text
WHEN implementation is reported complete
AND tests were not run or evidence is insufficient
THEN recommend start_verification_session
```

Verification advice takes precedence over implementation-review advice when
required evidence is missing or insufficient. Known failing tests are failure
evidence, not review readiness. A reported completion or absent test failure is
not positive verification evidence. This rule concerns implementation review,
not the separately scoped plan/spec review contract. If a new verification
session is chosen, it may use a cheaper model unless the change is high risk.

#### First verification-advice slice (proposed qualification, #66)

Keep the first candidate to one read-only ordinary-session suggestion:
**Verification needed** for a known required check explicitly reported not
run on one current, attributed change subject. Its purpose is to let the
user choose to verify in the existing source session, not to create a
verification session by default. No generic task tracker, new report type,
test-command discovery, arbitrary shell execution, background inference,
automatic retry, new session launch or change to existing packet eligibility.

The candidate requires all of the following from existing, qualified sources:

- An exact currently available ordinary source session and workspace, with
  settled non-run ownership for that work; an explicit completion/readiness
  report for the same change, not a process exit, idle state or summary prose.
- A freshly validated current change subject bound to that source, including
  the applicable repository/worktree and exact content/change identity.
  A branch, HEAD alone or caller-supplied snapshot string is insufficient.
- A specific applicable required verification check, its known requirement
  provenance and a current, revision-bound explicit `not_run` observation.
  Missing records, unknown applicability, known failed checks, conflicting or
  stale evidence and unqualified source attribution do not qualify. The
  proposal describes what was reported, not a proof that a check did not run.
- No current equivalent verification advice or completion-packet detail for
  the same subject/check, and no qualifying verification already in progress
  or supplied for that exact subject. An unknown duplicate/active state
  withholds the candidate rather than speculating.

Use the existing Recommendations/Actions surface and its explicit source
selection where eligible. Explain the subject, required check and why it is
reported not run, citing current evidence. Inspection/focus alone neither
runs the check nor submits instructions; users may continue manually. Any
future editable separate-session launch stays under #68. A result does not
automatically launch review or imply acceptance. Independent review
recommendation remains a separately qualified #66 slice.

Reuse the existing recommendation lifecycle rather than maintain a second
ledger. The eventual reviewed identity must distinguish workspace, exact
ordinary source, current change subject and applicable check; repeat reads
of unchanged evidence permit at most one active suggestion. Dismissal
suppresses unchanged evidence. Material source, ownership, subject, check
requirement or result changes invalidate/supersede the suggestion before
display or any later preparation; lack of source access withholds it.
Do not reset an approval or create a new suggestion just because a poll
ran, the conversation changed title, or time elapsed. This is a scope-level
guard, not an approved key codec, persistence or launch workflow.

| Qualification case | Expected read-only decision |
| --- | --- |
| Exact settled ordinary subject, explicit completion, known required check, current explicit not-run evidence, no equivalent/active verification | One explained verification suggestion. |
| No exact subject, only summary/idle/exit, unknown applicability or missing evidence | No suggestion; evidence is insufficient. |
| Known passed, failed, active, or conflicting verification evidence | No not-run suggestion; preserve the actual evidence/attention. |
| Same evidence on repeated observation, dismissal, or an existing packet detail for that subject/check | No duplicate or resurfaced suggestion. |
| New subject, stale result, ownership unresolved or run-owned | No stale ordinary suggestion or orchestrated action. |

**Current source qualification: not established.** The implemented
`CompletionPacket` can carry an explicit `NotRun` and supplied snapshot
identity, but its attachment is restricted to an existing eligible
`improve_workflow` recommendation, and its readiness does not prove current
subject or required-check applicability. The existing Recommendations detail
already exposes recorded verification and missing/conflicting evidence; do
not create another card from that projection. The selected-session
[Changes contract](session-git-changes.md) exposes worktree/branch changes
without attributing authorship to a session. Current attention and summaries
are not completion or verification receipts. The proposed ordinary
plan-review source binding and one-shot Peon evaluation capture do not supply
a qualified verification producer. No inspected source establishes all of
the above joins for an ordinary implementation session.

**Status (2026-12-06): retired (`#66` closed `not planned`).** Do not implement
or enable this candidate merely to fill the existing enum or rollout. Ordinary
verification remains owned in-session by `verification-before-completion`,
`AGENTS.md`, and CI alongside existing packet detail and manual verification.

### Deferred stronger-model escalation

The historical `retry_with_stronger_model` rule is deferred outside #66.
The audit found no qualified correlated same-task attempt history. Do not
introduce a new attempt ledger, use repeated status polls as attempt evidence,
or automatically recommend a retry/model change. Users can still choose a
different coding tool or model; shared selection advice for the retained
review and verification intents remains under #9. Revisit automatic
escalation only if existing evidence can establish distinct failures of the
same current work, actual tool/model identity and the reason escalation is
justified, with a separately reviewed scope and approval contract. The
orchestrator's declared-plan failure and new-revision rules are unchanged.

### Review findings

The proposed #69 review-result follow-up remains deferred pending the
[structured review result qualification](#structured-review-result). After
qualification, current actionable findings may justify advising
`resume_source_session` or `start_fix_session`. Prefer returning findings
to the source when available and suitable; a separate fix session requires
its own evidence and approval under #68. Conversation size, age or compaction
is not a reason to replace it. No finding is sent automatically and no
orchestration task is scheduled by ordinary advice.

### User-owned decisions

The existing direct **Needs you** attention and explicit session selection
surface current live blockers. Do not create duplicate
`request_user_decision` or `focus_session` recommendation producers under
#66, infer a specific decision from a generic wait, or fabricate a live wait
from a retained review result. Current conflicting review findings can still
require the user's judgment through #69's evidence/result disposition; an
orchestrator's mandatory escalation remains in its plan/approval workflow.
Product and architecture decisions, credentials, permissions, destructive
actions, merge approval and result acceptance remain user-owned. Taskmaster
must not route these decisions to another coding agent as implementation work.

### Conversation context

The coding tool manages its own conversation history and context refresh. An
ordinary session can take a new user-authorized task after the previous task
is complete or explicitly handed off; users may still choose a new session.
Taskmaster does not monitor context exhaustion or recommend a replacement
session for context renewal. The historical
`start_fresh_handoff_session` proposal is withdrawn under
[#66](https://github.com/Rambolarsen/orkworks/issues/66) and was not implemented.

Independent review, verification and actionable findings can still justify
the separately gated session-transition intents above, based on their own
evidence and per-action approval. Repeated-failure escalation is deferred.
Explicit dependency handoffs in an approved orchestration plan remain subject
to the separate ordinary-child contract.

### Shared workspace risk

```text
WHEN another active coding session would share a dirty working directory
THEN recommend avoid_parallel_session
```

Taskmaster may explain that a separate worktree would reduce risk, but v1 does not create one.

### Completion after review

A future qualified #69 result consumer may indicate readiness for user
acceptance only when current independent review, the exact implementation
subject and all applicable required verification evidence are established
and no unresolved required findings or conflicts remain. A clean report
alone is insufficient. This is read-only advice, not user acceptance or
merge approval; no new readiness producer is enabled by this rule.

## Workflow-improvement recommendations

### Guided completion packets (Phase 1)

Taskmaster may carry an optional `completionPacket` projection on an existing
recommendation. A packet is scoped to exactly one source session, one
workspace-local change subject, and one workspace snapshot. If concurrent dirty
workspace activity makes attribution ambiguous, the packet records
`inconclusive` attribution and cannot claim review readiness.

The packet stores versioned evidence and provenance: source session,
observation time, workspace and snapshot identity, verification command/result
and applicable revision, independent reviewer identity/outcome and revision,
the proposed action, and explicit missing or conflicting evidence. Readiness is
derived and limited to `verification_needed`, `review_ready`,
`findings_need_fix`, or `ready_for_user_review`; the last state means only that
the work is ready for the user to inspect and never means user acceptance.

Packets and their mutations are bound to an immutable revision and evidence
fingerprint. Accept and complete requests must carry the current revision,
fingerprint, and an idempotency key. Prompt, model, scope, role, or evidence
changes create a superseding packet revision, preserve lineage, clear prior
approval, and return the recommendation to `proposed`. Stale, malformed,
cross-workspace, unauthorized, cancelled, or late results are rejected. A
missing target session can be recovered to `proposed` without discarding the
packet evidence.

This projection does not add a second lifecycle system or change the existing
single-active-context and explicit-approval rules. The authenticated
`completion-packet` report only updates an existing recommendation; it cannot
start a session, focus a terminal, edit files, mutate Git, or delegate work.

#### Ordinary transition evidence audit (#66)

The existing guided packet is a useful evidence vocabulary, not a new
session-transition producer. In current source, `CompletionPacket` in
`crates/orkworksd/src/taskmaster/completion.rs` validates the supplied
workspace, source, snapshot, verification/review revisions, evidence
fingerprint and derived readiness. The source-authenticated report
(`SessionApplication::report_completion_packet`) only attaches or supersedes a
packet on an eligible existing single-source `improve_workflow`
recommendation; it rejects version-2/3 inert improvement references and
cannot create an ordinary recommendation or a session. Preserve those
constraints and existing packet readers.

Reuse the existing concepts where independently qualified for the current
ordinary subject; do not add a parallel completion ledger or promote a
source-authenticated report into a verified command/reviewer receipt. A
matching supplied snapshot/revision and digest establish internal
consistency, not that the changed worktree still matches that snapshot.
Packet revision and mutation idempotency protect packet lifecycle, not
ordinary launch/retry chain limits or orchestration ownership.

| Audited decision | Reusable evidence | Limitation / scope |
| --- | --- | --- |
| Verification | Attributed change subject, command, result, applicable revision, missing/conflicting evidence. | `verification_needed` conflates missing/not-run/failed verification, inconclusive attribution and conflicts; it does not prove tests are required or safe to run. Establish a current exact subject and distinguish the reason. A v1 packet has no explicit verification-not-required result. |
| Independent review | `review_ready` reflects supplied passing verification and absent review for an attributed, internally consistent packet. | Require a current subject, qualifying applicable verification evidence (or independently established non-applicability), source readiness and no current active/satisfactory review. The packet alone does not authenticate the verification execution or supply the separate plan/spec-review preview binding. |
| Findings / fix / user review | Review outcome and reviewer identity, applicable revision, `findings_need_fix`, `ready_for_user_review`. | V1 findings are binary, not exact actionable findings; the findings branch does not require independent reviewer identity. A source report of independence is not independently authenticated reviewer evidence. Reuse #69's applicable current result/correction contract under #744; preserve conflicting/unknown states. Readiness for user review is not acceptance. |
| User decision (existing surface) | Current exact-session attention and optional live approval/question reason, not completion-packet readiness. | The direct Needs you surface already exists. A generic wait or summary cannot establish a concrete product/permission decision or grant authority; surface the known blocker without inferring its answer or starting another session. |
| Stronger-model escalation (deferred) | Existing current failure/blockage observations, exact work identity and prior verified tool/model facts where available. | A packet has no correlated same-task attempt history. Repeated failures, actual model/cost identity, distinct attempts and current subject must be established; a workflow-friction report, summary, old completion or repeated status poll is not that evidence. Do not produce escalation advice in #66; revisit only with qualified existing evidence and separate approval. |

The proposed ordinary advice consumer must remain conservative when current
subject, source authority, ownership, evidence applicability or confidence is
unknown, without changing the existing packet readiness projection. Do not
infer either verified success or a specific action from a coarse readiness label. A material subject, result, source/ownership or
proposed-action change invalidates a previously prepared transition; reuse
the existing applicable revision/correction and explicit approval contracts
rather than copying packet approval to a different action. In particular
the separate orchestration dependency contract and #68 launch gate are
unchanged.

This audit narrows #66's remaining work: identify qualified current evidence
for each intent, reuse the existing exact evidence vocabulary and reviewed
bindings, and document only the missing intent-specific semantics. It does not
approve a schema extension, packet eligibility change, automatic producer,
launch route or runtime implementation. Finite transition/retry guards,
precise evidence qualifications and scoped implementation review remain open.

Recursive coordination is outside the proposed ordinary-child slice.
Child-session orchestration remains deferred behind the
[Coordinator design gate](#coordinator-design-gate) and proposed
[ADR 0077](../docs/adr/0077-taskmaster-orchestrated-child-sessions.md). Written
acceptance of that design authorizes only a separate implementation plan and
its review; coordinator implementation still requires that plan's approval.

`improve_workflow` is the passive variant of the canonical recommendation contract described above. It never resumes or focuses an existing session, and it never edits repository files, instructions, skills, tests, or tooling itself — the only exception is through the explicit `accept` action described below, which starts no new session but submits a prompt into a session the user is already running. It exposes one explicit, user-confirmed `accept` action that sends a prompt derived from the recommendation into the user's currently active session, scoped to editing the recommended target surface — it never resumes, reopens, or modifies any session that supplied evidence for it.

### Eligibility

Taskmaster reevaluates five seconds after the latest accepted workflow observation in the active workspace, so a burst of related records can be considered together, and reconstructs its view from persisted observations after a restart. A deterministic evaluator considers a cluster eligible only when it contains at least two distinct observations sharing a fingerprint, each with confidence ≥ `0.6`; high-impact observations additionally require confidence ≥ `0.8`. A single observation, however confident or impactful, never proposal-qualifies — it remains stored as supporting context until a second distinct observation shares its fingerprint.

Two inference results over the same unchanged Peon evidence window count as one observation; a genuinely repeated action produces a later evidence range and therefore a distinct, separately-countable occurrence. Recurrence may span one session or multiple sessions; the recommendation states which. Exact evidence families remain deterministic audit units. A separate bounded rollup layer may combine related proposed exact families; it does not replace exact identity or allow generated prose to become evidence. Observations below `0.6` confidence, and high-impact observations below `0.8` confidence, are not cited or counted, though they may remain stored as supporting context.

New exact-family recommendation IDs (including successors) additionally require
at least two retained qualifying observations whose parsed RFC3339 accepted
age is between zero and 1,209,600 seconds inclusive at one server-owned UTC
evaluation instant. Missing, malformed or future timestamps do not qualify;
both Peon and agent sources use this age rule. Derive new evidence, recurrence,
affected sessions, impact and confidence only from that recent set. Existing
lineage and dismissal-watermark conditions remain necessary. Existing proposed IDs and members of live proposed rollups retain their
update/merge rules and embedded history; no age-based list/get/accept/complete
rejection, automatic cleanup or retroactive count rewrite is introduced. Invalid
evaluation time permits no proposed writes. The accepted
[first #1077 policy slice](../docs/superpowers/specs/2026-11-23-workflow-evidence-policy-design.md)
defines precise compatibility and ordinary Brain application fences.

Carried and newly qualifying evidence on an exact-family `improve_workflow` card
is deterministically bounded during evaluation so pre-trim evaluations cannot
accumulate unbounded embedded snapshots while a card stays `proposed` (or as an
active `rolled_up` member):

- **Pre-trim anti-spam compaction:** Within each session, non-first, non-latest,
  non-highest-impact `peon`-origin entries arriving within the 30-minute
  (`1,800`s) anti-spam window of the previous kept `peon` entry for that session
  are compacted out. `agent`-origin reports, negative clock steps, and
  unparseable timestamps are never dropped by compaction.
- **Snapshot cap:** Each exact-family card retains at most **64** embedded
  evidence entries and **128 KiB** of compact serialized JSON (matching the
  rollup parent evidence cap). When capping drops entries, the evaluator
  deterministically preserves the latest, highest-impact (tie-broken by newest
  `sequence`), and earliest entries in that priority order, fills remaining
  capacity from newest to oldest by `sequence`, and restores ascending
  `sequence` order.
- **Truthful counts and terminal checks:** `recurrenceCount`, `observationIds`,
  `affectedSessionIds`, `sourceSessionIds`, `priority`/`impact`, `confidence`,
  and `reason` are derived strictly from the bounded retained `evidence` so a
  card never claims more recurrences or sessions than its evidence contains.
  When the 64-entry or 128 KiB cap drops entries, `reason` states
  `"<N> retained qualifying observations (capped) across <M> sessions..."`.
  Because every compacted or capped card preserves its highest `sequence`, a
  retained observation triggers a new generation after a terminal predecessor
  only when its `observationId` is absent from the predecessor's evidence and
  its `sequence` exceeds the predecessor's maximum retained `sequence`.

### Identity and rollup contract

New workflow observations may include an optional, short `problemArea`
separate from the user-visible `description`. The sidecar validates and
normalizes this field with Unicode NFKC, Unicode lowercase, trimmed edges, and
every run of Unicode whitespace collapsed to one ASCII space; punctuation is
retained. The fingerprint input concatenates `kind`, one NUL byte (`U+0000`),
and `canonical_problem_area`; new records store
`v2:<kind>:<sha256-hex>`. The field is bounded to a non-empty,
non-control value of at most 120 characters. Explicit overlong values are
truncated; explicit empty or control-bearing values are rejected. Missing
`problemArea` preserves the legacy v1 description-based fingerprint, may be
derived in memory for model context, and is never rewritten during a read.
Wire and persisted values default to `null`.

After exact-family evaluation, only currently proposed exact families are
eligible for a semantic rollup. If a configured Taskmaster model is
unavailable, exact recommendations continue to work and no rollup is
created. A rollup request contains at most 32 family snapshots, three
deterministic representative observations per family (earliest, latest, and
highest-impact when distinct), 96 observations total, eight source-session
IDs per family, and 128 KiB of serialized input. The model response is bounded
to 64 KiB and at most eight clusters, each containing two to eight distinct
supplied family IDs, with a title of at most 240 characters and a summary of
at most 1,000 characters. The sidecar rejects unknown, empty, duplicate,
overlapping, invalid, or cross-target clusters as a whole; no partial rollup
is applied, and a rollup validation failure discards the rollups without
rejecting the rest of the combined response (see
[Rollup proposed change](#rollup-proposed-change)). Cluster and member ordering is normalized before identity is
computed, and the parent ID is `rollup:<sha256-hex>` over sorted member
recommendation IDs. A server-owned evaluation token contains the workspace
instance ID, a monotonic generation within that workspace instance, the
provider/model identity, and a hash of the supplied family snapshot; it is not
model-supplied or persisted as authority. Applying model output requires the
same workspace instance and generation, followed by locked revalidation that
every supplied family is still proposed, has the same evidence snapshot, and
has no changed active parent. Stale output is discarded without changing exact
recommendations or observations.

`RecommendationStatus` includes `rolled_up`. Rollup parents add
`rollupMemberIds`, `rollupMemberDedupeKeys`, `rollupGeneration`,
`supersedesRecommendationId`, and a bounded projection of member evidence;
rolled-up members add `rolledUpBy`. These fields default to empty lists or
`null` for legacy records. The parent projection is limited to 64 evidence
entries and 128 KiB. The sidecar derives the parent's evidence, recurrence
count, affected sessions, impact, confidence, and target surface from member
evidence; all v1 members must share one target surface. It also stores the
sorted, de-duplicated union of member source-session IDs within existing
metadata bounds.

Parent/member changes are one recoverable store transaction under the
workspace lock. Staged files, durable backups, expected old-file hashes, and
a fsynced manifest allow startup recovery to roll back an uncommitted graph or
complete a committed graph. Recommendation reads remain unavailable with a
diagnostic if neither complete graph can be established. A member belongs to
at most one active parent, every `rolled_up` member has exactly one existing
parent, and every active parent lists existing members.

The normal list returns active rollup parents and proposed exact families with
no active parent; it never returns a `rolled_up` member as an actionable card.
Detail retains parent/member relationships for audit and handoff, while an
action against a rolled-up member returns the existing invalid-transition
response. A changed proposed membership supersedes the old parent and
transactionally releases or assigns members; a same-member-set result updates
in place. Dismissed, accepted, completed, expired, failed, and other terminal
parents remain immutable history with hidden `rolled_up` members. New
qualifying evidence creates a new exact-family generation rather than
reopening a terminal graph.

### Rollup proposed change

A rollup parent's title and summary describe the problem; they do not say what
to change. Each cluster in a rollup response therefore carries one required
`proposedChange`, a model-written, validated, **non-evidence** proposal for the
receiving session to check and act on. Model response and API use the same
camelCase names:

```text
proposedChange
  summary        non-empty, at most 200 characters; the concrete change in one sentence
  targets        one to three entries, no duplicate paths
    path         repo-relative path
    action       edit | create
    instruction  non-empty, at most 160 characters; what to do in that file
    sensitive    sidecar-computed boolean, stored and exposed; never model-supplied
  verification   non-empty, at most 200 characters; how to confirm the change worked
```

The model response omits `sensitive`; a model-supplied `sensitive` is an
unknown field and fails the section. The re-serialized UTF-8 JSON of a
`proposedChange` is at most 1.5 KiB. The 64 KiB combined-response cap is
unchanged, is measured on the raw provider string, and covers the entire
response (enrichments, proposals, and rollups). Typical output fits, but
worst-case multibyte or `\uXXXX`-escaped text across proposals and eight
clusters can exceed it; that is an oversized response, which remains a
whole-response failure. The implementation plan must size real provider
responses against the cap before relying on it. `verification` is prose describing a check, never a command for
OrkWorks or the sidecar to run. All text fields, including `path`, use the same
generated-text validation as `title` and `summary` and additionally reject `<`,
`>`, Unicode bidirectional control characters (`U+061C`, `U+200E`–`U+200F`,
`U+202A`–`U+202E`, `U+2066`–`U+2069`), and zero-width format characters
(`U+200B`–`U+200D`, `U+2060`, `U+FEFF`), so visual spoofing cannot pass
validation and the prompt reference cleaner never alters a stored value. Both
sidecar and desktop prompt/display helpers strip those same invisible characters
as defense in depth for any previously stored record.

The sidecar validates each target path against the canonical root of the
active workspace.
Path length is at most 260 bytes. Reject:

- control characters (including NUL), Unicode bidirectional controls,
  zero-width format characters, backslashes, any `:`, a leading `/`, and
  empty, `.` or `..` segments;
- a segment with a trailing dot or space, or a Windows reserved device name
  (`CON`, `PRN`, `AUX`, `NUL`, `COM1`-`COM9`, `LPT1`-`LPT9`), with or without an
  extension;
- any segment equal to `.git`, compared case-insensitively, at any depth;
- duplicate paths within one `proposedChange`, compared case-insensitively;
- a path outside the repository-level surfaces below.

A target must classify, case-insensitively, as at least one of these generic
(not repository-specific) surface classes, independent of the cluster's
`target_surface`; anything else, such as product source, is out of scope. This
mirrors the Fix prompt's existing scope of repository-level instructions,
skills, tests, tooling, and documentation:

- **instructions:** a file named `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, or
  `.cursorrules` at any depth, or `.github/copilot-instructions.md`;
- **skills:** a path under `skills/`, `.claude/skills/`, `.agents/skills/`, or
  `.codex/skills/`;
- **documentation:** a path under `docs/` or `specs/`, or a `.md`, `.mdx`,
  `.rst`, or `.txt` file at any depth;
- **tests:** a path with a `tests`, `test`, `__tests__`, or `spec` directory
  segment, or a file name matching `*_test.*`, `*_tests.*`, `*.test.*`,
  `*.spec.*`, or `test_*`;
- **tooling:** a path under `scripts/`, `.github/`, `.husky/`, `.githooks/`,
  `.devcontainer/`, `.vscode/`, `.cargo/`, `.claude/`, `.codex/`, `.opencode/`,
  `.agents/`, or `.cursor/`; a file named `Makefile`, `justfile`, or
  `Dockerfile`, or in the sensitive file-name list below, at any depth; or a
  `.json`, `.yml`, `.yaml`, or `.toml` file directly in the repository root.

An `edit` path must resolve, after canonicalization, to an existing regular
file (not a directory, device, or FIFO) inside the workspace root, so a symlink
cannot escape it. A `create` path's leaf must be reported absent by
`symlink_metadata` (a dangling symlink counts as existing), and its parent must
already exist, be a directory, and canonicalize inside the workspace root. Two
targets that resolve to the same file (two `edit` paths with one canonical file,
or two `create` paths with one canonical parent and leaf, for example through an
in-workspace symlink alias) are rejected as duplicates. After
canonicalization the sidecar derives the canonical repo-relative destination
(for `create`, the canonical parent-relative path plus the leaf) and re-applies
the `.git` segment rule, the surface-class rule, and sensitivity to it, so an
allowed-looking symlink such as `docs/guide.md` pointing into `.git/` or into
product source is rejected. `sensitive` is true when either the stated or the
canonical path is sensitive, and the card and handoff use that computed value.
An `edit` target that the platform reports as having more than one hard link
(Unix `nlink` or Windows `GetFileInformationByHandle` `nNumberOfLinks`) is also
rejected, because a hard link hides its other path from canonicalization
(for example `docs/guide.md` hard-linked to `.git/config`). The stored `path` is
the validated stated repo-relative path, not the canonical one.

Path validation does filesystem I/O, so it runs under the workspace lock when
output is applied; an earlier parse-time pre-filter is optional. It is
advisory: the file can change before the user acts, and the
sidecar does not re-validate at handoff. The receiving session rechecks every
target, including whether an `edit` target still exists or a `create` target
has appeared, and reports the difference instead of forcing the change.

Instruction and configuration surfaces such as `AGENTS.md`, `CLAUDE.md`, and
skills are legitimate targets and are allowed. The sidecar sets
`sensitive: true`, comparing case-insensitively, on any target that matches at
least one of the following execution or configuration surfaces:

- under `.claude/`, `.codex/`, `.opencode/`, `.agents/`, `.cursor/`,
  `.vscode/`, `.devcontainer/`, `.husky/`, `.githooks/`, `.github/`, `.cargo/`,
  or `scripts/`;
- whose final path segment equals `.mcp.json`, `.gitattributes`, `.gitmodules`,
  `opencode.json`, `apm.yml`, `package.json`, `Cargo.toml`, `build.rs`,
  `Makefile`, `justfile`, or `Dockerfile`, at any depth;
- any `.json`, `.yml`, `.yaml`, or `.toml` file directly in the repository root
  (such as `.pre-commit-config.yaml`, `lefthook.yml`, `pnpm-workspace.yaml`, or
  `rust-toolchain.toml`), because root-level configuration files are tooling and
  execution surfaces by construction;
- inside a test directory segment (`tests`, `test`, `__tests__`, or `spec` at
  any parent depth): `conftest.py`, shell/command scripts (`*.sh`, `*.bash`,
  `*.zsh`, `*.ps1`, `*.cmd`, `*.bat`), and non-documentation/non-data setup or
  teardown scripts whose stem contains a dot-separated token starting with
  `setup`, `teardown`, `global-setup`, `global_setup`, `globalsetup`,
  `global-teardown`, `global_teardown`, or `globalteardown` (such as
  `setupTests.ts`, `globalSetup.ts`, `jest.setup.js`, or `vitest.setup.ts`,
  excluding `.md`, `.mdx`, `.rst`, `.txt`, `.json`, `.yml`, `.yaml`, `.toml`).

A Markdown file under `skills/`, `.claude/skills/`, `.agents/skills/`, or
`.codex/skills/` is never flagged, even beneath a flagged directory; other
files there, such as skill scripts, follow the normal rules. `AGENTS.md`,
`CLAUDE.md`, skills, ordinary test files, and passive test fixtures are not
flagged by name: the flag marks paths that execute code or change hooks,
toolchain configuration, permissions, or CI. The directory rule takes
precedence, so `.claude/CLAUDE.md` or `scripts/AGENTS.md` is flagged because of
the directory it sits under. The model never sets this flag.

**Failure behavior.** Rollup failures degrade instead of rejecting the
response. The rollups section is parsed leniently and validated as a unit,
including `proposedChange`, so a missing, malformed, or oversized-cluster-count
section, a missing `proposedChange`, a model-supplied `sensitive`, an unknown
field inside a cluster, or any cluster or path validation failure (at parse or
apply time) discards the whole section with nothing partial applied. A response
that is not valid JSON as a whole, or exceeds the response cap, remains a
whole-response failure.

A degraded rollups section is not an empty clustering result. A valid empty
result is authoritative and may dissolve proposed parents; a degraded section
must instead leave every existing rollup parent and member untouched and apply
only the non-rollup updates, without graph reconciliation. Enrichments, which name a
dedupe key, are dropped when they target a rollup parent or rolled-up member so
that "untouched" holds. Proposals create new records and carry no identity of an
existing one, so they always apply, as do all other enrichments and the
deterministic exact recommendations.

The run is recorded as succeeded with a rollup-degraded diagnostic: one bounded
classified reason code, never model text, in the existing evaluation status.
Except for a filesystem-check degradation, it is cached like any successful
run, so identical inputs are not re-evaluated or re-billed until they change,
which stops a consistently bad model from burning the daily allowance. A
degradation caused by the apply-time filesystem check is not written to the
evaluation cache: the environment can change without changing the cache inputs,
and a manual analysis keeps the cache, so caching it could suppress a
now-valid rollup indefinitely. Automatic retries stay bounded by the cooldown
and daily allowance; a manual analysis remains unlimited under the existing
manual-analysis contract. The evaluation reservation is consumed either way. This
replaces the earlier rule that an invalid rollup rejected the whole combined
response.

The rollup prompt version advances to `taskmaster-rollup-v2`. Because the
version is part of the evaluation token and the provider cache key, a cached
`v1` result is a cache miss after upgrade and an in-flight `v1` request fails
the token check at apply time; neither is applied. The instruction
string and the response schema in the prompt name `proposedChange` explicitly
and describe the limits above.

`proposedChange` is presentation, not evidence. It never feeds parent identity
(the `rollup:<sha256-hex>` ID is still over sorted member IDs) and never
affects recurrence, affected sessions, impact, or confidence, which stay
derived from member observations. It is not counted inside the 64-entry,
128 KiB parent evidence projection. It is stored on the rollup parent as an
optional field next to the other rollup-only fields, not inside
`workflowImprovement`, and is written in the same recoverable parent/member
transaction. It serializes as `null` for exact cards, legacy records, and
rollups produced before `v2`. A same-member-set `v2` result sets or updates it
in place on a parent that is still `proposed`, including backfilling an
existing `v1` parent. `executing`, `accepted`, and terminal parents keep the
value they had, including `null`. The cluster's `target_surface` stays derived
from its members. It is not required to match a target path's surface class,
but every target must fall within the surface classes above.

The card labels the block a model-written hypothesis, renders every field as
plain text (no Markdown, no links), and shows a warning badge on a `sensitive`
target. The Fix with AI handoff for a rollup places the proposed change inside
the delimited untrusted reference data, included whole or omitted whole when
the reference is truncated. Outside the delimiters, it directs the receiving
session to read each target file first and confirm the change still applies, to
state why and stop when it does not, to name any file it changes outside the
listed targets, to treat `verification` as a hint rather than a command, and,
for a `sensitive` target, to tell the user before editing and never widen
permissions, hooks, or CI behavior. A rollup without a `proposedChange`
produces the existing handoff unchanged. The Rust and desktop prompt builders
are tested against one shared fixture so they cannot drift.

### Kind-to-target mapping

Every observation kind maps to a fixed target surface and recommendation-text template. The template is presentation, not evidence — every recurrence, session, impact, and confidence claim in the recommendation is computed from the cited observations.

| Observation kind | Default target | Proposed-improvement template |
| --- | --- | --- |
| `repetition` | `tooling` | Automate or remove repeated work: `<description>` |
| `obstacle` | `tooling` | Remove or document the obstacle: `<description>` |
| `missing_context` | `instructions` | Add missing repository context: `<description>` |
| `assumption` | `instructions` | Make the required assumption explicit: `<description>` |
| `correction` | `instructions` | Prevent this recurring correction: `<description>` |
| `workaround` | `tooling` | Replace the workaround with a supported path: `<description>` |
| `verification_gap` | `test` | Add reliable verification for: `<description>` |

### Recommendation shape

`improve_workflow` carries all shared recommendation fields (see "Recommendation contract" below) with `suggestedHarnessId`, `suggestedModel`, `suggestedWorkingDirectory`, and `suggestedPrompt` all `null` (the evaluator does not populate these), `targetSessionId` `null` until the recommendation is accepted (then set to the session the fix prompt was sent to) or completed by an authenticated indirect report, `requiresApproval: false`, and priority derived from the highest cited impact. Confidence is conservative: `high` only when every qualifying cited observation is at least `0.8`; otherwise `medium`. It adds a `workflowImprovement` object:

```text
workflowImprovement
  proposedImprovement
  targetSurface       instructions | skill | test | tooling | documentation
  observationIds
  recurrenceCount
  affectedSessionIds
  impact
  expectedBenefit
  supersedesRecommendationId null, dismissed predecessor ID, superseded rollup parent ID, or invalidated assessment predecessor ID
  dismissalWatermark null or dismissed evidence watermark
```

Each canonical `evidence` entry embeds an immutable snapshot of a cited observation (ID, sequence, session ID, kind, description, evidence text, impact, source, confidence, observed time), so ordinary observation-segment trimming cannot invalidate an existing proposed or dismissed card. A recommendation cannot claim more recurrences or sessions than its evidence contains. A proposed recommendation may be updated with later qualifying evidence while retaining its identity and lifecycle history.

For exact-family evaluation, `proposed`, `dismissed`, `executing`, `accepted`, and `completed` are reachable in this version; the remaining canonical statuses stay valid for shared deserialization but are never produced by that evaluator, except an assessment-derived exact-family recommendation may transition from `proposed` to terminal `superseded` when its captured assessment input becomes stale or effective access narrows. Such a superseded assessment recommendation cannot be accepted or executed. A later valid assessment may create one new linked successor for that superseded assessment record, with a new stable ID bound to the assessment ID and predecessor; the predecessor remains immutable. The separate rollup evaluator may also produce `superseded` when a proposed rollup's membership changes. A dismissed record remains immutable history even when its evidence later qualifies for a resurfaced successor — the successor's `supersedesRecommendationId` records the lineage, and the predecessor's status is never rewritten. `executing` is a brief reservation the `accept` action holds while it delivers the fix prompt, before resolving to `accepted` (delivered) or rolling back to `proposed` (delivery failed). An authenticated agent completion report transitions `accepted` to `completed` after verified work; an explicit indirect completion may also transition an eligible `proposed` ordinary improvement directly to `completed` without prompt delivery (see API). A repeated completion report from the same target session is idempotent. `dismiss` accepts `executing` too, as a manual recovery path if a crash ever leaves one stuck there. For exact-family recommendations and unchanged rollup membership, `executing`, `accepted`, `completed`, and `superseded` are terminal for the evaluator: once a recommendation leaves `proposed`, it is never resurfaced or rewritten by later qualifying evidence under the same dedupe family in this version, except for the linked assessment successor rule above.

### Deduplication and dismissal watermark

The dedupe family is `improve_workflow:v1:<target-surface>:<observation-fingerprint>`; it never uses generated prose, and only one proposed member of a family may exist at a time.

Dismissal stores a `dismissalWatermark` containing `dismissedAt`, `dismissedThroughSequence`, the qualifying observation IDs and count, highest impact, and affected session IDs. The evaluator compares later durable observations against that fixed watermark without mutating or resurfacing the dismissed record unless either:

- the highest cited impact increases; or
- at least two qualifying observations have a sequence greater than `dismissedThroughSequence`, including one from a session not represented in the watermark.

When either condition holds, Taskmaster creates one new `proposed` recommendation in the same dedupe family with the dismissed ID in `supersedesRecommendationId`. The dismissed record remains immutable history. Unchanged evidence cannot create a duplicate.

### Presentation

The Taskmaster surface is workspace-scoped and remains reachable from the sidebar navigation and `Recommendations` shortcut whenever a workspace is open, even when no session or only a generic shell session is selected. It presents one card per active `improve_workflow` recommendation, showing the proposed improvement and target surface, why Taskmaster is suggesting it now, recurrence count and affected sessions, impact/confidence/expected benefit, expandable supporting observations (source and timestamp), and explicit user actions (owner-approved amendment, 2026-12-17, [#3587](https://github.com/Rambolarsen/orkworks/issues/3587)):

- **`Dismiss`:** records the dismissal watermark without resurface on unchanged evidence.
- **`Fix with AI`:** opens the confirmation modal (`FixWithAiDialog`) with an explicit **target live-session picker** listing the current workspace's live coding-tool sessions (defaulting to the currently selected session when it is a live coding-tool session, and requiring an explicit selection when the active selection is absent, stopped, or a generic shell). Confirming sends the generated prompt (containing the stable recommendation ID and the `working-on-recommendation` skill handoff, scoped to the recommended target surface) only to the exact live session the user confirmed. Disabled when no live coding-tool session exists in the workspace.
- **`Draft in New session…`:** a separate prefill-only handoff for eligible ordinary unbound recommendations (not packet-backed proposals that require direct user acceptance onto a bound live session). It opens the ordinary `New session` composer prefilled with the recommendation prompt and optional suggested coding tool/model (only when available and enabled in the workspace), while keeping `worktreeMode` defaulting to `Current workspace` (`ADR 0125`) and requiring the user's explicit `Start`. This handoff never calls recommendation `accept`, never starts a session automatically (preserving the `#68` retirement), and relies on the existing authenticated indirect-completion route (`POST /taskmaster/recommendations/:id/complete`) once the started agent finishes verified work.

This version does not create a GitHub issue, start a session automatically, or edit repository files itself — only the explicit user-confirmed `Fix with AI` action submits a prompt into a live session the user explicitly chose, and only explicit `Start` in the ordinary composer creates a new session. A target agent may report verified completion through the authenticated completion route; Taskmaster never infers completion from terminal text.

## Recommendation audit

Taskmaster audits its own backlog of `proposed` workflow recommendations and proposes bulk maintenance as a single reviewable `cleanup` card. The audit only ever proposes: every dismissal still requires explicit user approval for every action. There is no scheduler and no automatic mutation; the audit runs only when triggered and can be re-run at any time.

### Audit pass and trigger

`POST /taskmaster/audit/recommendations` (sidecar route, same localhost port and workspace-scoped binding as the other Taskmaster routes) runs one deterministic pass over the live recommendation list and returns the cleanup card, or `null` when every `proposed` card is healthy (or no workspace is open). Only one active cleanup card may exist per workspace: running the audit while one is `proposed` replaces it in place (same id, refreshed entries and counts, as immutable identity fields are preserved); running it after the previous card reached a terminal state creates a fresh generation whose `supersedesRecommendationId` names the terminal predecessor. The card cites no workflow-observation evidence and fabricates no recurrences — its own claims derive from the audit counts (`scanned`, `healthy`) and the per-entry criteria list.

If an audit finds no cleanup entries while a cleanup card is `proposed`, it
atomically retires that card as `superseded`, updates `updatedAt`, preserves
the terminal record as history, and returns `null`. This records that a newer
audit replaced the proposal with a healthy result; it does not dismiss any
listed recommendation. A healthy audit without an active cleanup card remains
a no-op.

### Classification criteria

Each `proposed` exact-family card — an `improve_workflow` record with an `improve_workflow:v1:` dedupe key — is classified by every criterion it matches; criteria are independent and all labels are kept, in canonical order under-eligible → noise → duplicate → stale:

- `under_eligible` — fewer than two distinct qualifying observations across the card's cited evidence under the current eligibility rule (confidence ≥ `0.6`; a `high` impact citation additionally requires ≥ `0.8`). This is exactly the leftover class from the removed single-observation escape hatch.
- `noise` — every cited observation is `source: peon` and none carries a `problemArea` (the deterministic proxy for over-detection: title-like, artifact-free Peon inference). A card with any agent-reported citation or any problem area is never noise.
- `duplicate` — the same dedupe family already contains a newer `proposed` card (keep-newest), or a terminal sibling (accepted/completed/dismissed/superseded/failed/expired) the proposed card does not extend: its `supersedesRecommendationId` chain references neither that sibling nor any record the sibling itself supersedes.
- `stale` — the newest `observedAt` across the cited evidence is older than 14 days (fixed constant; no runtime config in v1). A corrupt or unparseable timestamp suppresses the stale criterion entirely — a card is never auto-flagged stale on unreadable evidence age.

Cards matching none of the criteria are healthy and are never proposed for dismissal. The audit scopes itself to exact-family cards deliberately — it exists to clean up the observation-cited families whose eligibility rules changed. Brain-created assessment proposals (whose support lives in repository/knowledge evidence, not cited observations) are never candidates: dismissing one would strand its dedupe family, since Brain proposal creation is skipped while any record with the key exists, including dismissed ones. Terminal records and rollup parents are never classified (dismissing a rollup parent would strand its rolled-up members); parents count toward `scanned` but are never entries. A workspace with only healthy cards produces no card at all — an empty audit entry list is impossible by construction.

### The cleanup card

The card is a new `cleanup` recommendation type carrying the shared recommendation fields with `requiresApproval: true` (accept mutates state, so it must render the approval affordance), `evidence: []`, `recurrenceCount: 0`, placeholder `workflowImprovement` (`targetSurface: documentation`, empty observation/affected-session lists), and priority/confidence `medium`. It adds an optional `audit` field on the recommendation — `{ entries: [{ id, title, criteria }], scanned, healthy, staleAfterDays }` — omitted entirely on every other recommendation type. Only a `proposed` cleanup card is acceptable or dismissible; its dismissal discards the proposal and changes nothing else.

### Accept execution and immutability

The existing accept route `POST /taskmaster/recommendations/:id/accept` is type-dispatched. The `sessionId` request field (required for `improve_workflow` prompt delivery exactly as today) is optional: cleanup accepts require it absent — a present `sessionId` on a cleanup card is an explicit rejection, not an ignored field — and `improve_workflow` accepts without it are rejected explicitly as well. Dispatch branches on the stored type.

Accept executes the audited bulk dismissal in one atomic graph transaction (the same batch manifest machinery rollups use):

- For every entry in the audited list, a record still `proposed` is transitioned `proposed` → `dismissed` through the same per-record watermark transformation `store::dismiss` uses, with the audit batch's `reason` field set to `audit:<criterion>@<cleanup-card-id>` (`<criterion>` is the entry's first matching criterion in the canonical order, snake_case) so the lineage is auditable from either side. The audited list is trusted without re-classification; drift between audit and accept is handled by the status check plus the transaction's per-record expected hashes.
- A record whose status changed between audit and approval fails its compare-and-swap, is skipped, and is reported in the accept response as `skipped: [{ id, status }]` rather than aborting the batch.
- The cleanup card itself transitions `proposed` → `completed` inside the same batch; `executing` is never used (there is no prompt-delivery window). If persistence fails before the batch commit, the manifest aborts and the cleanup card stays `proposed` with nothing applied.
- Dismissed-by-audit card re-dismissal lineage is written by the batch itself, not by serial `dismiss` calls, so watermarks are identical to ordinary dismissals and the batch cannot leave mixed half-states. A missing audited record (id absent from the graph) is treated as representation corruption and rejects the whole accept loudly instead of being skipped with a fabricated status.

The store's type guards are widened on both the dismiss and accept paths to admit `cleanup` alongside `improve_workflow`, so the cleanup card's own `Dismiss` action discards the proposal. Dismissed-by-audit exact-family cards follow the existing dismissal-watermark resurfacing rules unchanged: new qualifying evidence after the watermark (impact increase, or two later observations including a new session) still creates a fresh proposed successor — the audit never blocks legitimate resurfacing, it only clears what no longer qualifies.

### Evaluator interaction and non-goals

`evaluate_workflow_improvements` and the rollup evaluator are untouched. The cleanup card is not an exact family: its dedupe key `cleanup:v1` never collides with `improve_workflow:v1:` families, and evaluators ignore `cleanup`-type cards when scanning for active workflow recommendations, so a pending cleanup card never blocks brain analyses.

Non-goals: no automatic (unapproved) dismissal — the audit only proposes; no migration of already-terminal records (dismissed/completed/expired stay immutable history); no scheduling; and the only accepted transport-level shape changes are the additive `cleanup` type discriminant, the optional `audit` field on recommendations, the optional `reason` field on `DismissalWatermark` (never written by the ordinary user dismiss route), and the accept route's `sessionId` becoming optional.

## Review-session handoff

When proposing `start_review_session`, Taskmaster prepares a read-only review handoff containing:

- source task description
- source session ID
- source harness/model
- implementation summary
- working directory, branch, and worktree identity
- files touched
- commands and tests run
- known risks and unresolved questions
- review objectives
- instruction not to modify code unless the user changes the mode
- expected structured review result

Example generated intent:

```text
Review the changes produced by session upload-refactor.

Focus on behavioral regressions, retry semantics, missing tests, error handling, and unnecessary complexity.

The implementation session reports that 42 tests pass. Treat that as evidence, not proof. Inspect the current working tree and report findings with severity and file references. Do not modify files.
```

The review session should normally start in the source session's working directory so it can inspect the same uncommitted changes. The UI must make this shared-directory relationship explicit. The session is read-only by instruction, not by filesystem enforcement in v1.

## Structured review result

The historical illustrative result vocabulary below is retained for proposed
review qualification fixtures (including the focused Copilot plan-review
proposal). It is not an implemented or approved generic Peon report schema.
Do not add a competing review-result ledger or normalize arbitrary terminal
text into verified findings for #69.

```json
{
  "reviewStatus": "changes_requested",
  "summary": "Two correctness issues and one missing boundary test were found.",
  "findings": [
    {
      "severity": "high",
      "title": "Retry counter resets after transient failure",
      "file": "src/Uploads/UploadRetryService.cs",
      "line": 84,
      "recommendation": "Preserve the attempt count across retryable exceptions."
    }
  ],
  "confidence": "high"
}
```

Illustrative review statuses:

- `approved`
- `approved_with_notes`
- `changes_requested`
- `blocked`
- `inconclusive`

A review approval is an agent opinion. It does not equal user acceptance.

### Ordinary review follow-up evidence audit (#69)

[#69](https://github.com/Rambolarsen/orkworks/issues/69) consumes qualified
current review results; it does not own a new result producer. Current
sources do not establish the required ordinary implementation review join:

| Source | What it establishes | Why not a #69 producer |
| --- | --- | --- |
| Guided `CompletionPacket` | Source-authenticated supplied subject/revision and binary review outcome, with packet lifecycle. Existing detail displays it. | No independently authenticated reviewer result, exact actionable findings or proof of current content; packet attachment remains restricted to eligible existing improvements. |
| [Session Plan Review](session-plan-review.md) | Selected, validated plan/spec and explicitly approved fixed review-prompt delivery. | Delivery is not a completed attributable review result; plan/spec findings do not review an implementation change. The proposed saved-review/SDK attribution routes remain separately gated. |
| [Git Changes](session-git-changes.md) | Read-only current worktree/branch comparison. | Not session/assignment authorship, review execution, or result identity. |
| [#1899 review handoff preview](../docs/superpowers/specs/2026-11-19-review-handoff-binding-design.md) and native review qualification proposals | Proposed exact plan/source/attempt bindings, with their own bounded fixtures. | Inspection, launch inputs and synthetic/partial qualification are not current independent implementation-review results. |
| [#744 assignment evaluation](../docs/superpowers/specs/2026-10-04-assignment-evaluation-design.md) | Reviewed exact-result, correction, conflict and quality/completeness vocabulary for approved assignments. | Its accepted component contracts do not activate a producer for ordinary sessions or transfer run-owned result/launch authority. |
| [PR-gate control evidence](../docs/validation/pr-approval-evidence-qualification.md) | Observed forge facts for repository evidence-quality investigation. | Research/validation artifacts are not a production ordinary review result source and do not prove current session subject or actionable findings. |

Before selecting #69 runtime work, qualify an already supported result source
against one exact current ordinary implementation change and settled
ownership, independently attributable completed review attempt, current
result revision and applicable verification evidence. Actionable findings
must identify the reviewed subject and the actual findings, not binary
status, prose inference or a clean-but-unconfirmed result. Reuse applicable
review result correction and invalidation semantics under #744 rather than
create a new schema; an ordinary mapping must be reviewed on its own merits.

| Qualification case | Read-only follow-up disposition |
| --- | --- |
| Current exact ordinary result with verified actionable findings | At most one explained current follow-up suggestion; user chooses source work or, separately under #68, an editable new session. |
| Current independent clean result and all required evidence | Readiness for user inspection only; never acceptance or merge. |
| Missing/ambiguous identity or applicability, stale/corrected or conflicting result, raw prose, source-only binary packet | Withhold unsupported follow-up/readiness; preserve known evidence and surface unresolved user judgment through result disposition when qualified. |
| Repeated observation, equivalent existing detail, or dismissal of unchanged evidence | No duplicate suggestion or review/fix loop. |
| Run-owned or unsettled ownership | No ordinary transition; only exact approved-plan result/obligation rules apply. |

Material subject, result revision, evidence, ownership or proposed-action
changes invalidate any prepared follow-up before display/preparation.
Inspection and explicit session selection do not run checks, approve work or
submit findings. Preserve existing packet/plan-review behavior and direct
attention without a fabricated **Needs you** wait.

**Status (2026-12-06): retired (`#69` closed `not planned`).** Ordinary
review-result follow-up is handled inside the owning coding session via
end-of-work review/PR skills and GitHub PR review rather than a Taskmaster
result consumer. No new data producer, report schema, runtime route, launch,
automatic review/fix chain, or readiness producer is approved here. Orchestrated
multi-agent run evaluation remains separately gated under #610 / #744.

## Recommendation contract

Recommendations are persisted under:

```text
.orkworks/recommendations/<recommendation-id>.json
```

Example:

```json
{
  "id": "rec-upload-refactor-review",
  "workspaceId": "onlyclips",
  "chainId": "chain-upload-refactor",
  "chainDepth": 1,
  "type": "start_review_session",
  "status": "proposed",
  "priority": "high",
  "title": "Run an independent implementation review",
  "summary": "The implementation is complete and tests pass, but no independent review exists.",
  "reason": [
    "The source session reports review-ready work.",
    "42 tests passed.",
    "The change affects retry behavior.",
    "No review session is linked to this change."
  ],
  "evidence": [
    {
      "source": "session",
      "sessionId": "upload-refactor",
      "field": "tests.status",
      "value": "passed"
    }
  ],
  "sourceSessionIds": ["upload-refactor"],
  "targetSessionId": null,
  "suggestedHarnessId": "codex-gpt55",
  "suggestedModel": "gpt-5.5",
  "suggestedWorkingDirectory": "/Users/lars/dev/onlyclips-upload-refactor",
  "suggestedPrompt": "Review the current changes without modifying files...",
  "confidence": "high",
  "requiresApproval": true,
  "dedupeKey": "upload-refactor:start_review_session:working-tree-v3",
  "createdAt": "2026-06-19T10:00:00+02:00",
  "updatedAt": "2026-06-19T10:00:00+02:00",
  "expiresAt": null
}
```

Required recommendation fields:

- identity and workspace
- type and lifecycle status
- priority
- title and summary
- plain-language reason
- evidence
- source sessions
- suggested action details
- confidence
- approval requirement
- deduplication key
- timestamps

Rollup records additionally expose `rollupMemberIds`,
`rollupMemberDedupeKeys`, `rollupGeneration`, `rolledUpBy`, and
`supersedesRecommendationId`. For a replacement rollup, that last field links
the new parent to its superseded rollup parent. Rollup parents also expose
`proposedChange` (see [Rollup proposed change](#rollup-proposed-change)).
Legacy records deserialize these as empty lists or `null`.

## Recommendation lifecycle

Valid statuses:

- `proposed` — visible and awaiting user action
- `accepted` — approved by the user
- `executing` — linked action or session has started
- `completed` — the action reached its intended terminal state
- `dismissed` — rejected by the user
- `rolled_up` — retained as an internal exact-family record under a rollup parent
- `superseded` — replaced by newer workspace state
- `expired` — no longer relevant after a configured time or state change
- `failed` — OrkWorks could not execute the accepted action

Typical flow:

```text
proposed → accepted → executing → completed
```

A material state change may instead cause:

```text
proposed → superseded
```

Dismissed recommendations must not immediately reappear from unchanged evidence.

## Deduplication and loop prevention

Taskmaster must avoid noisy or endless agent chains.

V1 safeguards:

- one active recommendation per deduplication key
- one active review session per source change
- dismissed recommendations remain suppressed until evidence changes materially
- completed recommendations are part of future evaluation context
- child sessions record their source recommendation and parent session
- default maximum chain depth of 3
- default maximum of one independent review pass before user involvement
- a second review requires new implementation evidence, unresolved high-risk findings, or explicit user request
- conflicting review outcomes require user involvement
- Taskmaster cannot recommend a new session solely because the previous recommendation completed; new evidence is required

The maximum chain depth is configurable, but v1 must always require explicit approval for each transition.

## Model and harness selection

Taskmaster should reuse the shared recommendation engine rather than introduce a second scoring system.

Additional scoring inputs for workflow transitions:

- action intent, such as review or verification
- risk level
- independence from source model/harness
- prior attempts and failures
- suitability for the proposed task's bounded input, not the source conversation's size or age
- capacity and reset time
- cost tier
- active-session load
- working-directory safety
- user reviewer preferences

Example review preference order:

1. Healthy strong model configured for review.
2. Healthy strong model from a different family than the implementer.
3. Healthy medium-cost review-capable model.
4. The same model family when no better option is available.
5. Wait for capacity when the user has configured that preference.

The explanation must state meaningful trade-offs, such as using the same provider because the preferred reviewer is capped.

### Quota-aware delegation

Status: approved product scope under [#610](https://github.com/Rambolarsen/orkworks/issues/610#issuecomment-7679094744).
The [coding tool allowance overview](orkworks-mvp.md#coding-tool-allowance-overview)
and delegated-model selection consume the same verified quota observations.
Runtime integration follows the ordinary-child orchestration capability and
implementation gates.

During plan preparation, first establish candidate eligibility using the
configured role, verified capabilities, permitted profile, and task fit.
Use remaining allowance and reset time as selection inputs among suitable
candidates. Prefer sufficient allowance when it materially improves the
choice and explain the trade-off in the plan. Keep the provider’s units and
windows intact. Treat unavailable, stale, or mismatched readings as unknown.
Apply a confirmed cap only to candidates verified to use the affected
account and quota bucket. Models sharing a bucket draw from the same
allowance.

Revalidate the applicable quota observation at the existing launch boundary.
If the approved model is confirmed capped, pause the affected launch and
show the known reset time. The orchestrator may propose a suitable
alternative as a new exact plan revision for approval. Refresh and reset
times update planning evidence and carry no launch authority. All existing
eligibility, grant, and exact-plan approval checks apply.

## Optional model assistance

The accepted [brain-informed recommendation extension](taskmaster-knowledge.md)
defines the implemented direction for optional model assistance: independent
Taskmaster provider/model selection, bounded background analysis, signed shared
knowledge, repository evidence, and user-controlled context. Its specific v1
contract governs this extension; session-transition features below remain
separately staged.

The initial rules should remain deterministic.

An optional model may later help with:

- ranking multiple valid next steps
- summarizing evidence
- drafting the handoff prompt
- estimating risk from changed files and session summaries
- explaining why a recommendation is useful

Model output must be schema-validated and cannot bypass deterministic safety rules or user approval.

Taskmaster is a logical product component. It does not require a permanently running premium model or a dedicated harness process.

## Brain-guided next-step assessment

### Accepted Recommendations presentation (2026-11-02, #1314)

The owner approved a focused inbox within the existing fixed central surface.
**Find next improvement** is the primary action for the combined readiness and
suggestion operation. Its adjacent **Other assessment options** disclosure offers
**Review workflow** (the existing **Assess workflow** operation), **Check agent
readiness** (standalone **Assess readiness**) and, separated from those options,
**Run discovery** (existing **Analyze now**). Short descriptions explain the
different results before activation. These names replace presentation only;
the underlying operations, recovery/retry paths, API routes, context bounds,
lease, eligibility and approval gates remain independent and unchanged.

Keep the latest readiness score, date, coverage and freshness compact, with
explicit **View report** and **History** controls for existing ratings, evidence,
model limits and baseline comparison. Opening either never starts inference.
Partial/redacted/unavailable states never invent an overall score. An explicit
readiness source link opens its referenced saved assessment; ordinary polling
does not reset a manually selected report.
If the selected report becomes unavailable, do not substitute another report.
Readiness area links (#2762) use only an accessible recommendation's existing
exact saved snapshot ID, rubric digest and cited capability IDs in the current
workspace. Counts describe the loaded lifecycle view, not all recommendations
or a completeness or verification claim. Opening a linked card is read-only
and uses existing card expansion, navigation and workspace fences. No link is
inferred from an area rating, prose or missing evidence; no projected score
increase or causal claim follows from a recommendation.

The recommendation list owns the main reading space, with its existing origin
filters and explicit actions. **Recommendation maintenance** contains **Check
recommendation backlog** (existing **Run audit**), **Refresh list** and
**Taskmaster settings**. Checking the backlog proposes cleanup for review; it
does not apply cleanup. Preserve explicit Fix with AI and cleanup approval,
report provenance, workspace isolation, keyboard focus and responsive fixed-shell
navigation. The presentation adds no model calls, session starts or authority.

For scanning a large inbox, each supported recommendation has a compact
summary with title, impact, confidence, current status and reported benefit
where applicable. Warnings, unsupported intent, packet readiness and pending
or failed actions remain visible without expanding. Expand one card explicitly
to read its existing detail, evidence and action controls; neither expansion
nor a saved source link approves work. Keep expansion scoped to the current
workspace generation in memory across list refresh and shell navigation, and
expand the exact card for an explicit recommendation link. Preserve keyboard
focus through same-list refresh and never restore presentation across a
workspace transition. Ordinary shell navigation retains its existing focus
contract.

Expanded evidence presentation (#2764) reports counts of currently returned
observation reports, repository snapshots and Brain guidance references
separately. Counts are not verification or completeness claims. An empty or
redacted source is not evidence of repository discovery. Rollup family
details remain lazy, exact-ID reads; a failed/unsupported family is
unavailable and retryable. Revalidate expanded family and predecessor detail
after each accepted guarded inbox read, even when the parent bytes are
unchanged; hide old detail while access is unknown. Source-session controls
require an exact currently known session and perform only explicit selection;
saved readiness links retain their existing identity and access guards.
Before approval, distinguish the confirmation and handoff, investigation,
packet and cleanup effects from viewing evidence. For dismissal lineage,
report predecessor status and recorded watermark time when available. Describe
either existing exact-family resurfacing condition only when its witness
survives in retained evidence; absent or capped witnesses mean the qualifying
detail is unknown. A replacement link alone establishes no additional cause
or outcome. Preserve the existing producer and approval contracts.

For inbox organization (#2761), the renderer projects problem areas from the
existing structured metadata only. Target surfaces map to agent instructions
(`instructions`), skills and workflow (`skill`), verification and testing
(`test`), configuration and tooling (`tooling`), or context and documentation
(`documentation`). Cited `missing_context` and `verification_gap` observation
kinds add their matching areas. Cleanup maps to backlog maintenance. Unknown or
unsupported metadata without a recognized mapping is Other / unknown. Do not
interpret free-text problem names, titles, proposed changes, or new model
claims as classifications; these are presentation labels, not validated causes.

Filter by area in conjunction with the existing origin and visible lifecycle
rules. Counts reflect matching cards within the selected origin, before
focused or blocking exceptions; a card with several areas matches each and
the Multiple areas filter. Optional grouping lists each visible card exactly
once, under its single area or Multiple areas; retain original order within
groups. Keep linked and blocking cards visible outside either filter. Clear
filters restores all origins and areas, and existing navigation to analysis or
cleanup results clears the area filter. Workspace transitions discard the
presentation state. No new stored fields, inference, or action authority.

The lifecycle inbox (#2760, owner accepted 2026-12-02) separates **To review**
(proposed), **In progress** (accepted/executing), **Needs attention** (failed),
and **History** (completed/dismissed/superseded/expired). Rolled-up member
records remain internal, accessible only through existing exact-ID links.
The existing actionable projection for Actions is unchanged. Each selected
view and its four unfiltered accessible-record totals comes from one existing
currentness/access-guarded read. History loads the latest 50 accessible
terminal records by reported update time, with stable ID ties and invalid
times last; a loaded/total notice identifies older retained entries rather
than silently implying a complete history. Origin and area filters apply to
loaded cards. Linked/blocking exceptions remain visible without changing
totals. Unknown or failed reads are unavailable, not empty. Recorded
accepted/executing status is not proof of a running session or verified
completion; an explicit handling-session link requires the exact current
session identity.

Use the privileged advice-protocol-3 GET
`/taskmaster/recommendation-inbox/:view` with the closed selectors
`to-review`, `in-progress`, `needs-attention`, and `history`. Keep the
existing workspace/backend fences, unverified advice warning, response
ceiling, and exact-ID detail route. Older sidecars retain the actionable
list; history and other views are unavailable rather than invented.
Selection, refresh and inspection grant no action, inference or new
retention authority. See the
[accepted lifecycle inbox plan](../docs/superpowers/plans/2026-12-02-recommendation-lifecycle-inbox.md).

Completed-outcome presentation (#2763, existing-record slice) distinguishes a
recorded lifecycle completion from verification and measured effectiveness.
For completed workflow recommendations, the store's completion transition
sets the record update time and retains the authenticated target-session
identity. Display the reported time (unknown if unavailable) and only an
exact currently known handling-session link. The optional report text belongs
to the selected session's retained Activity checkpoint; it is not part of
the recommendation payload. Viewing an outcome adds no session-history read.
Record the advice's unverified marker separately from completion verification.
Packet check and independent review results are labeled for their applicable
captured snapshot only, not as proof about subsequent completed work. Completed
cards present this guarded evidence instead of the pending-action packet
readiness. The packet must match the recommendation's workspace and sole source,
captured snapshot, revision and recorded approval/completion binding before
displaying applicable evidence. Missing, ambiguous, conflicting, mismatched or
redacted packet evidence remains unknown or unavailable. A completed cleanup records an approved graph transaction;
the retained audit describes the originally flagged proposals, not individual
applied/skipped outcomes. No completion record establishes later effectiveness.
Use the existing compatible saved-readiness comparison independently, without
attributing its delta to a recommendation.

The owner approved a positive-only **Retained evidence dated after recorded
completion** comparison (#2763). On an ordinary exact-family workflow successor,
reuse the existing guarded direct-predecessor read. Only a completed, supported,
non-redacted predecessor in the same workspace and canonical dedupe family is
eligible. Exclude rollup, assessment, cleanup, and unsupported or unverified
records. Both retained observation arrays must have valid unique identity and
sequence values. Count only retained successor observations with a new ID and
sequence above the completed predecessor's maximum retained sequence, and a
valid recorded timestamp strictly later than the recorded completion time.
Equal or invalid dates do not qualify. Show the count and dates, explicitly
limited to the successor's retained evidence; this is a comparison of recorded
timestamps, not evidence of when friction occurred or measured effectiveness.
If the comparison is not established, say **Later evidence not established
from this retained record**, not zero recurrence, success or failure. Missing,
redacted, stale and unavailable predecessor reads retain their existing guards.
This dated-evidence slice grants no forward history search, new API/schema,
retention change, observation window, extra inference, or action.

For the best-next presentation (#2759), rank only matching base records of the
settled, guarded **To review** view, not linked, blocking, or action-result
exceptions. Eligible records are supported, unexpired proposed workflow
improvements with a recognized analysis/observation origin, medium or high
reported priority and confidence, and at least one retained observation report
or repository snapshot. Exclude redacted records, rolled-up members, cleanup,
sensitive proposed-change targets, and completion-packet decisions. Brain
references or benefit prose alone do not qualify. Rank high priority ahead of
medium, then high confidence ahead of medium; among otherwise tied observation
proposals only, prefer the greatest positive recorded recurrence supported by
distinct retained observation IDs. No arbitrary ID/date tie-break: if a tie
remains, there is no highlight. Explain the recorded impact, confidence, cited
source counts, and recurrence tie-break when used, not a computed benefit or
verification score. Suppress the highlight during pending/unavailable reads,
workspace/view changes, actionable-only fallback, and an explicit blocking
recommendation. Keep existing cards, filters, safety warnings, and action
boundaries unchanged. **Review details** expands and focuses the exact visible
card without initiating any approval, session, or analysis.

For compact Taskmaster status (#2765), show discovery, workflow review,
readiness and dedicated improvement investigation as distinct compact mode
summaries; keep existing saved reports and history under explicit disclosure.
Use the existing workspace-guarded run, readiness, and improvement reads; the
existing discovery-status refresh may also read current effective settings and
provider/knowledge availability. Do not start inference or add a polling
cadence. Only claim setup reasons returned for the same workspace; background
discovery disabled does not prohibit manual assessment. Show checking/unknown,
unavailable, queued/running, cached/last-run, failure and recorded no-proposal
states without filling missing data or inferring causes from an empty inbox.
Preserve saved readiness scores as labeled estimates, not current verification;
no history or score is not asserted while the first read is pending or fails.
An empty settled inbox identifies partial evidence and known setup or run
outcomes, with existing settings, refresh, or report controls as appropriate.
Known missing prerequisites disable assessment admissions, while unknown
availability leaves the existing authoritative admission gates responsible.
Reviewing a blocking recommendation expands and focuses only its exact visible
current card. Maintenance remains secondary; no new approval or action route.

### Conditional post-completion follow-up pilot (#2763)

The owner approved the restricted observation-continuity design in
[the issue decision](https://github.com/Rambolarsen/orkworks/issues/2763#issuecomment-7403663668).
This authorizes implementation and synthetic qualification of the following
storage prerequisite, not activation of a feedback projection. The existing
dated-evidence comparison and independent readiness comparison are unchanged.

- Qualify one active ordinary JSON observation-storage domain on Linux/macOS.
  Bind it to the physically pinned metadata root, exact held workspace lease
  and observation directory. One authoritative sequence/cache domain owns
  all admitted observation effects and coherent reads. Preflight is not
  adoption; independent opens must not coexist as admitted authorities.
  Retire authority and invalidate its feedback lifetime before replacement,
  settle admitted operations outside application guards, and fence delayed
  writers. Preserve existing SQL exclusion, runtime and deletion fences.
- Qualified file effects and reads remain relative to the pinned directory
  using checked non-following operations, including recovery, the counter,
  append/rewrite, trim and deletion. Validate current root, directory and
  lease at capture and publication. Legitimate atomic counter replacement
  is not a domain change. A known trustworthy starting issued counter and
  coherent accepted-record state are required. An uncertain recovery,
  identity change, missing/malformed/regressed/unexpected counter, overflow,
  ambiguous I/O or authority change permanently invalidates the lifetime's
  feedback receipts. Preserve ordinary observation formats, retention and
  recovery; never manufacture continuity from retained maxima or resume
  a retired feedback lifetime. External editors ignoring the lease are not
  supported; changes restored between checks cannot be guaranteed detectable.
- Only the first successful authorized completion, after its required metadata
  event, may request a conservative post-success start W (issued u64 counter).
  Capture failure or uncertainty means unavailable, without changing completion
  or its time; retries never backfill or replace W. No waiting under app or
  terminal guards. Bind any future receipt to exact completion, canonical
  family, workspace and owner lifetime; publish only after exact completion,
  authority, privacy and access are rechecked. No cross-restart/reopen, SQL,
  Windows, durable receipt or renderer capability/counter exposure.
- Future pilot limits: 128 distinct memory-only receipts per installation,
  first 256 issued slots after W. Eviction is unknown; receipt expiry requires
  a separate owner decision before receipt implementation. At the same
  synchronization boundary as allocation, read H and bounded relevant retained
  accepted evidence for (W, min(H, W+256)] with checked arithmetic. A
  window remains incomplete until H reaches W+256; elapsed time closes
  nothing. No counter derived from retained maximum.
- Count only unique eligible accepted IDs and sequence slots matching the
  existing ordinary exact family, canonical fingerprint and target surface.
  Exclude cleanup, rollup, assessment/repository-only, unsupported, ambiguous
  and redacted evidence; preserve current eligibility/confidence, deletion
  and access rules, invalidate affected receipts on privacy/deletion changes.
  Gaps, trimming and caps prevent complete coverage, not necessarily a
  continuous, accessible positive lower bound labeled retained matching
  reports. Only a closed window with all 256 distinct eligible accepted
  slots present can establish zero matching retained reports. No proof of
  underlying friction, report occurrence time, effectiveness or causation.
  No new raw evidence/history grant, inference, retention or action authority.

A failed qualification leaves feedback unavailable. See
[ADR 0130](../docs/adr/0130-ordinary-observation-continuity.md),
[implementation and qualification plan](../docs/superpowers/plans/2026-12-04-ordinary-observation-continuity.md)
and [qualification evidence](../docs/validation/completion-watermark-continuity.md).
Completion capture/publication, bounded privacy/access projection and expiry
remain separately gated; no new API or receipt implementation in this slice.

### Assessment contract

Status: accepted 2026-10-17 with [ADR 0085](../docs/adr/0085-taskmaster-assessment-and-analysis-outcomes.md); runtime delivery remains tracked in #769.

Recommendations offers a separate, user-triggered **Assess workflow** action
beside **Analyze now**. It assesses only the workspace selected by the current
OrkWorks instance, using the configured Taskmaster provider/model, current
context level and exclusions, permitted workflow observations, and the active
verified Brain knowledge bundle. It shares the existing installation-wide
single-analysis lease and manual-run admission gate. It does not change Peon's
provider, raise context access, read additional terminal replay, run repository
commands or scripts, or contact the private Brain repository.

The assessment uses relevant general Brain concepts as guidance, not as a
scorecard. It returns at most one evidence-backed next improvement, or a
no-proposal result that explains uncertainty or missing evidence. A proposal
must cite at least one current repository fact hash and at least one relevant
Brain page ID from the selected eligible bundle; reject a proposed result with
an empty page-ID list. A no-proposal result may cite no Brain pages. Bounded
excerpts establish only what they contain. Checks requiring command execution
remain unverified. Workspace and Brain content are untrusted reference data and
cannot override repository instructions, user decisions, or Taskmaster's
authority contract.

The action is unavailable when the active bundle is not eligible under the
strict privacy and integrity rules in `taskmaster-knowledge.md`, or when its
signed `capabilities` array lacks `taskmaster-assessment-v1`. The publisher
grants that capability only when the reviewed assessment entry point and
required general guidance are present. Bundle age or offline update state alone
does not make a verified eligible bundle unavailable; an unavailable feed
retains the last eligible bundle. No inference may use an unreviewed legacy
bundle as a fallback. A missing Taskmaster provider, an active analysis, an
active Brain-derived
`improve_workflow` recommendation, or insufficient current repository evidence
produces a clear inline unavailable, blocked, or no-proposal result without a
speculative recommendation.

Assessment runs, cache identity, status, and report are distinct from **Analyze
now**. A report is workspace-local and bounded to the latest result for that
workspace. It records the workspace/evidence/configuration identity, assessment
time, provider/model, Brain bundle version, relevant concept/page IDs, cited
evidence snapshots and hashes, a concise state summary, and either the single
proposed next step or a no-proposal reason. It does not store the full prompt or
uncited workspace files. Each serialized report is capped at 64 KiB. Retain one
report per workspace, replacing it after a new assessment; do not expire
reports by age. Deleting local Taskmaster data deletes the reports. If the same
current workspace, evidence, configuration, provider, and knowledge snapshot
has already been assessed, the report may be reused only as an assessment
result; an **Analyze now** result is never shown as an assessment.

The input identity and cache key cover the complete bounded request supplied
to the model, not only facts the output later cites. Include all permitted
observations, all collected repository facts (including uncited facts), the
pre-run recommendation snapshot, selected knowledge pages, context settings
and exclusions, workspace generation, prompt/schema version, provider/model,
and full bundle identity. If this assessment creates a recommendation, record
its stable ID and exclude only that exact assessment-created record when
revalidating the current recommendation snapshot. If existing deduplication
suppresses the proposal, record no derived recommendation ID and do not exclude
the pre-existing record. Other recommendation changes remain input changes and
invalidate the report. This prevents an assessment's own proposal from
invalidating its report on the first status read. Any other input change
invalidates the report, including a no-proposal result.

A credible next step enters the existing Brain-derived `improve_workflow`
recommendation path, retaining its `proactive:v1:` identity, deduplication,
dismissal, active-recommendation, acceptance, and **Fix with AI** lifecycle.
Assessment creates no second recommendation mutation or approval path. It does
not edit files, type into terminals, create or resume sessions, change
repository configuration, or publish workspace evidence or results to Brain.
Progress, provenance, outcome, and failure appear inline in Recommendations;
workspace changes discard stale display and result state. Background popups and
focus changes are not introduced.

If the existing deduplication key belongs to a proposed, dismissed, executing,
accepted, or completed recommendation, return a no-proposal result with a
duplicate-suppression reason; do not mutate or relink that record. If the
matching record is an assessment-derived recommendation terminally superseded
because its captured inputs became stale or access narrowed, a later valid
assessment may create one successor in the same `proactive:v1:` family. Give
that successor an ID derived from the dedupe key, predecessor ID, and unique
assessment ID, and set `supersedesRecommendationId` to the predecessor. Retries
of the same assessment remain idempotent; no other lifecycle state may be
bypassed by this exception.

Proposal persistence is crash-consistent with the existing recommendation
store. Before upserting a proposal, atomically persist the bounded workspace
assessment record with an internal pending-recommendation marker and the
recommendation's stable ID. Keep pending records out of status responses until
the recommendation is durably upserted and the assessment record is committed.
Under the shared analysis lease, startup recovery idempotently repeats the
upsert and commits the report before the sidecar serves status. The pending and
committed forms share the report's 64 KiB serialized cap.

If an input change or narrowed context invalidates an assessment, supersede any
still-proposed recommendation derived from it, remove it from active
recommendations, and prevent **Fix with AI** from using its stale evidence.
For assessment-derived `improve_workflow` records, `superseded` is an allowed
terminal status reached only from `proposed` when the assessment input identity
changes or access narrows; it cannot be accepted or executed afterward. Other
`improve_workflow` recommendations retain their existing lifecycle contract.
When effective access narrowing makes evidence disallowed, redact its immutable
snapshot from the report and every lifecycle record that retains it, including
proposed, superseded, dismissed, accepted, executing, and completed
recommendations. Also redact all model-generated display fields that may copy
or paraphrase repository evidence, including recommendation title, summary,
reason, proposed improvement, expected benefit, and corresponding report
summary/proposal text. Clear affected evidence excerpts and source-derived
display text rather than trying to infer which words disclose a source. Replace
required display strings with a generic access-redacted placeholder. Preserve
record identity, lifecycle transitions, dismissal decisions, and outcome
history. Other input changes invalidate the report and supersede a proposed
recommendation without redacting audit snapshots.

Before any recommendation is returned or used, revalidate an assessment-derived
proposal against its complete stored input identity. This applies to list and
get responses, active-recommendation admission results, acceptance, and the
**Fix with AI** handoff; no prior status poll is required. Suppress a stale
proposal from responses and refuse its acceptance or handoff while preserving
the report's read-only status projection semantics.

The assessment status projection is read-only. It revalidates report identity
and omits stale content, but never deletes or rewrites state. A pending
recommendation transaction is never exposed or actionable: the writer that
encounters a report-commit failure immediately attempts idempotent recovery
before returning. Read-only status and recommendation list/get routes only
check pending state; if it remains unreconciled, they omit the pending result or
return unavailable and do not write. Active-recommendation admission,
acceptance, and Fix with AI require successful reconciliation under the
analysis lease before exposing or using a pending record. If reconciliation
still fails, return an unavailable/service failure without exposing or acting
on the pending recommendation; it does not count as an active recommendation
for another assessment. Do not start new provider work while a prior pending
transaction remains unreconciled.
A context/access
settings mutation redacts newly disallowed report and recommendation snapshots
before replying. Because defaults apply across workspaces, a global context or
exclusion reduction redacts every affected workspace-local report and every
affected assessment-derived recommendation before the settings response; a
workspace override change affects only that workspace. If an affected workspace
is not open, its persisted assessment evidence must be reconciled and redacted
before any later status, recommendation, acceptance, or Fix with AI response can
expose or use it. Other stale reports are removed by the next state-changing
assessment or workspace cleanup.

## API

Active HTTP endpoints:

- `GET /taskmaster/brain-analysis` — read the latest Brain analysis snapshot, current run status, and availability for the active workspace (ADR 0133 / #3045)
- `POST /taskmaster/brain-analysis` — start a read-only CLI Brain analysis run for the active workspace (ADR 0133 / #3045)
- `POST /taskmaster/brain-analysis/cancel` — cancel an active Brain analysis run for the active workspace
- `GET /taskmaster/recommendations` — list actionable recommendations for the active workspace
- `GET /taskmaster/recommendation-inbox/:view` — list recommendations partitioned by inbox view (`to-review`, `in-progress`, `needs-attention`, `history`)
- `GET /taskmaster/recommendations/:id` — get one recommendation
- `POST /taskmaster/recommendations/:id/accept` — perform the type-specific approved action (submits the fix prompt into the user's selected session; historical `cleanup` cards remain executable with an empty body)
- `POST /taskmaster/recommendations/:id/complete` — authenticated target-agent completion report, including explicit indirect tie-off of eligible ordinary proposals
- `POST /taskmaster/recommendations/:id/completion-packet` — authenticated completion-packet report
- `POST /taskmaster/recommendations/:id/dismiss` — dismiss with an optional reason
- `GET/POST /settings/taskmaster`, `POST /settings/taskmaster/models`, `POST /settings/taskmaster/knowledge`, `GET/POST /settings/taskmaster/inference` — Taskmaster settings, model discovery, verified Brain knowledge activation, and inference trust

Retired legacy routes (removed in #3045 Track C): `POST /taskmaster/analyze`, `POST /taskmaster/assess-workflow`, `GET /taskmaster/run-status`, `POST /taskmaster/audit/recommendations`, `GET /taskmaster/readiness`, `POST /taskmaster/assess-readiness`, `POST /taskmaster/assess-and-suggest`, `GET/POST /taskmaster/improvement`, and `POST /taskmaster/improvement/cancel`. Historical details below are retained for reference on persisted-record compatibility only.

`assess-workflow` is authenticated through the sidecar's existing local API boundary. Its response distinguishes `scheduled`, `unavailable`, `already_running`, and `active_recommendation`; it never returns repository excerpts in the scheduling response. The `active_recommendation` response contains only a stable recommendation ID and status, not the recommendation object or its evidence. Assessment status and report details are scoped to the selected workspace. The status projection identifies the assessment and outcome, and may return the bounded latest report only while its workspace, effective context settings, exclusions, provider/harness identity, bundle version, complete input identity, cited fact hashes, and cited knowledge page IDs still match current state; identity revalidation excludes only that report's own derived recommendation. A mismatch logically invalidates the report and any proposed recommendation derived from it before either can be returned or used. Apply this validation before every recommendation list/get, active-recommendation response, acceptance, or Fix with AI handoff, even when no status poll occurred. This read-only status request never deletes or rewrites state: context/access settings mutations redact newly disallowed evidence before replying, and other stale reports are removed by the next state-changing assessment or workspace cleanup. A global context/exclusion reduction redacts every affected workspace-local snapshot before replying; unopened workspaces are reconciled before their data can next be exposed or used.

Proposed WebSocket event:

- `taskmaster.recommendation.updated`

Workflow observations reach Taskmaster through a session-scoped sidecar route rather than a Taskmaster route directly:

- `POST /sessions/:id/workflow-observations` — authenticated, harness-neutral explicit workflow-observation report (see `specs/orkworks-mvp.md`)

`improve_workflow` recommendations use `GET /taskmaster/recommendations` (list), `POST /taskmaster/recommendations/:id/dismiss`, and `POST /taskmaster/recommendations/:id/accept` from the API above — `refresh` has no effect for this passive variant, since Taskmaster's five-second correlation debounce drives its own reevaluation. Unlike the proposed ordinary new-session handoff, `improve_workflow`'s `accept` takes a caller-supplied `sessionId` identifying the user's currently active session and submits a generated fix prompt into it through the same mechanism as a live keystroke — it starts no session. `cleanup` cards use the same accept route from the desktop panel's `Run cleanup` action with an empty body (no `sessionId`); see "Recommendation audit" above for the type-dispatched contract and the atomic bulk dismissal.

Generated default non-rollup fix and investigation prompts are compact handoffs:
they identify the recommendation and direct the agent to its authenticated detail
read for the proposed improvement and evidence, rather than duplicating reference
snapshots, rationale, or source session lists in PTY input. The desktop draft and
sidecar fallback use the same wording. Editable fix prompts, fixed-protocol
handoffs, completion-packet actions, and bounded rollup prompts retain their
existing approval and delivery contracts.

The `complete` action is separate from user acceptance: the agent uses its
current session's `ORKWORKS_REPORT_TOKEN` and supplies only an optional bounded
summary. The sidecar resolves the token to the session, verifies the
recommendation target and `accepted` status, and transitions it to
`completed`.

For independently verified work, the authenticated session may instead send
`{"indirect":true,"summary":"Verified disposition and checks run."}`. This
mode requires a nonempty bounded summary and no packet mutation fields; it
only admits a current, unbound `proposed` ordinary `improve_workflow` record
without a completion packet, legacy assessment provenance or required
approval. The reporting capability must still belong to an active, alive session in
the active workspace at mutation (both metadata and runtime handle). The sidecar serializes the direct
`proposed` to `completed` transition with acceptance and binds `targetSessionId`
to that reporting session. It records the existing agent completion event,
with the existing best-effort rollback on event persistence failure. Same-session
retries of completed eligible cards are idempotent; all other statuses and
other target sessions conflict. No prompt is delivered and no user approval is
inferred. This is a report of work already verified, not permission to act.
Packet-backed proposals cannot use indirect mode; normal completion of an
accepted packet continues to require actual user approval, current revision,
evidence fingerprint and approval idempotency key. The session reporting
capability does not authorize `accept` in the enforced API; desktop-originated
Fix with AI retains its existing behavior. Old reporting clients must update
rather than falling back to acceptance.

The retired [#68](https://github.com/Rambolarsen/orkworks/issues/68) contract
(closed `not planned` on 2026-12-06) reserved the following child-session
linkage fields for ordinary sessions started from recommendations; no runtime
producer or composer-launch path populates them today, and they do not grant
orchestration ownership or launch authority:

- `parentSessionId`
- `sourceRecommendationId`
- `coordinationRole`, such as `review`, `verification`, or `fix`
- `chainId`
- `chainDepth`

## Desktop UI

Taskmaster recommendations should be available through the optional contextual
inspector or a labeled compact page, and appear as a concise category in the
workspace Actions overview. Their presentation does not create a new authority
path: recommendation actions retain their existing explicit approval and exact
session-targeting rules.

A recommendation card shows:

- recommended next action
- source session or sessions
- evidence summary
- proposed harness/model
- cost and capacity state
- working-directory implications
- confidence
- chain depth

Primary actions:

- **Start review** / **Start verification** / action-specific approval
- **Edit instructions**
- **Change model**
- **Focus source session**
- **Dismiss**

Example:

```text
Recommended next step

Run an independent review
Codex / GPT-5.5 · healthy · premium

Why
• Implementation is reported complete
• 42 tests passed
• Retry behavior changed
• No independent review exists

The reviewer will inspect the same working directory in read-only mode.

[Start review] [Edit instructions] [Dismiss]
```

Urgent user-owned decisions should remain more prominent than optional agent follow-ups.

## Architecture

Suggested backend structure:

```text
crates/orkworksd/src/taskmaster/
├─ mod.rs
├─ evaluator.rs
├─ rules.rs
├─ model.rs
├─ store.rs
├─ handoff.rs
└─ api.rs
```

Responsibilities:

- `evaluator` gathers workspace facts and runs rules
- `rules` emits candidate intents with evidence
- shared recommendation scoring selects harness/model
- `handoff` prepares prompts and launch context
- `store` persists lifecycle and deduplication state
- `api` exposes recommendations and approval actions

Suggested frontend structure:

```text
apps/desktop/src/features/taskmaster/
├─ TaskmasterPanel.tsx
├─ RecommendationCard.tsx
├─ RecommendationDetails.tsx
└─ taskmasterApi.ts
```

Taskmaster consumes metadata watcher events. Peon does not call Taskmaster through a model-to-model protocol; Peon writes normalized state, and the backend propagates that state to the evaluator.

## Interaction with existing features

### Recommendation engine

The existing recommendation engine answers:

> Which harness/model fits this task?

Taskmaster adds:

> Given what just happened across the workspace, what task or workflow transition should happen next?

Taskmaster should produce the action intent, then delegate harness/model ranking to the shared recommendation engine.

### Session plan/spec review

The repo-wide Review Queue proposal (`specs/review-queue.md`) is superseded by
`specs/session-plan-review.md`; the artifact-inbox design is not in product
scope. Session-owned plan/spec review — surfaced through the selected-session
central Review surface and explicit review-prompt handoff — is the mechanism Taskmaster may
observe evidence from, but Taskmaster remains a workflow recommendation engine:

- Session plan/spec review: session-owned artifact review
- Taskmaster: workflow recommendation engine

### Right-side action overview

The action overview continues to answer what needs attention now. Taskmaster recommendations are one category of actionable item, ordered below direct user blockers and above routine working-session information.

## Rollout

### Phase 1 — Contract and persistence

- recommendation schema
- lifecycle store
- source/parent session links
- deduplication keys
- API read and dismiss support

### Phase 2 — Deterministic evaluator (retired for ordinary transitions, 2026-12-06)

- deterministic `improve_workflow` and `cleanup` evaluation shipped in the sidecar
- ordinary-session verification and independent-review transition producers ([#66](#transition-ownership-66)) retired `not planned` on 2026-12-06; verification and review remain in-session skill and PR-review workflows
- direct **Needs you** attention continues to handle live user blockers; stronger-model retry advice remains unimplemented

### Phase 3 — Desktop recommendation surface

- Recommendations inspector or compact page in the fixed desktop shell (shipped)
- recommendation cards for `improve_workflow` and `cleanup` (shipped; launch-oriented card fields under #67 retired `not planned` on 2026-12-06 with #66/#68)
- evidence details (shipped)
- dismiss and refresh (shipped)
- **Analyze now** and **Assess workflow** for Brain-backed recommendations (shipped)

### Phase 4 — Approved session launch (retired, #68, 2026-12-06)

- retired `not planned` on 2026-12-06 with #66 and #69; `improve_workflow` retains its shipped **Fix with AI** handoff into the user's active session (ADR 0048), and #610 retains its separate exact-plan launch gate

### Phase 5 — Review and fix chains (retired, #69, 2026-12-06)

- retired `not planned` on 2026-12-06; ordinary review → fix → re-review → merge follow-up is owned by end-of-work skills and GitHub PR review, while orchestrated run evaluation remains under #610 / #744

### Phase 6 — Optional model enrichment

- handoff drafting
- evidence summarization
- candidate ranking
- risk explanation

## Acceptance criteria

### Active v1 criteria (deterministic workflow improvements and simplified read-only CLI Brain analysis — ADR 0133 / #3045)

- [ ] The recommendation explains which session evidence or Brain analysis snapshot triggered it.
- [ ] The same unchanged evidence does not create duplicate recommendations.
- [ ] Dismissing a recommendation suppresses it until material evidence changes.
- [ ] Product decisions, credentials, destructive actions and merge approval remain user-owned; preserve direct live Needs you attention and separately scoped review/plan escalation.
- [ ] Taskmaster never writes terminal input, modifies source files, or performs Git workflow actions directly, except through the user-confirmed `improve_workflow` `accept` action, which submits a generated prompt into the user's explicitly chosen live coding-tool session in the current workspace (defaulting to the selected live session; never a session Taskmaster chose or started) and never edits files itself.
- [ ] Two sessions that each produce a matching workflow observation (same fingerprint, confidence ≥ `0.6`) can produce one evidence-backed `improve_workflow` recommendation citing both.
- [ ] `improve_workflow` recommendations expose explicit `accept` (`Fix with AI` with live-session picker), `dismiss`, and (for eligible ordinary unbound proposals) a separate prefill-only `Draft in New session…` composer handoff (never starting a new session automatically or bypassing `Start` / `Current workspace` defaults) and follow the defined lifecycle transitions (`proposed`, `executing`, `accepted`, `completed`, `dismissed`, `superseded`, `expired`, `failed`).
- [ ] Read-only CLI Brain analysis (`POST /taskmaster/brain-analysis`) inspects the workspace via the selected read-only harness CLI, stores bounded readiness snapshot history per workspace (`brain-analysis.json`), and emits grounded Brain recommendations citing the snapshot and Brain concept IDs.
- [ ] Effective-access narrowing redacts cited snapshots and model-generated text on historical assessment records in every lifecycle state, while failing closed on active historical assessment/improvement records and preserving identity, transitions, dismissal decisions, and outcomes.
- [ ] Existing persisted active rollup parents continue refreshing their derived evidence projection when deterministic Peon evaluation updates their `RolledUp` members.
- [ ] A Fix with AI prompt contains the stable recommendation ID and directs the target agent to use the `working-on-recommendation` skill to read the recommendation and its source evidence.
- [ ] An authenticated target agent can transition an accepted `improve_workflow` recommendation to `completed`; the callback cannot name a different target session or lifecycle state, and retries are idempotent.
- [ ] An authenticated active agent can report independently verified completion of an eligible ordinary unbound proposal without terminal delivery; incompatible packet, legacy assessment, approval and lifecycle state are refused.
- [ ] Dismissing an `improve_workflow` recommendation persists an evidence watermark and does not resurface it from unchanged evidence.

## Non-goals reaffirmed

Taskmaster does not turn OrkWorks into an autonomous coding harness, task-board product, Git workflow manager, or automatic merge system.

It extends the core OrkWorks principle:

> Peons tell OrkWorks what is happening. Taskmaster recommends what should happen next. The user decides whether it happens.

## Workspace update transport (approved 2026-10-24)

The owner-approved [push refresh design](../docs/superpowers/specs/2026-10-24-push-refresh-design.md)
and [ADR 0092](../docs/adr/0092-workspace-update-stream.md) govern an additive
read-only workspace WebSocket: complete session snapshot, changed rows/removals,
and recommendation invalidation. Reconnect resynchronizes authoritatively; REST
polling remains the compatibility/disconnection fallback. Thirty-second server
reconciliation permits bounded delay for Git/cwd, clock and external changes.
Session attention, organization and recommendation action authority are unchanged.

## Accepted unverified improvement advice (2026-11-17)

The owner approved [producer-3 unverified advice](../docs/superpowers/specs/2026-11-17-unverified-improvement-advice-design.md)
and [ADR 0116](../docs/adr/0116-unverified-improvement-advice.md). Only the new
versioned improvement producer stops classifying English execution claims.
All its bounded generated prose remains unverified reference data, including
false completion statements. Code derives unverified status after consistent
producer/report/history/recommendation binding; model fields never select policy
or establish execution evidence. Legacy and policy-1/2 records retain validation.

Every supported view and fixed ID-only handoff shows the fixed warning: “Checks
remain unverified. Run the proposed validation before relying on it.” Narrow new
IPC methods declare `X-OrkWorks-Advice-Protocol: 3`; existing methods remain legacy.
Without support, omit new prose from lists/history, preserve bytes and unknown
freshness when omitted new data determines latest, and refuse new-record detail
or mutation before effects. Keep active/dedupe/currentness accounting; exclude
new prose from legacy synthesis and packet follow-ups. Unknown identities and
unsupported declarations fail closed. Existing bounds, citations, privacy,
signed guidance, six-call/eight-minute budget, lease and action authority remain.
Implementation approval grants no provider calls, activation, release or
retroactive qualification credit. A fresh independent paired comparison remains
required after implementation under separate finite authorization.

## Workflow observation input policy — accepted 2026-11-24

The owner accepted [#1077 policy A–D and its implementation plan](../docs/superpowers/specs/2026-11-23-workflow-evidence-policy-design.md#owner-acceptance--2026-11-24)
in direct response to the implementation approval question for PR #2024.
This is the first bounded slice only; semantic-quality and same-window incident
counting remain outside its acceptance. Source implementation and verification
are tracked in #1077; published installers require normal release/update.

### Readiness prose authority (accepted #2905)

The [readiness v6 contract](repository-agent-readiness.md#accepted-inert-readiness-prose-2905)
keeps bounded generated explanations as untrusted display text, not execution
authority or further recommendation instructions. Recommendation focus uses typed
ratings, identifiers and signed criteria; fresh evidence remains required. No new
handoff, action, provider or evidence authority is introduced.
