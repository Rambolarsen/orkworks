# OrkWorks — Updated MVP Direction


Mission Control for AI Agents

## Naming and Terminology

Product name: **OrkWorks**.

Protocol directory: **`.orkworks/`** (under `~/.orkworks/`, see [ADR 0018](../docs/adr/0018-global-metadata-store.md)).

Low-cost metadata worker: **Peon**.

Use normal engineering terminology everywhere else: sessions, events, capacity, recommendations, workspaces, worktrees, harnesses, and models. Avoid expanding the fantasy theme into additional product terms. Peon is the single memorable product-specific worker name.


## Product Boundary

OrkWorks is a local-first observability and recommendation layer for AI coding sessions.

The app should help the user understand:

- what AI terminal sessions are currently running
- what each session is doing
- which sessions need user attention
- which sessions are blocked, failed, done, stale, or working
- which harnesses/models are capped, degraded, healthy, cheap, or expensive
- which harness/model is recommended for the next task
- what repo, branch, directory, or worktree each session is running in

OrkWorks should not own the user’s development workflow by default.

It should observe and recommend before it controls. It does not replace Claude Code, Codex, OpenCode, GitHub Copilot CLI, or Antigravity CLI.

## Revised Product Principle

A bad version says:

> Here are twelve terminals.

A good version says:

> Two sessions need your input.  
> One session is done and ready for review.  
> Three are working.  
> One agent is running in a dirty shared workspace.  
> Claude is capped.  
> For your next implementation task, use OpenCode + DeepSeek.

The app should reduce cognitive load without taking over the repo workflow.

## Control Boundary

OrkWorks should own:

- terminal visibility
- session overview
- session metadata
- session status detection
- terminal activity monitoring
- capacity/cap tracking
- harness/model recommendations
- optional repo-local metadata files
- optional Peon metadata normalization

OrkWorks should not own by default:

- git workflow
- branch strategy
- merging
- rebasing
- resetting
- stashing
- branch deletion or force-discarding uncommitted worktree changes
- task decomposition
- automatic terminal input outside the explicitly approved session-plan review path in
  `specs/session-plan-review.md` and the fixed terminal-protocol reply exception below
- automatic command approval

For a qualified managed terminal, its live PTY driver may answer a fresh,
standalone OSC 10 or 11 color query with a fixed-format reply derived from
the runtime's bound palette. The driver answers only its own original live
output. Replay and recovery cannot initiate a reply. The exception grants no
command, prompt, approval, or renderer-provided input authority. Production
eligibility starts empty under
[ADR 0128](../docs/adr/0128-live-pty-color-reply-ownership.md).

Workflow actions may be added later as explicit opt-in conveniences, such as the opt-in launch-time managed worktree convenience accepted in [ADR 0125](../docs/adr/0125-opt-in-worktree-launch-for-new-sessions.md) ([#2306](https://github.com/Rambolarsen/orkworks/issues/2306)).

## Git and Worktree Context

Git worktree support should be context detection first, not workflow control.

OrkWorks should detect and display Git context for each terminal session:

- current working directory
- Git repository root
- current branch
- whether the directory is a Git worktree
- whether the working tree is dirty
- changed file count
- live added/removed line counts for uncommitted changes
- changed files where practical
- relationship between multiple sessions in the same repo
- whether multiple sessions are sharing the same working directory

OrkWorks may use this context for recommendations.

The session Details Git row shows current uncommitted changes as, for example,
`3 files · +124 −37`. Compare the working tree against `HEAD`, accounting for
staged and unstaged changes together without double counting, and include
non-ignored untracked files. Before the first commit, use an empty-tree
baseline. Detect renames before counting lines so pure renames contribute no
line changes. Binary files count as changed files but contribute no line totals.
Clean repositories show zero line totals; unavailable statistics are omitted,
never substituted with zero. Refresh through the existing session Git-context
projection and reuse the diff for sessions sharing a worktree. These totals
describe the worktree, not edits attributable to one session; sessions sharing
a worktree show the same totals. No coding-tool status-line parsing is needed.

The read-only selected-session changes viewer is specified in
[selected-session Git changes](session-git-changes.md), tracked by
[#96](https://github.com/Rambolarsen/orkworks/issues/96). It distinguishes net
uncommitted changes against HEAD from committed branch changes since the merge
base with a visibly selected base ref. The concrete design and scoped plan were
owner-approved on 2026-10-24. Reading changes does not grant Git mutation or
result-acceptance authority.

Example recommendations:

```text
This session is running in a separate worktree. Good isolation for parallel agent work.
```

```text
Three active sessions are running in the same dirty workspace. Consider using separate worktrees for new coding tasks.
```

```text
This looks like a review/debugging task. Running in the main workspace is probably fine.
```

```text
This looks like a risky implementation task. A separate worktree may be safer.
```

The user, repo skill, harness, or existing workflow decides whether to create a worktree.

By default, OrkWorks observes Git context without mutating the repository or
switching branches in the primary checkout. Two narrow opt-in exceptions exist:

1. **Opt-in launch-time managed worktree for new agent sessions**
   ([ADR 0125](../docs/adr/0125-opt-in-worktree-launch-for-new-sessions.md),
   tracked by [#2306](https://github.com/Rambolarsen/orkworks/issues/2306),
   owner-approved on 2026-11-28): in a non-bare Git workspace with at least one
   commit, the user may explicitly opt into **New worktree** (always defaulting
   to **Current workspace**) from the New Agent Session composer, choosing a
   strictly local or remote-tracking base branch without running `git fetch`.
   OrkWorks provisions the worktree strictly under
   `~/.orkworks/worktrees/<workspace-hash>/<worktree-id>/`, reconciles enabled
   workspace hooks safely without editing tracked files or writing unignored
   files, exports `ORKWORKS_MANAGED_WORKTREE=1` with a pinned `worktreeBinding`,
   and performs fail-closed clean-only worktree removal (never `--force`, never
   deleting branches) on Archive or Delete while preserving and flagging dirty
   worktrees for revisit.
2. The proposed [ordinary-child orchestration extension](taskmaster.md#proposed-ordinary-child-orchestration-extension)
   is a separate opt-in exception, tracked by
   [#610](https://github.com/Rambolarsen/orkworks/issues/610). Its scope alignment
   was accepted in PR #747; detailed contract review, capability evidence and
   scoped implementation approval remain required before runtime work. One UI-created
   parent run coordinates separate exactly approved research/execution plans;
   completion of research permits synthesis, not execution launches. An exact
   immutable plan approval is required before provisioning branches/worktrees or
   launching declared children through the existing sidecar. Independent chains
   use separate worktrees; sequential reuse within one plan requires an ended
   predecessor and the user's explicit quiescence acknowledgement.

Each child task has one attempt. OrkWorks does not transfer code, commit, merge,
rebase, push, change existing branches or delete branches. Child edits remain
for manual integration. The initial slice has no automated worktree cleanup;
any later separately reviewed removal requires a clean, quiescent, plan-owned
worktree and preserves branches/commits. Coding-tool profile/delivery evidence,
detailed contract review and scoped implementation approval remain prerequisites;
native confinement is not claimed or required by this proposed slice.

## Repo Skills Boundary

Repo skills and OrkWorks may overlap, but they should have different responsibilities.

OrkWorks is the runtime observability layer.

Repo skills describe how agents should behave inside a repository.

The split should be:

```text
OrkWorks = observe sessions, detect state, show overview, recommend next action
Repo skills = tell agents how to work in this repo and how to report status
Peon = fallback metadata normalizer when agents do not report well
```

Repo skills may instruct agents to:

- read and patch session metadata through the sidecar API, with the installed
  reporting helper, when the launch advertises
  `ORKWORKS_SESSION_STORAGE_PROTOCOL=sidecar-v1` or
  `ORKWORKS_SESSION_METADATA_API_VERSION=1`. Agents never write session JSON
  files. Without either marker they do not report metadata, and OrkWorks observes
  the terminal instead
- append events to `.orkworks/events/<session-id>.ndjson`
- summarize current work
- report blockers
- report test status
- report files touched
- avoid merging unless explicitly asked
- follow the repo’s preferred branch/worktree workflow

Repo skills should not redefine the OrkWorks protocol.

OrkWorks should treat repo skills as instructions for agents, not as the source of application lifecycle logic.

### Skill inventory and installation

The owner-approved [workspace and personal skills design](workspace-skills.md)
extends the desktop with separate scope inventories and explicitly reviewed APM
additions. It grants no agent lifecycle or orchestration authority.

## Harness-driven session attention

**Design approved on 2026-12-20 in [ADR 0153](../docs/adr/0153-harness-attention.md).**
This is the target for migrated runtimes. Until each integration qualifies,
the existing priority, hook activation, dismissal and fallback contracts below
continue to describe its behavior. The [owner-approved development trial](../docs/agents/harness-integration-contracts.md#try-native-claude-attention-in-development)
applies this contract to qualified Claude sessions only. It adds explicit
`unknown` to attention. Packaged applications keep their existing behavior.

The sidecar derives live attention from the harness's own events, including
qualified SDK or plugin subscriptions to the same running session. Use
deterministic, harness-specific terminal recognition for gaps. Peon describes
work. Its output cannot cause, prevent or prolong a state transition.

| Evidence for the current runtime | Expected result |
| --- | --- |
| Accepted new turn or current execution | Working |
| Foreground finishes with outstanding delegated work | Working until the last job settles and the harness is ready |
| Explicit user decision pending, even during background work | Needs You until resolved under the harness contract |
| Confirmed ready for another turn with no outstanding work or prompt | Idle |
| Missing, expired or contradictory evidence with no protected state | Unknown, excluded from automatic active-session archival |
| Process exits | Preserve the actual terminal outcome and discard live evidence |

Keep lifecycle, capacity, manual overrides, protected direct reports, blocked
and failed states distinct. A background completion alone does not finish
the parent. A quiet terminal alone proves neither readiness nor hook loss.
Every consumer must agree on the same projection, including the session list,
details, counts, alerts, automatic retention and Taskmaster. Guessed prompts
and historical Peon records must never become current requests for action.

## Metadata and Attention Source Priority

The following priority governs existing integrations. For migrated runtimes,
[the harness-driven contract](#harness-driven-session-attention) replaces this
ordering for live attention only.

Priority order:

1. User/manual override
2. Agent-reported metadata (`metadataSource: "agent"`), including explicit
   agent writes and validated harness attention signals in the current
   implementation
3. Peon inference
4. Backend deterministic inference
5. Process state only

Session metadata should include source and confidence where useful:

```json
{
  "status": "waiting_for_input",
  "summary": "Needs decision about API compatibility.",
  "metadataSource": "agent",
  "metadataConfidence": "high"
}
```

Valid metadata sources:

- `user`
- `agent`
- `codex_hook` (legacy alias normalized to the `agent` attention tier)
- `peon`
- `backend_inference`
- `process`
- `unknown`
- `debug` (debug-only temporary state injection; lower priority than normal runtime sources)

Peon must not overwrite higher-priority metadata unless the higher-priority metadata is stale or explicitly cleared.

For feature-gated Codex native approval sessions and independently qualified
non-native completion-mitigation sessions, the owner-approved written
contract keeps the complete attention tuple in the canonical session JSON. A
migrated integration sets
`ORKWORKS_SESSION_METADATA_API_VERSION=1` only for launches that also pass the
explicit native configuration and exact version/platform/protocol compatibility
gates, or the independently qualified non-native completion contract below;
unsupported launches retain direct JSON behavior. Its
agents must use the
authenticated versioned sidecar read/patch API for all metadata mutations,
with no direct JSON fallback. The marker declares the API-required write
protocol; native-clear eligibility remains disabled until an authenticated
GET and validation-only PATCH succeed from the agent's effective execution
context. A failed handshake keeps API writes required, fails closed on writes,
and leaves native clear disabled. Patches replace the complete attention tuple
or update separately scoped summary, plan, or descriptive work metadata. A
descriptive work update supplies its complete field snapshot because general
work metadata has record-wide provenance; partial snapshots are rejected.
Summary and plan updates use their existing independent provenance and cannot
promote retained work fields. Explicit `null` clears nullable values. The API
rejects stale revisions and the sidecar serializes the full
read/check/modify/replace operation with native clear. Legacy integrations
retain direct JSON behavior and cannot enable native clear. General work
metadata retains `metadataSource` and
`metadataConfidence`; the attention tuple has separate `attentionSource`,
`attentionConfidence`, `attentionOrigin`, and `attentionUpdatedAt` fields.
Direct agent, harness-hook, and Codex native attention writes share the
`agent` attention tier; `attentionOrigin` distinguishes `direct_agent`,
`harness_hook`, and `native_codex`. These are equal-priority producers, and
accepted attention writes revoke a prior native clear token. Only `user` is
strictly higher priority. Work-metadata patches preserve attention ownership
and do not refresh Peon's strict greater-than-15-second attention staleness
rule. That age rule applies to ordinary agent and hook attention; live
native-owned approval waits and validated Codex `PermissionRequest`
hook-owned waits remain protected regardless of age while their matching
runtime authority is current. Peon may continue updating non-attention
metadata during either wait. Hook/native resolution, accepted committed
terminal input, authority revocation, or session end removes the protection.
Accepted committed terminal input can supersede a native-owned or validated
Codex hook-owned permission wait through the trusted process transition, but
does not bypass a user override. A complete explicit agent clear relinquishes
the agent attention tier and permits immediate Peon inference. Native-enabled
eligibility also requires both authenticated metadata reads and a
non-mutating metadata PATCH preflight verified from the child execution
context under its effective sandbox profile.
Native clearing remains gated pending implementation, producer migration,
behavioral verification, and the separate #690/#763 gates. The specification
approval does not authorize runtime changes under #761. See the
[approved mediated metadata design](../docs/superpowers/specs/2026-10-08-codex-native-attention-layer-design.md).

The owner approved the [non-native completion mitigation](../docs/superpowers/specs/2026-10-23-codex-hook-completion-mitigation-design.md)
on 2026-10-23. It extends marker eligibility only for source-owned exact
version/platform/configuration rows with migrated producers and qualified
complete, ordered, single-root hook delivery. It still requires actual
child-context API bootstrap before any conditional clear. Permission waits are
immediate; only the exact serial completed invocation can clear its own wait.
Uncertain delivery/children, other prompts and competing attention writes stay
conservative. No such row is yet qualified, so existing direct launches remain
unchanged. Native startup/clearing gates remain independent and closed.

### Resolved harness capabilities and integrations

OrkWorks resolves versioned, embedded built-in harness definitions together
with sparse version-2 user overrides into one immutable registry. Launch,
resume, models, Peon, capacity, native signals, voice projection, and workspace
integration status all read that one snapshot. A definition expresses support
by the presence of a closed capability binding; it does not use independent
"supports" booleans. User overrides preserve omitted built-in fields, while
complete custom definitions cannot directly select compiled signal handlers,
reporters, or authority-bearing paths. An explicitly supported duplicate
operation may attach a sidecar-owned, allowlisted compatibility profile stored
outside the editable custom definition; the profile derives an existing closed
binding and cannot contain user-supplied code, paths, or handler selection.

Resume identity delivery safeguards (#1340) preserve the existing exact-ID
contract. OpenCode identity reports retry transient failures with bounded requests;
a failed delivery remains pending for later events, and attention is withheld
until identity delivery succeeds. Claude startup reports retain all existing
authorization checks; an authenticated report arriving before runtime activation
receives a retryable response and the reporter retries it within a bounded window.
Exact OpenCode resume must verify its native conversation in the CLI-selected
local store before dispatch. The path lookup uses the common discovery
environment plus only the [approved path settings](../docs/superpowers/specs/2026-11-07-probe-process-ownership-design.md#authority-and-caller-compatibility).
Keep interactive launch separate. Missing or unverifiable data fails explicitly without
selecting latest. This is a read-only availability check, not an atomic lock against
independent native-store deletion, an OrkWorks storage migration, or authority to
resume live sessions.

OpenCode adapter repair (#1331): the built-in `opencode` harness and
`open-code` integration use `opencode --standalone` for interactive launches
(with the existing model arguments) and `opencode --standalone --session <id>`
for exact resume. Explicit folder/repository latest choices retain their
existing `--continue` arguments under private-server mode. The installed
OpenCode 2.2.5 help advertises `--standalone`; the reporter runs in the server,
so that server must inherit the owning launch's reporting environment instead
of a shared service's environment. Identity still comes from plugin events as
`opencode_hook` at confidence 0.99. This adds no permission grants, typed status
probe, voice behavior, or reset commands (`/clear` and `/new` remain declared).
Registry command tests cover model/no-model launch and all resume strategies;
reporter fixtures retain capture and attention coverage. Existing records without
a captured native ID cannot gain exact resume by guessing the latest session.

The version-3 user document contains `version`, `overrides`, `custom`, and a
sidecar-owned `compatibilityProfiles` map. An override is keyed by the
immutable built-in ID. Arrays replace, nested objects merge, tagged-kind
changes replace the complete capability, and `null` removes only an optional
capability.
Legacy v1 arrays and version-2 documents remain readable and are migrated in
memory; only a later successful save writes v3. A failed write never publishes
an unpersisted registry. Compatibility profiles are sidecar-owned, keyed by
immutable custom harness ID, and validated against a compiled allowlist.

Each harness has read-only, independent integration axes: `enabled`, tool
detection, registration (`unsupported`, `absent`, `installed`, `drifted`, or
`error`), ownership, activation/trust, coverage, and diagnostics. Workspace
install, repair, and uninstall are explicit, idempotent actions only. They
require Electron-main confirmation and sidecar mutation authority; the
renderer and child processes never receive that authority. Mutations are
workspace-only, canonical/no-follow contained, ownership-aware, and durable
write-before-publish. OrkWorks never edits tracked/shareable configuration,
`.gitignore`, or arbitrary user hook commands. See
[ADR 0026](../docs/adr/0026-resolved-harness-capability-registry.md).

Short coding-tool version/help and native path-selection probes use invocation-owned
process groups/Jobs with cleanup after every outcome. Common version and image
checks, Codex isolation help and Unix native Codex capability checks
inherit only the approved launch, profile, temporary directory and
locale settings. Never retry with the full environment. Other callers retain
their own environment policies. Existing deadlines and capture rules remain.
Native setup or cleanup failure supplies no
capability evidence. Admission and pending reaping are bounded to 64 owners per
sidecar, with no retry at saturation. Escaped sessions and brokered launches
remain explicit limits under ordinary same-user access. See the
[approved probe contract](../docs/superpowers/specs/2026-11-07-probe-process-ownership-design.md).

### Codex terminal program status

For a live Codex runtime that emits OSC 7501, the sidecar uses the displayed
UI's program status as best-effort attention. The first valid Codex frame
supersedes its hook attention; late hooks cannot reopen a wait. Working,
blocked permission/question/auth, idle/done and error map to Working, Needs You,
Idle and Failed. Clear/unknown withdraws only terminal-owned attention.
Explicit user and agent attention remains protected in both live and durable
state, regardless of age. Peon summaries continue, but Peon and input heuristics
do not replace attention in this mode. A fresh runtime starts inactive;
non-emitting versions retain existing behavior. Terminal bytes are not an
authenticated channel and uncommon prompts may be missed. This accepted
tradeoff requires no observer, producer migration, new hook trust or native
approval-control capability. See [ADR 0093](../docs/adr/0093-codex-terminal-program-status.md).

<a id="antigravity-native-terminal-attention-limited-1516-activation"></a>

### Antigravity native terminal attention (limited source activation)

For source-qualified built-in Antigravity launches, reuse live OSC 7501 UI
status under the [accepted design](../docs/superpowers/specs/2026-11-24-antigravity-native-attention-design.md)
and [ADR 0120](../docs/adr/0120-antigravity-native-terminal-attention.md).
The owner accepted narrowed empirical coverage for CLI 1.5.16/1.5.17
on 2026-11-26 and 1.5.18 on 2026-11-27, and on 2026-12-06 extended the macOS
arm64 source route to stable Antigravity CLI releases `>= 1.5.16`
([#3050](https://github.com/Rambolarsen/orkworks/issues/3050)) so compatible
auto-updates inherit the qualified route based on the
[retained native trials and owner acceptance](../docs/validation/antigravity-native-status.md#owner-accepted-1518-source-activation-2026-11-27).
These retain question answer/cancel, explicit native rejection and one automatic
command without a prompt block for 1.5.16–1.5.18. Separate source-built desktop
checks establish 1.5.17 startup permission and 1.5.17/1.5.18 question
attention/clearing, plus 1.5.18 question cancellation and command-permission
attention and clearing after explicit rejection. One 1.5.18 exact-resume desktop
check also establishes question cancellation and attention clearing with Peon
disabled, a 2026-12-06 source-built sidecar check on 1.5.25 establishes
native question attention (`attentionReason: "question"`, persisted
`attentionOrigin: "antigravity_terminal"`) and clearing through Working to Idle
on built-in `--continue` (`latest_cwd`) resume with Peon disabled
([#3077](https://github.com/Rambolarsen/orkworks/issues/3077)), and isolated source-built desktop checks on 1.5.25 confirm rendered
`Needs approval` / `Attention 1` on startup approval and rendered `Question` /
`Attention 1` → Escape → `Working` / `Idle` / `Attention 0` clearing (both with
persisted `antigravity_terminal` provenance) on **Resume latest in folder**
(`--continue`) with Peon disabled. Human-operated confirmation, per-release live qualification beyond 1.5.18,
published-installer behavior and complete descendant cleanup remain unverified. This limited admission does
not claim full qualification. Versions below 1.5.16, prereleases, `LatestRepo` / custom routes, and other platform profiles remain gated. Force emission with source-owned launch environment only for the
admitted profile (built-in fresh launches, exact resumes, and `--continue` resumes); do not modify existing sessions, permission policy or user
settings.

Native blocked permission/question/auth maps to Needs You. Working, idle/done,
error and clear/unknown use the existing terminal attention semantics. Preserve
explicit user/separate-agent attention and runtime-generation fences. The first
recognized live frame supersedes later Antigravity attention hooks, while hook
identity capture remains available; non-emitting runs keep hook Working/Idle.
Peon preserves the complete Antigravity attention tuple before and after native
activation while continuing summaries and descriptive metadata. Do not bulk-
clear an existing Peon wait at rollout. A prose question without a native wait
remains unsupported. Silence, typing and replayed history cannot synthesize a
resolution. Native terminal evidence is spoofable best-effort display state,
not permission authority or an aggregate of unqualified child sessions.

### Live attention reason

When a live session enters **Needs You** (`waiting_for_input`) from a verified
coding-tool signal that distinguishes a manual approval from a user question, the
sidecar projects an optional, live-only `attentionReason` (`"approval"` or
`"question"`) on `SessionInfo` ([#1898](https://github.com/Rambolarsen/orkworks/issues/1898)):

- **Codex** (live OSC 7501, [ADR 0093](../docs/adr/0093-codex-terminal-program-status.md))
  and **Antigravity CLI** (qualified OSC 7501 profile, [ADR 0120](../docs/adr/0120-antigravity-native-terminal-attention.md)):
  `state=blocked` with `kind=permission` projects `"approval"`; `kind=question`
  projects `"question"`; `kind=auth` keeps generic **Needs You**. Auto-reviewed
  commands stay `Working` and never project a reason; legacy non-OSC Codex
  `PermissionRequest` hooks keep generic **Needs You**.
- **Claude Code** and **GitHub Copilot CLI** (owned notification hooks):
  `permission_prompt` projects `"approval"`; unambiguous `elicitation_dialog`
  or `elicitation_url_dialog` projects `"question"`; ambiguous/mixed unresolved
  Claude prompts keep generic **Needs You**.
- **OpenCode V2** (owned plugin): permission-only waits project `"approval"`;
  question/form-only waits project `"question"`; mixed simultaneous permission
  and question waits keep generic **Needs You**.
- **Generic Shell, Peon, direct agent patches, user overrides, debug
  injection, and remembered/historical sessions** always keep generic
  **Needs You** (`attentionReason` omitted).

`attentionReason` is never persisted in `SessionMetadata` and belongs strictly
to the current live wait: resolving the wait, starting a new wait (replacing
with the new reason or `None`), ending the session, or replacing the runtime
clears any prior reason. The desktop displays compact, accessible labels
(**Needs approval** / **Question** in Sessions and Actions, **Needs you ·
Approval** / **Needs you · Question** in Details, or generic **Needs you** when
absent) with a direct, read-only route to the live terminal that never sends
input to the PTY.

### Manual live status override

Users can manually override a live session's attention state through the
desktop-authorized `POST /sessions/:id/attention-override` route
([#473](https://github.com/Rambolarsen/orkworks/issues/473)):

- Supported manual states are `working`, `idle`, `needs_you`, `blocked`, and
  `failed`; capacity (`capped`) remains system-projected and cannot be forged
  via override.
- Setting an override persists `attentionSource: "user"` (`attentionOrigin:
  "user"`, `attentionConfidence: 1.0`), clears any stale `attentionReason` or
  Peon question fields, preserves descriptive metadata and activity timestamps,
  and outranks subsequent Peon, hook, process, and terminal-status attention
  writes under the source-priority order until the user restores automatic
  observation or the session ends.
- Restoring automatic observation (`action: "automatic"`) clears user attention
  ownership on that live session so automatic observers resume, while acting as
  a no-op if the session is already automatic.
- Dead, ending, or remembered sessions reject status overrides (`409 Conflict`).

### Dismiss a Peon alert

Approved in [#3733](https://github.com/Rambolarsen/orkworks/issues/3733).
The Sessions list offers **Dismiss** beside a live **Needs you** alert
attributed to Peon. The action is keyboard accessible and leaves the selected
session and terminal input unchanged. It never answers a question, approves a
request, changes a manual override or silences future observations.

The desktop sends one authorized `dismiss_peon` action to the existing
attention-override route with the workspace identity, session ID and displayed
`attentionUpdatedAt`. The sidecar checks the active workspace, live session,
Peon source, waiting status and exact attention timestamp in both the live and
stored state before committing. A changed alert or protected wait returns
`409 Conflict` without mutation. Missing or invalid identity data disables
dismissal. The desktop refreshes on conflict and never retries against a newer
alert. Older sidecars reject the unknown action without a fallback override.

Success clears only the wait and its prompt fields, leaving observation
automatic and preserving activity timestamps and descriptive metadata.
Native approval and question prompts, user overrides, capacity alerts and
ended or remembered sessions are ineligible.

### Proposed external Agent Host observation

[#2495](https://github.com/Rambolarsen/orkworks/issues/2495) proposes a
workspace-bound, read-only Copilot attention observer for explicitly selected
VS Code Agent Hosts. The [dormant observer design](../docs/superpowers/specs/2026-12-10-dormant-ahp-observation-design.md)
authorizes only test-only implementation against a pinned source profile before
native qualification. It does not authorize connections, credential access,
external session projection, attention writes or product activation. Current
managed-session and attention authority contracts remain unchanged.

### Deterministic harness-supplied signals

Session titles describe a stable task topic, separately from activity summaries.
Authenticated native Codex names may refresh on subsequent exact-identity reports;
unchanged names are no-ops. Peon uses a dedicated naming prompt and bounded task
context, with at most one successful contextual refinement after concrete work
output. A desktop-authorized manual rename wins until explicitly restored to
automatic naming, including across conversation resets. Title operations preserve
attention, native identity and activity timestamps. Legacy unknown title provenance
remains protected from native replacement. See [ADR 0098](../docs/adr/0098-contextual-session-titles.md)
and [#1203](https://github.com/Rambolarsen/orkworks/issues/1203).

Alongside Peon's LLM-based inference, some harnesses expose deterministic, higher-confidence signals that OrkWorks can consume directly instead of inferring them from terminal output:

- **Attention state** (`waiting_for_input` and related statuses): a harness's own notification mechanism — e.g. Claude Code's `Notification` hook — can call `POST /sessions/:id/attention` on the sidecar. Today, writes use `metadataSource: "agent"` with `metadataConfidence: 1.0` and respect the same priority/staleness rule Peon already respects: they cannot overwrite fresh `user` or fresh `agent` metadata, but always outrank `peon`/`backend_inference`/`process`/`unknown`. The proposed native-enabled path uses separate attention provenance as described above.
- **Session plan/spec association**: a harness may report an optional workspace-relative Markdown `planPath` independently of attention state; JSON `null` clears it and omission preserves it. When no harness path exists, OrkWorks may conservatively associate a valid printed path below `docs/superpowers/plans/` or `specs/`. The renderer receives availability and validated document content, never a filesystem path. **Review plan** opens the single central Review surface for the selected session and records a bounded return destination to Terminal or the originating Workflow; it does not create a document tab. Electron main may request the one user-approved fixed review prompt through its per-sidecar secret; the sidecar revalidates the artifact before PTY input. See [ADR 0025](../docs/adr/0025-authenticated-session-plan-handoff.md) and [ADR 0034](../docs/adr/0034-user-approved-session-review-prompt.md).
- **Harness-native session ID and Codex label enrichment**: a harness-specific mechanism (env var, hook JSON, structured JSONL event) reports the session's native ID via `POST /sessions/:id/harness-session`, tagged with a source string and confidence. This is the same generic capture endpoint used for OpenCode's `OPENCODE_SESSION_ID`, Claude Code's hook `session_id`, and Codex's hook `session_id`; when a Codex report also authenticates with `ORKWORKS_REPORT_TOKEN`, the sidecar may read the exact native thread from the supported local `state_5.sqlite` store and use `threads.name`, then `threads.title`, as the automatic session label. Unsupported or unavailable data preserves the existing label; prompt and rollout JSONL parsing is out of scope. See `skills/adding-harness/`.
- **Codex hook report transport under network sandboxing**: Codex hooks may be unable to POST to OrkWorks' loopback sidecar when command networking is sandboxed. For Codex only, the sidecar may give the session a private, temporary report mailbox and consume native harness-session reports from that mailbox. The mailbox relays identity reports only; it does not grant loopback or outbound network access to ordinary Codex commands. The sidecar applies the same in-memory reporting-token authentication, hook fingerprint/provenance checks, and Codex identity-reset rules as the HTTP route. The reporting token is never written to a mailbox file. Attention and other reports retain their existing transport. The mailbox path is a session reporting capability, not proof of which child process wrote a report; see [ADR 0069](../docs/adr/0069-codex-session-id-hook-report-mailbox.md).
- **Codex identity and resume integrity**: Codex CLI subagents are internal to their owning CLI session; they do not create OrkWorks sessions or receive independent OrkWorks session IDs. Retain the first accepted native Codex session ID; a different ID may replace it only on an authenticated root `SessionStart` with `source=clear` after OrkWorks recorded the explicit reset. Resume only with that exact ID and only when the corresponding thread row and rollout file exist in the supported local Codex store. Missing or unsaved IDs never fall back to another Codex conversation. See [ADR 0068](../docs/adr/0068-codex-subagents-share-owning-session-identity.md).
- **Claude/Copilot native identity across explicit resets**: Keep the OrkWorks
launch generation immutable. Rebind a native ID only for an exact reset
declared in the persisted harness definition. Reserve before PTY dispatch;
queue an early lifecycle report until successful delivery acknowledgement,
then advance the epoch, retire the old ID, clear the prior prompt tuple, and
bind the replacement. Failed or canceled delivery discards candidates and
preserves prior state. Copilot timestamps must be later than reservation
creation. Claude has no timestamp, so a delayed report from an earlier clear
may be accepted during a later reservation. The event/source claim is not
root-process proof. Copilot currently declares only bare `/clear` and `/new`;
prompt-bearing forms and `/reset` remain outside the accepted scope in ADR
0040 and issue #326.

**Accepted Claude-only exception, inactive pending qualification.**
When the terminal cannot establish an exact reset, allow an authenticated
Claude clear pair plus independent verification of the same live root process
under [ADR 0154](../docs/adr/0154-claude-clear.md). Block exact resume of
a confirmed retired conversation even if replacement verification fails.
Keep the existing rules for all other events and harnesses.
During qualification, authenticated Claude clear reports may trigger a
bounded local inventory comparison on a verified macOS build. Only the
match flags reach debug logs. Identity and attention rules stay unchanged.

These are opt-in per harness and never installed automatically. Generic
workspace integration routes report status and, only after explicit
Electron-main confirmation, install/reconcile or uninstall a supported
integration. A contract without an exact primary-source payload fixture remains
limited or unsupported rather than inferred.

An installed integration or declared harness capability does not by itself
make a signal authoritative or suppress Peon and terminal fallback. Hook
authority is scoped to one live session and begins only after the sidecar
accepts a session-correlated, event-validated report. Before that report,
Claude Code and GitHub Copilot sessions retain Peon and terminal fallback for
prompt inference until the sidecar accepts a recognized report from the
session's prompt-notification hook (`Notification` for Claude Code;
`notification` for GitHub Copilot). Before activation, all turn events are
attention no-ops: they do not write turn status, clear an existing wait, set
prompt-authority state, or block Peon from updating prompt fields. Only a
recognized prompt notification activates that channel's authority. Before
activation, recognized nonprompt notifications also do not write attention or
a readiness-only state. After activation, only the allowlisted turn and
prompt-clear events mapped for that harness may update or clear attention;
they do not activate authority. Unknown or malformed notifications do not
change state. Each Claude/Copilot report must include
the native ID carried by that event (`session_id` for Claude, `sessionId` for
Copilot), the OrkWorks session's valid report token, and the immutable
generation inherited from that session's launch environment. Before
the reporter sends an attention report, it must register that event's native
ID through `POST /sessions/:id/harness-session` with the same token and
generation, using `Authorization: Bearer <ORKWORKS_REPORT_TOKEN>` on both
requests, and send attention only after that registration succeeds. This
ordering applies to the first prompt notification as well as later reports;
registration failure or rejection stops the reporter from sending attention.
Explicit installation or reconciliation includes a synchronous Claude
`SessionEnd` hook scoped to clear for [comparison only](../docs/agents/harness-integration-contracts.md#claude-clear-comparison).
A matched pair cannot change identity, attention or resume eligibility.
The owned hook set also reports Claude `SessionStart` and Copilot
`sessionStart` solely to bind a replacement native ID after an explicit
recorded reset; those lifecycle events never write attention or activate
prompt authority by themselves. Their native-ID registration carries the
actual event name and `source` through `sessionStartEvent` and
`sessionStartSource`, and the sidecar accepts only the harness-specific event
and source pair that matches the recorded reset.
Identity registration alone does not activate prompt authority. The sidecar
accepts the identity binding only for the live session and its unrevoked
launch generation. The first successful registration binds the current
conversation epoch to one native ID. A different ID can rebind only for an
exact reset command declared in the persisted harness definition: Claude
`SessionStart(source=clear)` or Copilot `sessionStart(source=new)`. Before
dispatching that command to the PTY, OrkWorks opens a single-use reservation
for the current epoch. A matching lifecycle registration for a replacement ID
that arrives before the PTY write acknowledgement is held as a candidate,
along with any following reports for that ID; it does not change the binding,
epoch, prompt tuple, or attention yet. The lifecycle registration is not
reported as accepted until delivery resolves. On successful delivery
acknowledgement, the sidecar commits the reset, advances the epoch, retires
the old ID, and clears the prior prompt tuple. If a candidate is queued, it
binds the replacement ID and queued reports are checked afterward; otherwise
the committed reservation stays available for one matching lifecycle
registration, which then binds the replacement ID. Until that binding is
accepted, reports and exact-resume lookups using the old ID are rejected; the
sidecar does not fall back to the prior conversation. Failed or canceled delivery
closes the reservation, discards its candidate reports, and leaves the
existing binding, epoch, and tuple unchanged. Only one reset delivery may be
pending per session; a later exact reset supersedes an unmatched committed
reservation. Copilot's event timestamp must be later than reservation
creation, and successful delivery acknowledgement is still required. Claude's
payload has no documented timestamp, so receipt order cannot distinguish a
delayed report from an older clear received during a later reservation.
The launch generation remains unchanged. Copilot currently declares only bare `/clear` and `/new`;
optional prompt-bearing forms and `/reset` remain outside the accepted
label-reset scope in [ADR
0040](../docs/adr/0040-harness-declared-session-label-resets.md) and [issue
#326](https://github.com/Rambolarsen/orkworks/issues/326), even though [the Copilot CLI command reference](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference) lists them as
starting new conversations. They do not authorize rebind under this
proposal; expanding support requires a separate reviewed spec and
implementation scope.
The sidecar accepts attention only when the same token and
generation accompany an allowlisted harness/event/status and the event's native
ID matches the sidecar's current conversation-epoch binding. The sidecar issues
an immutable generation at launch only
when the integration is enabled and its owned prompt-notification hook is
available; otherwise the environment variable is absent and reports are
rejected. It passes the value as `ORKWORKS_PROMPT_HOOK_GENERATION`. Hook
reporters capture and forward that exact
value for both requests; they do not fetch a replacement generation while
submitting. Disable, uninstall, or detected drift revokes it. Re-enabling does
not update an already-running harness: that session remains on fallback until
it is relaunched under a new OrkWorks live session with a fresh generation.
Missing, invalid, stale,
unregistered, or mismatched values are rejected without changing authority or
attention. Codex and OpenCode
retain their accepted nonprompt-only fallback: before activation, Peon may
supply nonprompt status and descriptive metadata; conversational text cannot
establish prompt attention before or after hook activation. Hookless
tools retain their existing Peon and terminal fallback.

For Codex and OpenCode, an accepted direct signal owns that session's attention
fields (`observed_status`/`attention`, `needsUserInput`, `detectedQuestion`,
and `suggestedOptions`). For Claude Code and GitHub Copilot, an accepted
prompt-notification report activates authority over those fields. Metadata
source is record-wide, so the sidecar cannot identify provenance for each
prompt field separately; treat the four fields as one tuple. On activation or
demotion, clear the whole tuple when the record-wide source is not `user`, and
preserve the whole tuple when it is `user`. This intentionally clears any
non-user tuple, including a newer accepted direct report, because the record
does not retain per-field provenance. Source priority governs later writes; it
cannot preserve individual non-user fields during this group clear. Do not
selectively retain fields based on assumed per-field ownership.
Peon continues
summaries, phase, diagnostics, and workflow evidence but cannot create or
replace attention or prompt fields from conversational text after the
applicable authority activates. A prompt can be missed when a hook is absent,
disabled, delayed, or unable to report. After activation, a lost prompt-clear
event can leave stale attention until a later recognized turn event, accepted
terminal input, or session lifecycle transition. Explicit disable/uninstall, or
integration reconciliation that detects the owned prompt-notification hook is
missing or drifted, ends Claude/Copilot authority, clears the prompt tuple as a
unit under the record-wide source rule above, and returns future inference to
Peon/terminal fallback. Silence alone cannot prove hook loss. The UI must
preserve that uncertainty rather than treat an installed configuration as
proof that hooks are running. Before activation, Claude/Copilot turn-event
reports are attention no-ops: writing session-wide `agent` metadata would
temporarily prevent Peon from writing prompt fields under the current
record-wide source-priority rule. The sidecar's existing committed-terminal-
input transition continues to clear waits independently. Every Claude/Copilot
attention report carries the immutable, per-live-session generation issued by
the sidecar at launch when the integration is enabled and its owned
prompt-notification hook is available. Otherwise the environment variable is
absent and reports are rejected. The sidecar passes it as
`ORKWORKS_PROMPT_HOOK_GENERATION`; reporters inherit it and forward it
unchanged, capturing it at invocation start rather than fetching the current
generation at POST time. Disable, uninstall, or detected drift revokes that
generation before clearing the prompt tuple under the record-wide source rule
above, and reports from a revoked generation cannot restore authority.
Re-enabling does not change the
environment of an already-running harness; that session remains on
Peon/terminal fallback until it is relaunched under a new OrkWorks live session
with a fresh generation. Reports without a generation are rejected. This fences
lifecycle races without claiming to authenticate the sending process.

The proposed signal contract is harness-specific:

| Harness | Direct prompt signal | Turn and prompt-clear signals | Authority and tradeoff |
| --- | --- | --- | --- |
| Claude Code | `Notification` with `notification_type` `permission_prompt`, `elicitation_dialog`, or `elicitation_url_dialog` means an explicit prompt is awaiting the user. Do not treat `PermissionRequest` alone as proof that a user-facing prompt appeared; it runs before the permission flow and may end without a visible prompt. | After authority activates, `UserPromptSubmit` clears an earlier wait and reports `working`. Do not clear permission waits from generic successful `PostToolUse`: its `tool_use_id` cannot be matched to `PermissionRequest`, which has no such ID. `Stop` is not a completion signal: another configured Stop hook can block stopping, so it must not report `idle` or clear a wait ([Claude Stop contract](https://code.claude.com/docs/en/hooks#stop-decision-control)). `idle_prompt` may report `idle` after its documented delay but does not clear an elicitation. `elicitation_response` and `elicitation_complete` clear an unambiguous outstanding elicitation after activation; without a request ID they must not clear a permission wait or an ambiguous parallel elicitation. `PreToolUse` must not write attention or clear a prompt. Before authority activates, turn events do not write attention. | Only an accepted prompt `Notification` report for the captured native session activates authority; turn events before activation are attention no-ops. A different native ID can bind only for an exact declared reset. The sidecar reserves before PTY dispatch, holds an early lifecycle report, and binds only after successful delivery acknowledgement. Claude has no event timestamp, so a delayed report from an earlier clear may arrive during a later reservation. The launch generation is unchanged. The report does not prove root-process origin. Reconcile detected removal or drift of the owned notification hook by revoking its report generation, demoting, and clearing its fields. Permission notifications may be delayed about six seconds and have no timestamp or turn ID; a late event may reopen stale Needs You. `idle_prompt` arrives about 60 seconds after a response only if the user has not typed. |
| GitHub Copilot CLI | `notification` with `notification_type` `permission_prompt` or `elicitation_dialog` means an explicit user prompt. `agent_idle`, `agent_completed`, and shell-completion notifications describe background work, not a prompt for the owning OrkWorks session. | After authority activates, `userPromptSubmitted` clears prior waits and reports `working`. Do not clear permission waits from generic successful `postToolUse`, whose payload has no invocation ID to correlate with the prompt. `agentStop` can be blocked by another configured hook and force continuation, so it does not report `idle` or clear a wait. Elicitation clears on accepted input or session end. The documented contract has no matching notification for a rejected permission decision. Before authority activates, turn events do not write attention. | Only a recognized prompt `notification` report for the matching native session activates authority; turn events before activation are attention no-ops. A different native ID can bind only for an exact declared reset. The sidecar reserves before PTY dispatch, holds an early lifecycle report, and binds only after successful delivery acknowledgement; Copilot's timestamp must be later than reservation creation. Only bare `/clear` and `/new` are declared; prompt-bearing forms and `/reset` remain outside the accepted scope in ADR 0040 and issue #326. The launch generation is unchanged. The report does not prove root-process origin. `agent_idle` and `agent_completed` are background-subagent notifications; with `agentStop` non-final, the documented hooks provide no safe root-turn idle signal. After `userPromptSubmitted`, `working` may persist until another authorized status event or session end. Treat reliable root-idle reporting as a separate signal-design gap. Reconcile detected removal or drift of the owned notification hook by revoking its report generation, demoting, and clearing its fields. Order timestamped reports against accepted reports and committed terminal input; reject older or invalid/missing timestamps. |

**Accepted Codex approval design (#690; implementation and version-specific rollout gated).** The serial
ADR 0051 capture gate passed, and live OSC 7501 terminal status ([ADR 0093](../docs/adr/0093-codex-terminal-program-status.md)) now supersedes hook attention for emitting Codex runtimes, while legacy non-emitting runtimes retain the PermissionRequest automatic-review false-positive gap. The
[written native approval design](../docs/superpowers/specs/2026-10-03-codex-native-approval-status-design.md)
and [accepted ADR 0076](../docs/adr/0076-codex-owned-native-approval-observer.md)
add a two-second grace and runtime-owned passive native confirmation/resolution,
with isolated execution, native terminal approval control, and conservative
fallback. The documented signal, configuration, and platform gates remain
required before runtime rollout. This design does not weaken hook authority or
authorize OrkWorks to answer approvals.

The hook-capable integrations report `waiting_for_input` only for the explicit
prompt events above. Unknown events, malformed payloads, reports for another
native session, and reports that fail session or harness validation do not
change authority or attention. A future deterministic signal may extend a
harness's mapping only after its source contract, clear behavior, missing-hook
fallback, and false-positive/false-negative tradeoffs are reviewed. Summary and
diagnostic inference stays independent of attention authority.

For Claude/Copilot prompt reports, the session-bound report token and
unrevoked launch generation are required on both native-ID registration and
attention submission. They bind accepted reports to the live OrkWorks session
and fence disabled or stale integrations, but do not authenticate the sending
process: spawned children inherit the token, and a process with access to the
same session environment can submit matching values. This protocol does not
claim to prevent same-session process spoofing or prove that the harness itself
emitted an event. Validate the allowlisted harness/event/status and native-ID
binding as report consistency checks, not as cryptographic proof of event
origin.
Copilot events carry timestamps and must be rejected when older than a newer
accepted event or committed terminal input. Claude notifications have no
documented event timestamp or turn ID; process them in receipt order and retain
the documented stale-reopen risk rather than claiming reliable stale-event
rejection.

“Accepted terminal input” means input committed by the sidecar as work through
the existing Enter-terminated or deterministic single-key `CommittedWorking`
transition. Raw character typing and queued, unsent input do not clear a wait.
For Copilot timestamp ordering, only a committed-work transition advances the
input boundary that can reject an older report. Raw input frames must not
advance that boundary; keep a separate committed-input timestamp if the
existing input timestamp records every nonempty frame. Once Claude/Copilot
authority has recorded a permission prompt, its deterministic single-key
`CommittedWorking` response clears that permission wait. Preserve enough
runtime prompt-kind state to avoid clearing a free-form elicitation wait on raw
typing or a single key; elicitation clears on accepted submitted input, its
mapped clear event, or session end.

The detailed evidence, current implementation gaps, and validation bar are
recorded in the [other-harness attention review](../docs/superpowers/specs/2026-09-27-other-harness-prompt-attention-design.md).
Codex and OpenCode's existing session-scoped authority boundary is described in
the [OpenCode prompt attention design](../docs/superpowers/specs/2026-09-26-opencode-prompt-attention-design.md).

## Peon

The MVP should include Peon: a low-cost AI observer responsible for maintaining session metadata and improving observability.

Under [harness-driven attention](#harness-driven-session-attention), Peon
retains titles, summaries, explanatory context and workflow observations.
Legacy response fields remain readable for compatibility. Status, phase,
prompt, failure and capacity guesses must not drive live state or alerts,
refresh attention timestamps, suppress native events or affect eligibility
for actions. The lists below describe the existing observer before migration.

Peon may infer:

- status
- phase
- summary
- next action
- whether user input is needed
- detected question
- suggested options
- blocker description
- failed command or failed test summary
- capacity/cap hints
- confidence
- workflow-observation candidates (see "Workflow observations" below), independently of the current-situation fields above

Peon may update:

- `.orkworks/sessions/<session-id>.json`
- `.orkworks/events/<session-id>.ndjson`
- `.orkworks/capacity/<capacity-id>.json`
- `.orkworks/workflow-observations/<session-id>.ndjson`, through the shared recording module only (never by direct file write from the inference path)

Peon must not:

- type into terminals automatically
- approve commands
- decide merges
- delete files
- modify source code
- override user decisions
- treat inference as more authoritative than explicit agent/user metadata
- turn ordinary progress, terminal redraws, or speculative advice into a workflow observation
- write recommendations

The first MVP autonomy level for Peon is observer-only.

Suggested terminal input requires explicit user approval. See [Next Prompt](#next-prompt-proposed).

OpenCode form-wait recovery ([#2045](https://github.com/Rambolarsen/orkworks/issues/2045))
uses the existing reporter's native client when available: a recognized work,
turn-end or resolution event may clear cached forms only after a bounded,
exact-session context read positively matches a completed question tool by the
form’s native assistant-message and tool-call IDs. Unknown forms, unresolved permissions
and legacy questions, opening/foreign events, unsupported clients and failed or
malformed reads retain their waits. There is no background polling or terminal
inference; existing attention priority and event/status gates remain unchanged.

### Current-summary snapshot

The session contract carries `summary`, `summarySource`, `summaryConfidence`,
and `summaryObservedAt` as one current-summary snapshot. Dedicated summary
provenance establishes its source independently of record-wide metadata.
[ADR 0126](../docs/adr/0126-preserve-activity-history.md) records the accepted
compatibility design. Runtime consistency work is tracked in [#313](https://github.com/Rambolarsen/orkworks/issues/313).

- An accepted non-empty Peon summary or agent attention message (with a message) replaces all four fields together.
- An attention report without a message leaves all four fields unchanged. Exception: a validated OpenCode hook report returning to working or idle clears all four fields when the existing snapshot is an agent-sourced generic OpenCode prompt message, its observation is no newer than the previous accepted attention update, and both timestamps are valid. Newer descriptive snapshots, unknown provenance and user attention overrides remain protected. This bounded recovery is tracked in [#2029](https://github.com/Rambolarsen/orkworks/issues/2029).
- An accepted descriptive user instruction or declared label reset clears
  the previous snapshot under the owning input and runtime generation. Failed
  delivery, non-descriptive confirmations and hotkeys keep the snapshot. A
  newer summary and a user-owned title remain protected.
- The snapshot has no wall-clock expiry. Handoff eligibility requires nonblank
  text, an `agent` or `peon` source, finite confidence in 0–1 and a valid
  observation timestamp. Legacy text with incomplete or unrecognized
  provenance remains displayable. A complete ended-session summary can be
  eligible. A current summary does not supply workflow-friction evidence.
- Activity keeps reading append-ordered entries, including recommendation
  links, through `GET /sessions/:id/summary-log`. Existing producers continue
  writing the event log. Current-summary changes do not erase its history.

### Next Prompt (proposed)

When a user returns to a live coding session or a turn finishes while focused,
show at most one optional follow-up below the terminal. For example, after a
failed regression test, offer “Investigate the failing session refresh test and
rerun it.” Silence is preferable to a generic “continue”. This is ephemeral
session context. It creates no Taskmaster recommendation or attention event.

**Generation and ownership**

- Use the existing permitted Peon observation only. Focus reads cached state.
  No additional inference, terminal capture, provider, or background job.
  Respect existing sensitivity checks and revoke on disable or privacy changes.
- Allow an optional `promptSuggestion` with plain-language `prompt`, short
  `reason`, `kind` (continue, verify, review, debug or handover), and finite
  `confidence` from 0 to 1. Initially suppress below 0.8. Require a concrete
  unresolved step grounded in the observed work. Omit approvals, answers to
  pending questions, commands, secrets and speculative work.
- Accept a single visible line of at most 240 Unicode code points. Reject
  control characters, line separators and bidirectional formatting controls
  before display and again on acceptance. Drop invalid suggestions independently
  of other metadata. Keep drafts in memory and out of logs and session history.
- The runtime owns workspace generation, session, launch, turn, input generation
  and observation ordering. Bind the result to the snapshot taken before
  inference. Reject late results and clear on a newer observation with no valid
  candidate. Never infer freshness from legacy `nextAction` or summary timestamps.
  Older peers with missing evidence show nothing.

**Display and acceptance**

- Require the selected, focused, connected live terminal and positive native
  evidence of turn completion. Peon confidence and quiet output cannot establish
  readiness. Suppress during startup, work, waits, approvals, capacity blocks,
  sensitive input, replay, disconnect or uncertain state.
- Hide on blur. Invalidate on typing, paste, composition, new work or loss of
  authority. Dismissal survives refocus and repeated polls for the same turn.
  A session switch must never transfer a draft or a pending acceptance.
- Offer keyboard-accessible Edit and Dismiss controls. Edit opens a local draft.
  Escape closes the focused editor. Leave terminal Tab, Escape, Enter and native
  shortcuts alone. Avoid terminal resize or focus theft when suggestions change.
- Only an explicit Insert action may place the reviewed text in a verified empty
  harness editor. Recheck identity, freshness and readiness at delivery. Require
  a harness capability that guarantees editable insertion without submission.
  Where unavailable, offer explicit Copy only. Never simulate Enter, append a
  newline, answer a modal or send text through an unverified PTY.

**Acceptance scenarios**

1. Complete a turn in the background and refocus twice. Show one current
   suggestion with zero additional inference requests. Dismiss and refocus
   again. The suggestion stays hidden.
2. Deliver observation B before A, including B with no suggestion. A cannot
   replace B. Repeat after typing, restart and workspace switch with reused IDs.
3. Change to an approval wait between editing and insertion. Deliver zero
   terminal bytes. Repeat with malformed text, existing input and lost focus.
4. On a supported editor, explicit insertion leaves the text editable and
   unsent. On an unsupported one, copying leaves the terminal untouched.

## Workflow observations

Peon and coding agents also produce a second, independent output: `WorkflowObservation` records answering "what made this work harder than necessary?" — deliberately separate from the current-summary snapshot above, which answers "what is happening now?" Taskmaster never parses activity-summary prose to manufacture workflow evidence, and Peon never writes recommendations. See [ADR 0042](../docs/adr/0042-workflow-observations-replace-summary-checkpoints.md) and `specs/taskmaster.md` for how Taskmaster correlates these records into improvement recommendations.

### Record shape

```text
WorkflowObservation
  id                  stable occurrence identity
  sequence            durable monotonic workspace append order
  sessionId           originating OrkWorks session
  observedAt          accepted timestamp
  kind                repetition | obstacle | missing_context | assumption |
                      correction | workaround | verification_gap
  description         concise statement of the friction (max 500 Unicode scalar values)
  evidence            concrete action, missing fact, correction, or outcome (max 2,000 Unicode scalar values)
  reportedImpact      low | medium | high
  source              agent | peon
  confidence          confidence that the observation is accurate
  fingerprint         versioned, server-derived correlation key
  idempotencyKeyHash  server-derived durable retry identity; not API-exposed
```

`source: agent` carries a fixed confidence of `0.9`, assigned by the authenticated reporting adapter; the caller cannot set it. `source: peon` carries Peon's own required per-candidate confidence. An observation is immutable while retained; bounded storage and explicit session deletion may remove it. Higher confidence makes evidence more useful; it does not make the claim unquestionably true, and every resulting recommendation remains dismissible.

### Recording module

One workflow-evidence module owns validation, normalization, fingerprinting, deduplication, persistence, retention, and retrieval, reachable only through:

```text
record_observation(session_id, origin, idempotency_key, candidate)
  -> accepted observation, duplicate identity, or rejection
workspace_observations(workspace_id) -> observations in append order
delete_session_observations(session_id) -> deletion outcome
```

Two adapters cross this seam: the explicit agent-report HTTP adapter and the Peon inference adapter. Neither adapter implements storage, fingerprinting, or deduplication rules directly, and Taskmaster reads through the module rather than opening metadata files directly.

Peon candidates must have a nonempty edge-trimmed evidence string appearing
contiguously in both the exact captured, wrap-reassembled text joined with
newlines and that text after the existing regular ANSI parser. This excludes
recognized hidden ESC payloads without broadening the raw match. Persist the
original validated evidence; do not normalize the candidate or alter terminal
replay, situation/label/capacity inference or explicit agent-report validation.
The [accepted first #1077 policy slice](../docs/superpowers/specs/2026-11-23-workflow-evidence-policy-design.md)
records parser limits and preservation of existing observation history.
The [owner-approved one-shot evaluation capture](../docs/superpowers/specs/2026-12-04-peon-one-shot-evaluation-capture-design.md)
(ADR 0131) permits a bounded opt-in local diagnostic only; actual capture
activation remains gated by privacy and platform qualification. #2174 dispatch
integration is delivered; source binds the optional admitted output-prompt
digest/parsed-candidate proof to the armed ordinary runtime attempt and exact
grant, with volatile expiry and runtime/workspace/shutdown revocation. The
narrow desktop-token-only capture control derives arm scope and attempt fence
server-side and revalidates the original scope/grant before status, preview or
atomic consume; local grant mutations and bounded currentness maintenance revoke
stale slots. The desktop-main controller now has native confirmation,
selected-session and window/workspace fences, bounded status/preview and
discard control, behind a closed production qualification gate. Renderer
preload and selected debug inspector now provide gated, explicit inert
preview with invalidation/status-timeout clearing. Private file export and
privacy/platform qualification remain pending. The approved inert reservation/exact-ID arm
and sequenced eight-second owner lease bound uncertain transport cancellation
without extending the absolute capture deadline. No activated user feature
exists. It changes no ordinary retention or provider grant.

### Explicit agent reporting

```text
POST /sessions/:id/workflow-observations
```

Every live session receives an independent 256-bit random reporting capability in `ORKWORKS_REPORT_TOKEN` (not persisted, replaced on resume), alongside the existing `ORKWORKS_SESSION_ID` and `ORKWORKS_PORT`. The route requires `Authorization: Bearer <ORKWORKS_REPORT_TOKEN>` and an `Idempotency-Key` header (1–128 visible ASCII characters), rejects missing/malformed/wrong capabilities without recording an observation, accepts only `kind`, `description`, `evidence`, and `reportedImpact` in the request body (workspace identity, source, confidence, fingerprint, and recommendation fields are all server-derived), limits the complete body to 8 KiB, and enforces at most 30 reports per session in a rolling 60-second window (`429` beyond that). The route reports evidence only; it cannot create or mutate a Taskmaster recommendation directly.

The same per-session capability authenticates the agent completion handoff:

```text
POST /taskmaster/recommendations/:id/complete
```

The sidecar derives the caller's live session from `ORKWORKS_REPORT_TOKEN`,
requires the recommendation's `targetSessionId` to match that session, accepts
only an optional bounded completion summary, and transitions an accepted
`improve_workflow` recommendation to `completed`. It rejects caller-supplied
session IDs, target sessions, recommendation content, and lifecycle states.
Missing or failed completion reports leave the recommendation accepted rather
than inferring completion from terminal output.

### Storage and limits

```text
~/.orkworks/workspaces/<hash>/workflow-observations/<session-id>.ndjson
~/.orkworks/workspaces/<hash>/workflow-observations/sequence
```

Segments are session-scoped for exact deletion but aggregated workspace-wide for correlation. Each session segment is bounded to the newest 1,000 observations and 2 MiB (including reserved compact idempotency tombstones); workspace reconstruction for Taskmaster reads at most the newest 10,000 observations across all segments, ordered by `sequence`. `DELETE /sessions/:id/forget` and automatic retention delete a session's observation segment and every recommendation derived from it, in the same cleanup path as session metadata and events.

## Updated MVP Scope

The first useful MVP should include:

### Must Have

#### Electron Desktop Shell

- Electron app shell
- On Windows, one integrated 38px header replaces the separate native title bar:
  the OrkWorks icon and product name appear at the left, with native
  minimize/maximize/close controls at the right. Preserve dragging, resizing,
  and keyboard menu access (Alt reveals the auto-hidden application menu).
  macOS and Linux retain their existing window chrome.
- Workspace name and switching appear above session history in the sidebar;
  Settings and connection status appear below it. Collapsing the sidebar at
  medium and wide widths leaves an icon-only rail with named navigation and
  Settings buttons; expanding restores the saved width. At compact widths the
  rail is omitted and Sessions remains a temporary page. When the sidebar is hidden,
  the central header's labeled Workspace menu exposes these controls. Keep
  active-workspace history warnings visible in the app header, and connection
  progress and recovery diagnostics visible in the no-workspace picker. This
  placement follows the approved #838 shell refinement.
- React + TypeScript UI
- fixed, resizable shell with a compact Sessions sidebar, one central context,
  and an optional contextual inspector
- **Jump to session** opens a transient, keyboard-first picker from a labeled
  action in the Sessions header, View > Jump to Session, or its saved
  shortcut. It searches across **all loaded sessions in the current workspace**
  (active, closed, and archived), regardless of the Sessions sidebar's active
  `State` filter; it still makes no new session or workspace query. With an
  empty query, show recently selected sessions first using in-memory selection
  order per workspace, pruned to the loaded workspace list, then the existing
  grouping/sort order. Filtering matches session title, branch, worktree name,
  coding tool display name, and current attention or dirty-worktree status from
  available loaded list data. Each result shows its coding tool, current
  attention status, and an explicit lifecycle badge (`Closed`, `Archived`) when
  non-active so the user sees session state before selecting. Missing branch,
  worktree, coding tool, or status fields contribute no invented search text
  (owner-approved amendment, 2026-12-17, [#3587](https://github.com/Rambolarsen/orkworks/issues/3587)).
- Opening the picker, typing, and moving its highlight never select or
  acknowledge a session or change attention. Arrow keys move the highlight;
  Enter or a result click invokes the existing exact-session selection path.
  Recheck that the ID still belongs to the loaded current-workspace list before
  selection. A stopped or archived session opens its existing Terminal/history
  without resuming. Escape closes the picker and restores the invoker's focus
  when available. A workspace switch closes it without selection. The picker
  does not become a persisted central destination or a second terminal.
- **Triage and view customizable shortcuts** (owner-approved amendment,
  2026-12-17, [#3587](https://github.com/Rambolarsen/orkworks/issues/3587)): in
  addition to the existing shell shortcuts, Settings → Keyboard Shortcuts
  exposes five optional, user-customizable commands—validated against
  duplicates, reserved OS/Electron chords, and native terminal chords while
  retaining existing saved chords:
  - **Review** — open/focus Review for the selected session when an artifact is available.
  - **Changes** — open/focus Changes for the selected session.
  - **Actions** — open/focus (or close on repeat) the workspace `Actions` inspector/page.
  - **Next action** — trigger the existing two-step `Show next action` inspection (revealing/focusing the next obligation in Workflow or `Actions` without selecting a terminal or approving a result).
  - **Jump to next attention session** — a separate, explicitly session-switching shortcut (distinct from two-step `Show next action` and never auto-triggered) that selects and focuses the next live session in canonical attention order (`needs_you`, `blocked`, `failed`) with wrap-around, acknowledging only that explicitly selected session, and showing a brief status notice when no live session needs attention.
- **Workspace Recommendations accessibility** (owner-approved amendment,
  2026-12-17, [#3587](https://github.com/Rambolarsen/orkworks/issues/3587)):
  because `Recommendations` is workspace-scoped, its sidebar navigation entry
  and keyboard shortcut remain reachable whenever a workspace is open—even when
  no session is selected or a generic shell session is selected—without
  selecting or starting a session.
- New session uses a transient composer in the main content pane with a large
  prompt and inline coding tool/model choices in a friendly introduction above it.
  Ordinary user-started sessions also offer optional Reasoning effort for verified
  coding tool/model combinations. Initially this is Codex, using supported values
  from its live model catalog and its native `model_reasoning_effort` CLI override.
  Tool default omits the override. Explicit effort requires a selected catalog
  model; the backend rejects unsupported tools/models/values before launch.
  Changing coding tool or model clears effort. This choice affects only the new
  interactive session, independently of background analysis and resume settings.
  Image attachments share the prompt surface. Empty workspaces show this
  composer. Cancel returns to previous content; Start opens the created terminal
  only after successful creation. Existing sessions continue running. Creation
  drafts are workspace-scoped presentation state and never restored as actions.
  Explicitly attempted ordinary text-only drafts may be retained in renderer memory
  on a workspace transition and recovered only for their original workspace under
  the [interrupted creation draft recovery contract](../docs/superpowers/specs/2026-12-02-session-creation-draft-recovery-design.md).
  A fresh Start remains explicit; uncertain outcomes require acknowledgment.
- central context shows Terminal, the reusable Review surface, transient Recommendations or Skills, or Workflow when
  a validated and separately gated orchestration projection is available
- In the standalone [synthetic workflow preview](../docs/superpowers/plans/2026-10-26-hierarchy-ui-preview.md),
  show read-only subagent activity beneath the parent that supplied the
  observations. A matched stop means the preview saw a start and a stop
  for the same child. It establishes neither task success nor parent readiness.
  Repeated or unmatched observations cannot create extra children or prove
  completion. Hide activity on tasks without evidence. Changing the selection
  must never move reports to another task. Omit native identifiers, prompts,
  results and controls.
  [#4115](https://github.com/Rambolarsen/orkworks/issues/4115) covers this
  fixture only. Live display requires a reviewed parent-bound projection
  and qualification under [ADR 0164](../docs/adr/0164-claude-foreground-readiness.md).
- no user-arranged panels, drag-and-drop docking, movable floating panels, or
  tab-based navigation; users resize fixed regions and navigate through explicit
  controls. The fixed right inspector overlays the central view by default with
  a subtly translucent background and fully opaque text/controls. Pinning makes
  it opaque and reserves layout width; unpinning restores the overlay. Persist
  the pin preference across restarts (default unpinned), preserving legacy
  layout records. Retain the temporary inspector page below 1180 CSS px. Escape
  within the inspector/page closes it and restores its invoker in either mode;
  Escape outside it does not dismiss it, and nested dialogs own their Escape.
  Clicking outside an unpinned Details or Actions overlay hides it and
  preserves the clicked surface's action and focus. Pinned inspectors and responsive
  temporary pages remain open; each content toggle and the resize handle retain
  their existing behavior.
- The fixed right inspector can show a read-only Document mode for an
  explicitly selected, validated plan/spec Markdown artifact. It shares the
  panel with Details and the separately scoped local app preview, retaining
  the existing overlay/pin, resize, and temporary-page behavior. At wide
  widths, the selected terminal stays central beside or beneath the panel;
  below 1180 CSS px the temporary Document page visually hides the still
  attached terminal until Back. Document targets and reading positions are
  transient. Central Review retains its selected-session review action and
  explicit independent-review handoff. See the approved
  [side preview design](../docs/superpowers/specs/2026-11-30-markdown-side-preview-design.md).
- details follow the visible subject; Actions is available through
  the optional inspector or a labeled compact page. Recommendations replaces
  central content at every width, preserving the responsive Sessions sidebar.
  Back, its toggle, or Escape within the page returns to the previous view and
  restores its invoker; selecting a session opens its Terminal. Recommendations
  is transient and is not restored after restart; see ADR 0084.
- Details starts with a compact Plan, Changes, and Activity menu, without a
  repeated session title/status summary. Plan and Changes open their existing
  central views; Activity opens checkpoint history inside the inspector with
  a Back control. Session info starts collapsed and retains session metadata,
  title editing, source/confidence, Git details and diagnostics. Resume and
  actionable recovery warnings remain directly available. Changing the visible
  subject resets the activity subpage and disclosure.
- Users may enter a new task directly in the existing live session's terminal.
  Conversation context management belongs to the coding tool. Session titles
  remain independently editable in Details; no separate task-boundary control,
  automated prompt submission or context-renewal handoff is introduced.
- The Terminal header for a live session shown as Idle offers **Copy
  continuation prompt**. The explicit click copies the fixed text “Keep going
  with the current task.” to the clipboard and reports success or failure.
  A successful copy focuses the same terminal if its session and workspace
  are still selected. The user chooses where to paste it and when to submit.
  The action uses the displayed attention state for visibility and sends no
  terminal input.
- The [proposed one-click Keep going action](../docs/superpowers/specs/2026-11-27-session-task-actions-design.md#atomic-admission-for-keep-going)
  requires a reviewed and qualified native operation that can start one turn
  in the exact selected conversation only while it is idle and ready. Rejection
  leaves the editor and queue unchanged. This proposal grants no submission
  authority and adds no available action.
- An ended session with an available resume option exposes a split Resume
  button in the selected-session header and Details. The main action resumes
  the preferred available strategy; its arrow exposes all existing options and
  unavailable reasons. Enter from the Sessions list invokes the main action for
  its selected ended session when that row is visible and Resume is available.
  Otherwise Enter opens the selected session's Terminal or history. Exact resume
  starts directly. Folder/repository fallback
  actions first show a modal warning that another conversation may open, with
  Cancel focused by default and explicit confirmation naming the chosen scope.
  Selecting a session or switching workspaces discards an open menu/warning.
  Carry the selected strategy to the sidecar, revalidate it against current
  harness/session availability, and reject unavailable choices without falling
  back to another strategy. Existing bodyless resume requests keep the backend
  default for compatibility; current desktop controls send an explicit strategy.
  Only exact resume retains the previous native-conversation binding. A confirmed
  fallback captures the conversation actually opened using fresh-run reporting;
  an unobserved identity remains unknown. Preserve existing pre-spawn rollback,
  including prior native-ID provenance, and Codex exact-only identity rules.
- **Help → Learn More** opens the public OrkWorks homepage
  (`https://rambolarsen.github.io/orkworks/`) in the default browser.
- The selected-session top bar offers an **Open in…** dropdown for the
  corresponding native application, initially Codex → ChatGPT and Claude Code
  → Claude Desktop. Open only the captured exact native session; never choose
  the latest conversation or create a replacement. Hide the control without a
  selected session or in the new-session composer. Explain missing identity,
  unsupported tools/platforms, unavailable applications and launch failures.
  Claude Desktop handoff requires a dead local session; never close a running
  session automatically. This is an explicit user action only, never navigation
  restoration. Electron resolves current session identity and tool configuration
  from its own workspace-bound sidecar before opening. Keep general terminal
  links restricted to HTTP(S); native opening uses a dedicated bounded bridge.
  The same menu also offers **Visual Studio Code** with an application icon when
  its `vscode` desktop URL handler is registered. This action opens the selected
  session's reported task-worktree root, falling back to its working directory
  only when no task-worktree binding exists. Label it as opening the project
  folder; it does not transfer a conversation. It works independently of coding
  tool, native session identity and lifecycle. Electron resolves and checks the
  current directory, detects installation and revalidates the session directory
  before dispatch through a fixed `vscode://file/` URL. Missing/invalid directories
  disable the entry with an explanation; missing installations hide it. The menu
  uses a neutral **Open in…** trigger and application icons for its destinations.
  This owner-requested extension is tracked in #1601.
  See [native application opening](../docs/agents/harness-integration-contracts.md#native-application-opening)
  and [#1015](https://github.com/Rambolarsen/orkworks/issues/1015).
- Electron launches Rust backend sidecar
- frontend communicates with backend over authenticated localhost HTTP/WebSocket ([ADR 0117](../docs/adr/0117-authenticated-sidecar-listener.md): listener-wide renderer, desktop, or session credential and allowed-origin checks on every route except `GET /health`)
- secure preload bridge
- `nodeIntegration: false`
- `contextIsolation: true`

#### App Settings and Hotkeys

- persist app-level settings in Electron user data
- use a versioned app settings object that can grow over time
- expose an in-app settings entry point in the desktop UI
- provide a settings modal covering **Coding tools**, **Model providers**, **Recommendations**, **Hotkeys**, **Session retention**, **Notifications** (opt-in desktop background alerts when a session needs you), **Updates** (user-controlled signed release checks and downloads), and **Debug**
- in the **Hotkeys** section, support these shortcuts:
  - new session
  - Sessions switcher shortcut
  - Jump to session picker
  - current-subject Details shortcut
  - selected Terminal/history shortcut
  - Recommendations main-view shortcut
  - reset layout shortcut
- Jump to session defaults to `CmdOrCtrl+P` on a new installation and appears
  in the Electron menu. On upgrade, preserve every saved shortcut. If an older
  saved shortcut already uses that chord, leave Jump to session unassigned
  until the user chooses a nonduplicate chord; its labeled Sessions action and
  menu item remain available. The existing Sessions switcher command and saved
  binding retain their reveal/focus behavior.
- default hotkeys must match the shipped accelerators
- build Electron menu accelerators from saved settings rather than hard-coded constants
- support edit, per-hotkey reset, restore defaults, cancel, and save
- validate invalid, duplicate, and required hotkey values before persisting changes
- prevent existing accelerators from firing while a replacement hotkey chord is being captured
- preserve the current Sessions panel shortcut behavior when that shortcut is customized
- saved hotkeys must survive app restart

#### Rust Backend

- Rust sidecar process
- authenticated Axum HTTP/WebSocket API ([ADR 0117](../docs/adr/0117-authenticated-sidecar-listener.md))
- dynamic localhost port
- health endpoint
- session registry
- PTY process manager using `portable-pty`
- terminal output streaming
- terminal input forwarding
- terminal resize support
- kill, archive, restore, favorite, and permanent delete session support ([ADR 0088](../docs/adr/0088-session-archive-state.md), [ADR 0124](../docs/adr/0124-staged-session-retention-and-favorites.md))

#### Terminal Sessions

- start terminal sessions through backend
- support multiple running sessions
- switch between sessions without killing processes
- preserve recent scrollback per session
- show active session metadata:
  - task
  - harness
  - model
  - workspace
  - working directory
  - status
  - phase
  - last activity

#### Session Lifetime

- PTY/process lifetime is owned by the sidecar session runtime, not by the renderer's terminal WebSocket (ADR 0022)
- a renderer reload, crash, or a switched-away/disposed terminal detaches the WebSocket but does not kill the child process
- detached session runtimes keep draining PTY output, persisting terminal history, and feeding Peon/metadata inference while `orkworksd` stays alive
- one interactive terminal attachment per session; reattaching replays bounded recent history (ADR 0024) from the current cursor
- a lagging live attachment catches up from the retained replay window. When output has already left the window, the terminal shows a notice and resets its live screen and scrollback before replaying the available output. Saved history remains available through historical replay ([ADR 0121](../docs/adr/0121-live-terminal-output-recovery.md))
- explicit kill (or the process exiting on its own) is what ends a session — not losing the WebSocket
- app-restart PTY persistence is out of scope for the initial implementation: after a sidecar restart, sessions reconcile through existing metadata/lifecycle rules rather than being treated as live detached PTYs

Admitted launch and resume failures preserve one optional, bounded
`startupFailure` code/operation/time record. The desktop shows fixed safe text
in the selected Terminal surface and the admitted resume failure returns it in
HTTP 500 JSON. New creation still returns `creating` asynchronously. Admission,
generation, cancellation and finalization guards own the record; it does not
carry executable output or grant native/runtime authority. See the
[approved startup diagnostics contract](../docs/superpowers/specs/2026-11-07-startup-diagnostics-design.md).

From a visible startup failure notice in the selected Terminal surface, the user
can open an inline, editable bug-report draft before copying it locally. The
generated draft uses a strict field allowlist — desktop build version and
packaging mode, platform (OS, CPU architecture, and OS release token), built-in
coding-tool name (or `Custom coding tool` for user-defined tools), parsed
numeric coding-tool version when known from bounded sidecar probing, and the
validated `startupFailure` category, operation, timestamp, and fixed catalog
summary — followed by editable sections for reproduction steps and expected
behavior. Workspace or executable paths, prompt text, session titles or IDs,
raw CLI output, OS error text, and credential-like strings are excluded by
construction. When version or environment metadata is unavailable (including a
packaged build missing version metadata or an unreachable sidecar), unavailable
fields are marked explicitly as `Unavailable` while keeping local preview,
editing, and clipboard copy available ([#1901](https://github.com/Rambolarsen/orkworks/issues/1901)).

Session organization has three states: Active, Closed and Archived, plus an
orthogonal **Favorite** flag (`favorited`, default `false`). Active Archive and
Delete close first; Delete confirmation precedes Close and explicitly calls out
Favorited sessions. Only completed Closed or Archived sessions may be
permanently deleted. Restore returns Archived to Closed without resuming and
grants a fresh auto-archive window via `restoredAt`. Staged session retention
replaces legacy `maxSessions` / `maxAgeDays` caps with Settings-controlled,
fail-closed defaults (`autoArchiveAfterDays = 7`,
`autoArchiveActiveSessions = true`, `deleteArchivedAfterDays = 30`): `orkworksd`
skips automatic retention until Electron pushes authoritative settings, warns
idle Active sessions with a sleep-safe grace window before Close-first archival,
and deletes non-favorited Archived sessions after `archivedAt` exceeds the
configured threshold. Favorited sessions (including pre-existing v1 archived
records auto-promoted on read), non-removed managed worktrees, and unreadable
organization records are protected from automatic cleanup. State filters
(including cross-state **Favorites**) and exact-row menus preserve selection
and history. See [ADR 0088](../docs/adr/0088-session-archive-state.md),
[ADR 0124](../docs/adr/0124-staged-session-retention-and-favorites.md),
[the archive design](../docs/superpowers/specs/2026-10-18-session-archive.md),
[the staged retention design](../docs/superpowers/specs/2026-11-28-auto-archive-favorites-retention-design.md),
and [#2279](https://github.com/Rambolarsen/orkworks/issues/2279).

#### Session Metadata Protocol

Accepted follow-up: [ordinary session storage and history](session-storage.md)
replaces legacy session-file authority after qualified producer migration and
recoverable format-2 cutover. The owner approved its concrete contract on
2026-11-01; implementation and rollout remain pending.


- create `.orkworks/` structure under `~/.orkworks/workspaces/<path-hash>/` when enabled:
  - `sessions/`
  - `events/`
  - `capacity/`
  - `skills/`
  - `workflow-observations/`
- read/write `sessions/<session-id>.json` for legacy sessions that do not
  advertise the mediated metadata protocol; native-clear-eligible sessions
  use the versioned sidecar metadata API for writes
- in a JSON workspace, watch session JSON files for changes, and trust explicit
  agent-written session JSON only for legacy/non-native-clear sessions; versioned
  sidecar writes are authoritative for eligible sessions. A SQLite workspace
  ignores session JSON files
- infer state when a report is missing or stale
- append basic event logs to `events/<session-id>.ndjson`
- record bounded, sequenced workflow observations to `workflow-observations/<session-id>.ndjson` through the shared recording module (see "Workflow observations" above)

The owner-approved, feature-gated Codex native approval design keeps one
canonical session record and routes active metadata writes through a versioned
sidecar operation. Direct JSON reads remain available; direct JSON writes are
unsupported for native-enabled sessions. The launch adapter advertises the
protocol after the source-controlled integration has migrated its agent
instructions and reporter helpers, and the launch passes the native
configuration and exact version/platform/protocol compatibility gates. The
marker makes the agent API-only and does not itself enable native clearing.
After launch, the agent must complete the authenticated metadata GET and
validation-only PATCH handshake from its actual execution context before any
metadata mutation. Until the implementation and producer migration are
complete, the handshake succeeds, and the independent #690/#763 verification
gates pass, native clearing remains disabled. Sessions without the protocol
marker retain direct JSON behavior; a session with the marker remains API-only
while the handshake is pending or fails, and agent metadata writes fail closed
instead of falling back to direct JSON. The
specification approval does not authorize runtime changes under #761; see the
[sidecar-mediated metadata design](../docs/superpowers/specs/2026-10-08-codex-native-attention-layer-design.md)
and [ADR 0076](../docs/adr/0076-codex-owned-native-approval-observer.md).
Implementation is tracked by [#788](https://github.com/Rambolarsen/orkworks/issues/788)
and dependent [#789](https://github.com/Rambolarsen/orkworks/issues/789).

#### Git Context Detection

- detect whether session directory is inside a Git repo
- detect repo root
- detect branch name
- detect dirty/clean state
- detect changed file count
- detect whether directory is a worktree where practical
- show Git context in the UI
- include Git context in session metadata
- warn when multiple active sessions share the same dirty working directory
- recommend worktree isolation for suitable parallel coding tasks

#### Peon

- collect recent terminal output per session
- call cheap model with compact context
- require strict JSON response
- validate model response against schema
- update session JSON with inferred metadata
- append Peon notes to event log
- may emit workflow-observation candidates (kind, description, evidence, reportedImpact, own confidence) alongside or independently of session-situation inference
- show confidence/source in UI
- never send terminal input automatically

#### Actions overview

The Actions overview, available from the optional inspector or a compact page,
should answer:

> What do I need to look at right now?

Groups:

- Needs You
- Blocked
- Failed
- Done
- Stale
- Working
- Idle
- Start Next Task

Sessions should be prioritized:

1. `waiting_for_input`
2. `blocked`
3. `failed`
4. `done`
5. `stale`
6. `working`
7. `idle`

#### Harness Configuration

- declarative built-ins plus sparse user overrides and complete custom definitions
- generic terminal adapter (`Shell`)
- ability to start configured commands such as:
  - Claude Code
  - OpenCode
  - Codex
  - GitHub Copilot CLI
  - Antigravity CLI
  - Shell
- harness/model labels in UI
- initial prompt/instruction injection or display
- small compiled bindings only for verified tool-specific protocols


##### Experimental offline Freehand starter kit

Apple Silicon users can opt into a source-built Freehand fixture from a
disposable OrkWorks profile. The starter kit uses the existing custom
command template and includes a reproducible image recipe, a launcher, an
example configuration and setup and removal instructions. It exercises
Freehand against a synthetic Git repo and a loopback provider fixture.

The launcher requires a locally built, pinned Linux arm64 image and a
rootless Podman connection. It uses an explicit environment, an unprivileged
guest user, a read-only root filesystem and a temporary writable directory.
The guest has loopback networking and receives no host mounts or account
credentials. Image builds are separate from session launch. Closing the
session must stop the guest within a bounded interval.

The custom definition supports launch and terminal label resets. Resume,
native observation, capacity and model-provider features remain outside
this kit. Real workspaces and live inference require separate scope approval.
A clean setup must reproduce the exact fixture edit and verify guest exit
after OrkWorks Close. [Freehand scope and evidence](https://github.com/Rambolarsen/orkworks/issues/3216#issuecomment-7668925995)

An opt-in preview path creates a disposable checkout of the same fixture.
The operator opens that checkout and starts the pinned coding tool from it.
After the guest's fixed test passes, the operator explicitly requests a
preview through the kit. The launcher ties the export to that guest and
checks the exact baseline, file, and replacement before publishing the
single unstaged edit in the prepared checkout. A failed or interrupted
export leaves the checkout as it was before the request. The existing
read-only Changes view displays the patch. Close removes the same guest.
Verify the flow from a clean desktop setup with zero OpenAI requests.
The preview is limited to the bundled fixture and its fixed check.
[Approved preview scope](https://github.com/Rambolarsen/orkworks/issues/3216#issuecomment-7750889499)

#### Usage-limit awareness

Retain existing session usage-limit detection, reset hints, and provider
availability behavior used by session observation and Peons. Existing capacity
states (`healthy`, `degraded`, `capped`, `unknown`, `disabled`), cost tiers
(`local`, `low`, `medium`, `high`, `premium`), and source/confidence contracts
remain unchanged. Correctness and provenance fixes belong on those existing
surfaces.

Except for an explicitly session-scoped detection, when one session of a
harness detects a usage limit, sibling live sessions of that harness display
the projected harness-wide Capped state for as long as the detecting session
holds it. That display is provenance-marked as inherited from another session
(projection-only `usageLimitInherited` field) and never
latches the sibling's own usage-limit state: a sibling that never detected a
limit carries no sticky latch and clears with the detecting session. A reset
hint borrowed from a sibling is display-only and is not retained by the
sibling ([#1083](https://github.com/Rambolarsen/orkworks/issues/1083)).

Antigravity CLI's “⚠ Individual quota reached. Please upgrade your subscription
to increase your limits.” status row, optionally followed by its relative
reset duration, marks only the detecting live session Capped. The row does
not identify a shared quota bucket. Reject prose, quoted examples and prompt
echoes. Use the existing session-only latch and recheck rules. While this
own cap is displayed, use its valid detection time for session recency so
redraws and repeated idle observations do not move the row. Terminal focus
reports and unsubmitted draft keystrokes or bracketed pastes do not count as
user input for quota rechecks; only submitted lines (outside-paste
Enter/Return) arm the input recheck ([#4395](https://github.com/Rambolarsen/orkworks/issues/4395)).
For a session-only cap, a fresh Working frame accepted from the live Antigravity
terminal profile also arms (or advances, past any pre-work TUI repaint) a
recheck ([#3719](https://github.com/Rambolarsen/orkworks/issues/3719),
[#4395](https://github.com/Rambolarsen/orkworks/issues/4395)).
An authenticated Antigravity `PreInvocation` observed strictly after the
session's quota detection (or when no detection timestamp was recorded) also
arms or advances the recheck, even when the terminal already owns attention and
stays Working ([#3831](https://github.com/Rambolarsen/orkworks/issues/3831),
[#4395](https://github.com/Rambolarsen/orkworks/issues/4395)).
The hook leaves native attention unchanged. Scan from the frame or hook
onward. A repeated quota row keeps the cap, while clean
output clears it. While the native Antigravity profile reports Working,
a completed tool/command row in the CLI's native styled completion format
(green-dot styled completed tool verbs or in-place cursor-rewritten styled
`Ran`, terminated by a newline) supersedes earlier individual quota rows in
both terminal scans, including within a single redraw. A subsequent quota
warning still wins. This rule applies only to the built-in individual quota
pattern. It changes no attention authority and does not verify provider
availability ([#3982](https://github.com/Rambolarsen/orkworks/issues/3982),
[#4395](https://github.com/Rambolarsen/orkworks/issues/4395)).
Idle redraws and Peon summaries do not arm this check. Preserve raw
output telemetry and normal recency when the latch clears or lacks a time
([#3685](https://github.com/Rambolarsen/orkworks/issues/3685)).

An OpenCode free-message exhaustion banner is a narrower signal than a
harness-wide limit. The cap sentence “You've used today's free messages.”
marks the **detecting live session** Capped when recognized as an actual
terminal status row. The optional following “They reset at 21:00.” sentence
does not identify the quota account, provider, model, or other sessions that
share the allowance. The new built-in match must reject quoted examples and
prose echoes; a generic `reset at` phrase or HTTP 429 alone is not a match.
An absent or malformed reset hint does not turn a genuine cap row into a
healthy signal.
The time is an observed display hint only: do not assign a timezone, schedule
an automatic retry or quota probe, clear the latch, or claim restored
availability at 21:00.

This free-message detection has session scope for its entire latch lifetime.
It uses the existing own-session latch, aged Capped display, and accepted
input/recheck and lifecycle clearing rules, but does not set sibling
`usageLimitInherited`, borrow its reset hint, or contribute to the
harness-wide provider-cap projection. A paid, custom-provider, or otherwise
unidentified OpenCode session remains unaffected unless it has its own cap
evidence or an independent harness-wide signal. Retain the scope with the
runtime latch so an old boolean or a later output scan cannot silently widen
it; pre-existing latches retain their existing harness scope. Existing
OpenCode Go and other limit patterns retain their current scope and behavior.
Future propagation requires a verified identity for the same quota bucket
and eligible model/provider on both live runtimes; an OpenCode label, visible
model name, or unknown identity is insufficient. Regression
coverage must include the captured row, missing and malformed hints, quoted
and prose echoes, an unrelated paid/custom session, and the existing OpenCode
Go and other cap patterns ([#2414](https://github.com/Rambolarsen/orkworks/issues/2414)).

While a resumed session's usage-limit determination is still open, the
existing one-shot `capacityCheckPending` field is rendered as a "Checking
capacity" indicator on the session row and detail badge, so the displayed
attention is not read as a verified capacity status. The indicator clears
when the sidecar's one-shot visibility semantics clear it.
([#1081](https://github.com/Rambolarsen/orkworks/issues/1081))

The usage-limit latch remains sticky until the next accepted input/recheck,
kill or resume, or explicit clear. Its display is aged instead of expiring:
while a session's own `at_usage_limit` is true, its projected
`usageLimitLatchedAt` timestamps the most recent own detection and the detail
badge frames the state as `Capped · detected <time> ago`, so an old latch (in
particular one whose recorded reset hint has passed) is never presented as a
present-tense fact. Inherited sibling displays carry no own latch timestamp
and keep their inherited framing; sessions without a projected timestamp
fall back to the plain wording. The latch itself is not aged or cleared
([#1082](https://github.com/Rambolarsen/orkworks/issues/1082)).

The standalone Capacity dashboard, manual dashboard controls, dedicated
navigation and shortcut, capacity-file expansion and broader classification
work are deferred. They are not active MVP deliverables. Revisit only for a
concrete user need after stabilizing existing functionality (owner decision,
2026-10-28; [#1111](https://github.com/Rambolarsen/orkworks/issues/1111)).
This removes unfinished UI; it does not change existing runtime state or
persisted provider contracts.

#### Coding tool allowance overview

Status: approved product scope. Adapter qualification and implementation are
tracked separately from the existing session usage-limit indicators.
See the [scope request in #610](https://github.com/Rambolarsen/orkworks/issues/610#issuecomment-7679094744).

Settings → Coding tools shows one usage row for each tool enabled in the
selected workspace, including tools without a supported quota source. For
each reported limit, show the remaining allowance in its reported unit, the
window, the reset time when known, and when the reading last succeeded.
Identify the models that share an allowance when the provider verifies their
scope. An unknown reset time can coexist with a known remaining allowance.

A **Refresh** button requests a new read from every supported enabled tool.
Show progress and independent outcomes so one failed read leaves successful
rows usable. After a failed read, the previous reading may remain visible
with its timestamp and stale status. Show “Usage unavailable” when no
reading is available. Apply results only to the tool configuration and
account that produced them, including when either changes during refresh.

Use documented, read-only integrations with verified account and limit
scope. Qualify the Codex account rate-limit interface first, including its
supported authentication modes. A session limit observation remains a
session signal under the existing rules above. A reset time describes the
reported window and does not establish that new allowance is available.

The overview and refresh can ship independently of
[Taskmaster’s quota-aware delegation](taskmaster.md#quota-aware-delegation).
The standalone Capacity dashboard remains deferred.

#### Recommendation Engine

- optional brain-informed enrichment and background discovery, with independent
  Taskmaster model selection, bounded read-only context, explicit context
  settings, and independently updated reference knowledge as defined in
  [Taskmaster knowledge](taskmaster-knowledge.md)

- rule-based recommendation engine
- uses:
  - task description
  - selected workspace
  - harness configuration
  - capacity status
  - cost tier
  - current active sessions
  - session summaries
  - Git context
- recommends a harness/model for the next task
- explains recommendation in plain language
- may recommend workflow context, such as:
  - use cheap model
  - save premium model for review
  - wait until capped model resets
  - consider a worktree for parallel implementation
  - avoid starting another agent in a dirty shared workspace

### Should Have

Implemented in source:

- workspaces (pinned/enumerable history under [ADR 0061](../docs/adr/0061-pinned-workspace-history.md))
- Git worktree detection (plus explicit per-session task-worktree binding under [ADR 0094](../docs/adr/0094-explicit-session-worktree-binding.md) and opt-in managed worktrees under [ADR 0125](../docs/adr/0125-opt-in-worktree-launch-for-new-sessions.md); repo-wide worktree listing was removed as superseded — [#441](https://github.com/Rambolarsen/orkworks/issues/441))
- basic event timeline
- session archive (plus favorites and staged retention under [ADR 0088](../docs/adr/0088-session-archive-state.md) and [ADR 0124](../docs/adr/0124-staged-session-retention-and-favorites.md))
- Peon provider configuration
- local model option where available (Ollama)
- manual override for Peon-derived live attention status ([#473](https://github.com/Rambolarsen/orkworks/issues/473))
- harness-specific adapters for Claude Code, Codex, OpenCode, GitHub Copilot CLI, and Antigravity CLI
- harness capacity limit-pattern overrides in harness definitions (live waiting/input detection uses native coding-tool hooks, Peon inference, process/OSC signals, and manual live status overrides rather than user-configured terminal regexes — [#440](https://github.com/Rambolarsen/orkworks/issues/440))

### Could Have Later

- general or external worktree management (arbitrary worktree creation, archiving, or force cleanup beyond the narrow opt-in managed worktree launch and clean-only cleanup in [ADR 0125](../docs/adr/0125-opt-in-worktree-launch-for-new-sessions.md))
- branch management
- auto-suggest terminal input gated by user approval
- additional notification channels beyond opt-in desktop background alerts
- cost history
- token usage parsing
- provider API integration
- PR integration (read-only selected-session Git diff/changes inspection is implemented under [selected-session Git changes](session-git-changes.md), [ADR 0091](../docs/adr/0091-read-only-session-git-changes.md), and [ADR 0101](../docs/adr/0101-main-window-git-changes.md))
- multi-machine daemon
- VS Code extension client
- mobile dashboard
- shared team dashboard
- cloud sync

## Monorepo Structure

```text
orkworks/
├─ apps/
│  └─ desktop/
├─ crates/
│  ├─ orkworksd/
│  └─ process-ownership-fixture/
├─ docs/
├─ scripts/
├─ skills/
└─ specs/
```

The backend sidecar is named `orkworksd`.

## Updated Milestones

### Milestone 1 — Shell and Backend

Status: implemented in source (listener authentication added under [ADR 0117](../docs/adr/0117-authenticated-sidecar-listener.md); fixed React/CSS Grid shell under [ADR 0078](../docs/adr/0078-fixed-desktop-shell-and-central-navigation.md) and [ADR 0082](../docs/adr/0082-react-grid-desktop-shell.md)).

Goal: Electron can launch the Rust backend.

Deliverables:

- Electron app window
- Rust backend process
- dynamic localhost port
- health endpoint
- frontend can call backend
- logs visible in dev mode

### Milestone 2 — Embedded Terminal

Status: implemented in source (detached PTY lifetime under [ADR 0022](../docs/adr/0022-session-runtime-owned-pty-lifetime.md), responsive input under [ADR 0075](../docs/adr/0075-responsive-pty-input-delivery.md), and live output gap recovery under [ADR 0121](../docs/adr/0121-live-terminal-output-recovery.md)).

Goal: Run one terminal session inside the app.

Deliverables:

- create PTY
- stream output to xterm.js
- send keyboard input to PTY
- resize terminal
- kill process

### Milestone 3 — Multiple Sessions

Status: implemented in source (extended with Archive, Restore, Favorites, and staged retention under [ADR 0088](../docs/adr/0088-session-archive-state.md) and [ADR 0124](../docs/adr/0124-staged-session-retention-and-favorites.md)).

Goal: Run and switch between multiple terminals.

Deliverables:

- session registry
- session list
- switch active terminal
- preserve scrollback
- kill/archive sessions

### Milestone 4 — Session Metadata Protocol

Status: implemented in source (push updates under [ADR 0092](../docs/adr/0092-workspace-update-stream.md); SQLite ordinary-session storage accepted under [ADR 0103](../docs/adr/0103-sqlite-session-storage.md) with rollout pending).

Goal: Show meaningful session metadata.

Deliverables:

- create `sessions/<id>.json` under the global metadata root
- watch file changes
- reflect status in UI
- append basic event log
- show Needs You / Working / Done groups

### Milestone 5 — Git Context Detection

Status: implemented in source (extended with read-only selected-session changes under [ADR 0091](../docs/adr/0091-read-only-session-git-changes.md)/[ADR 0101](../docs/adr/0101-main-window-git-changes.md), task-worktree binding under [ADR 0094](../docs/adr/0094-explicit-session-worktree-binding.md), and opt-in managed worktrees under [ADR 0125](../docs/adr/0125-opt-in-worktree-launch-for-new-sessions.md)).

Goal: Show where each session is running and whether it is isolated.

Deliverables:

- detect Git repo root
- detect branch
- detect dirty/clean state
- detect changed file count
- detect worktree context where practical
- show Git context in session UI
- warn about multiple active sessions in the same dirty workspace
- use Git context in recommendations

### Milestone 6 — Peon

Status: implemented in source (extended with workflow observations under [ADR 0042](../docs/adr/0042-workflow-observations-replace-summary-checkpoints.md) and contextual titles under [ADR 0098](../docs/adr/0098-contextual-session-titles.md)).

Goal: Use Peon to keep session metadata useful with low-cost observer-only inference.

Deliverables:

- collect recent output per session
- call cheap model with compact context
- require strict JSON response
- validate response against schema
- update session JSON with inferred metadata
- append Peon notes to event log
- show confidence/source in UI
- no automatic terminal input

### Milestone 7 — Harness Configuration

Status: implemented in source (versioned capability registry under [ADR 0026](../docs/adr/0026-resolved-harness-capability-registry.md)).

Goal: Start AI harnesses as configured terminal commands.

Deliverables:

- configurable harness commands
- start session dialog
- harness/model labels
- generic terminal adapter
- initial prompt/instruction support

### Milestone 8 — Capacity Panel (deferred)

The standalone dashboard is deferred by the 2026-10-28 owner scope decision
([#1111](https://github.com/Rambolarsen/orkworks/issues/1111)). There is no
placeholder panel, navigation entry or dedicated shortcut. Preserve working
session usage-limit awareness and provider availability behavior; improve
existing functionality before reconsidering a capacity dashboard.
The approved [coding tool allowance overview](#coding-tool-allowance-overview)
belongs in Settings.

### Milestone 9 — Recommendation Engine

Status: implemented in source (Recommendations main view under [ADR 0084](../docs/adr/0084-recommendations-main-view.md), Taskmaster assessment/readiness under [ADR 0085](../docs/adr/0085-taskmaster-assessment-and-analysis-outcomes.md) and [ADR 0096](../docs/adr/0096-readiness-workflow-suggestions.md); independent orchestration remains gated under `#610`).

Goal: Recommend which harness/model to use for the next task.

Deliverables:

- simple task classifier
- rule-based scoring
- capacity-aware recommendation
- cost-aware recommendation
- Git-context-aware recommendation
- recommendation UI
- start recommended session

## Explicit MVP Non-Goals

The MVP is not:

- a new AI coding harness
- an IDE/editor replacement
- a full multi-agent planner
- a repo workflow manager
- a Git worktree manager
- an automatic merge system
- a cloud sync service
- a universal billing tracker
- a replacement for OpenCode, Claude Code, Codex CLI, GitHub Copilot CLI, or Antigravity CLI

The separately gated ordinary-child orchestration extension is limited to
UI-created runs with explicit exact-plan approvals, ordered batches, declared
dependencies and bounded live-child capacity. It does not make the MVP a
general-purpose multi-agent planner or Git worktree manager. Its proposed
scope, detailed contracts, capability evidence and scoped implementation plans
must pass their review gates before runtime work.

Aider is retired. Keep the legacy `aider` identity for session history and
stored overrides. Do not launch, resume, probe, or offer it as a coding tool
or model provider. Ignore the former workspace notification preference and
leave it and user files untouched. Do not redirect old sessions to another tool.

Gemini CLI is retired for new sessions because its individual Code Assist tier
is no longer supported. Its legacy `gemini` harness definition remains readable
only to preserve existing session history and settings; OrkWorks does not launch
or select it for new sessions. Antigravity CLI (`agy`) is the supported
replacement: it has compiled static model selection, compiled workspace hook
integration (`.agents/hooks.json` for conversation ID capture and Working/Idle
hooks, currently at limited coverage — [#1996](https://github.com/Rambolarsen/orkworks/issues/1996)),
and limited source-activated native OSC 7501 terminal attention for stable CLI
releases `>= 1.5.16` on macOS arm64 ([ADR 0120](../docs/adr/0120-antigravity-native-terminal-attention.md)),
while voice, Peon, and capacity-pattern bindings remain absent.

## Workspace update transport (approved 2026-10-24)

The owner-approved [push refresh design](../docs/superpowers/specs/2026-10-24-push-refresh-design.md)
and [ADR 0092](../docs/adr/0092-workspace-update-stream.md) govern an additive
read-only workspace WebSocket: complete session snapshot, changed rows/removals,
and recommendation invalidation. Reconnect resynchronizes authoritatively; REST
polling remains the compatibility/disconnection fallback. Thirty-second server
reconciliation permits bounded delay for Git/cwd, clock and external changes.
Session attention, organization and recommendation action authority are unchanged.

## Peon workflow evidence policy — accepted 2026-11-24

The owner accepted [#1077 policy A–D and its implementation plan](../docs/superpowers/specs/2026-11-23-workflow-evidence-policy-design.md#owner-acceptance--2026-11-24)
in direct response to the implementation approval question for PR #2024.
The original immutable observation format, authenticated reporting authority,
replay and lifecycle contracts remain unchanged. Source implementation and
verification are tracked in #1077; installer availability is separate.
