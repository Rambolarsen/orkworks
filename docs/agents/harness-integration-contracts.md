---
type: Integration Reference
title: Harness integration contracts
description: Evidence requirements and local signal contracts for coding-tool integrations.
tags: [harnesses, integrations, hooks, signals, evidence]
status: stable
---

# Harness integration contracts

This evidence register is the implementation gate for compiled harness signal
and integration bindings. It was retrieved on 2026-07-23 (Codex row
re-verified 2026-08-02, superseding that review's negative finding — Codex
now documents a stable `hooks.json` schema; OpenCode row re-verified
2026-08-18 against the published `@opencode-ai/plugin`/`@opencode-ai/sdk`
type declarations, superseding that review's negative finding — OpenCode's
plugin export shape and session ID field are now pinned; OpenCode's
attention-event mapping re-verified 2026-09-02 against the published event
list, superseding that row's "session ID only" scope — issue #104; OpenCode
row re-verified 2026-10-19 against live OpenCode 2.0.32 fixtures after the
V1→V2 plugin-API break, which the migration guide marks as intentional —
OrkWorks targets OpenCode 2 only and the harness builtin now gates on
`minVersion` 2.0.0). A row marked
**limited** or **unsupported** must not be promoted until its missing exact
fixture and version/feature evidence are added beside the binding.

| Harness | Primary evidence | Local configuration / event contract | Status and no-op rule |
| --- | --- | --- | --- |
| Claude Code 2.1.285 (installed) | [Official v2.1.285 tag](https://github.com/anthropics/claude-code/tree/v2.1.285) and [Hooks reference](https://code.claude.com/docs/en/hooks) | `.claude/settings.local.json` is local/non-shareable. The documented `Notification` payload includes `session_id` and `notification_type`; explicit permission and elicitation notifications are distinguishable from `idle_prompt` and other notifications. `UserPromptSubmit`, `PreToolUse`, and `Stop` have separate lifecycle meanings. The shared reporter registers the native ID with the live report token and launch generation before attention; only `permission_prompt`, `elicitation_dialog`, and `elicitation_url_dialog` open Needs You. | Feature-probed, limited: the official v2.1.285 tag documents hook development but not the `Notification` payload schema; the installed binary's `/hooks` metadata identifies the `Notification` matcher and recognized types. Live denied-permission and accepted-input outcomes are recorded, but the raw notification payload/type was not retained. This is not version-verified evidence. Generation is issued only when the exact owned notification hook is installed and active. Install only owned local entries; unrecognized payloads must not establish authority. Claude also installs a synchronous `PostToolUse` `Write\|Edit` hook (ADR 0038) whose reporter invocation passes `--report-plan-path`, forwarding `tool_input.file_path` to `/sessions/:id/plan-path` and skipping the generic attention + harness-session POSTs — the deterministic replacement for the terminal-fallback plan-path association (closes the Claude portion of #278). |
| Codex | [Hooks](https://learn.chatgpt.com/docs/hooks) | Generated/local `.codex/hooks.json` nests every event under a top-level `hooks` object — `{"hooks": {"SessionStart": [...], "UserPromptSubmit": [...], "PreToolUse": [...], "PermissionRequest": [...], "PostToolUse": [...], "Stop": [...]}}`. OrkWorks installs one owned command group for each event. Any owned Codex hook may provide the first native `session_id`; Codex documents this as a common field and says subagent hooks carry the parent session ID. Internal Codex subagents remain within their parent OrkWorks session and do not receive separate OrkWorks session IDs. `SessionStart` alone forwards its lifecycle `source`; `UserPromptSubmit` reports `working`; `PermissionRequest` reports `waiting_for_input`; and `Stop` reports `idle` because it marks the end of a turn rather than an explicit user request. `PreToolUse` and `PostToolUse` do not change attention. Routine account-file capture is off. The reporter includes the event name and bundle fingerprint in attention reports and forwards `ORKWORKS_REPORT_TOKEN` on the identity report when available. A capability-authenticated identity report opportunistically looks up the exact native ID in `$CODEX_HOME/state_5.sqlite` (or `~/.codex/state_5.sqlite`) and uses `threads.name`, then `threads.title`, as the session label. | Feature-probed. Codex requires a one-time `/hooks` approval inside the tool before an installed hook actually executes (hash-pinned trust). Adding the capture-only event changes the SHA-256 bundle fingerprint, so users must re-approve the hook bundle once through `/hooks`. OrkWorks reports `active` only after observing a matching execution and promotes only that live session to hook-authoritative attention. Until then the session retains terminal/Peon fallback. Existing Codex identity is retained across differing hook reports; only an authenticated root `SessionStart` with `source=clear`, paired with OrkWorks' recorded reset for that ID, may replace it. The report token authenticates the OrkWorks session but is inherited by child processes, so this protocol does not prove the sender's operating-system process. Resume requires the exact ID to exist in the supported local `state_5.sqlite` and its rollout file to exist; no latest-session fallback is declared. The native label lookup is read-only, bounded, schema-sensitive, and falls back silently; it does not parse prompts or rollout JSONL. Install only owned entries (ownership recognized by the `orkworks:harness-integration:` marker embedded, as a whole `--marker '<value>'`/`-Marker '<value>'` flag argument, in the `command` string, since this schema has no dedicated marker field). |
| OpenCode 2.0.32 (installed) | [V2 plugins guide](https://opencode.ai/v2/docs/build/plugins) and the [V1→V2 migration guide](https://opencode.ai/v2/docs/migrate-v1) (supersede the V1 `@opencode-ai/plugin@1.18.x` npm-tarball evidence from 2026-08-18 and the 2026-09-02 attention-event review: OpenCode 2 intentionally breaks the V1 plugin API and server API, and OrkWorks targets **V2 only** — the harness builtin now gates on `minVersion` 2.0.0, so a V1 binary reports `unsupported_tool_version` and activation reads `unknown`). Live fixtures recorded 2026-10-19 inside real OpenCode 2.0.32 `run` sessions: the V2 event envelope carries the payload under `data` (V1 used `properties`); every session-scoped event carries `data.sessionID`; `session.step.started`/`session.step.ended` bracket a model step with `{ sessionID, assistantMessageID, ... }`; `session.execution.succeeded` closes a turn; no `session.created`, `session.status`, or `session.idle` event was observed in V2 run mode; `permission.asked` carries `{ id, sessionID, action, resources, save, source }` and `permission.replied` carries `{ requestID, sessionID, reply }` (both captured live; `question.asked`/`question.replied`/`question.rejected` are handled with the same id/requestID shape recorded in the [prompt attention design](../superpowers/specs/2026-09-26-opencode-prompt-attention-design.md)). | `.opencode/plugins/orkworks-session-reporter.js` is a project-local, gitignore-eligible target (issue #110). The plugin default-exports a plain definition `{ id, setup }` (no `@opencode/plugin` import is available to a bare standalone file) whose `setup(ctx)` consumes `ctx.event.subscribe({ signal })` and returns the abort cleanup; OpenCode 2 stopped loading the V1 named-factory + returned-hooks shape. A configured `plugins` entry must be a plugin **directory** — a file path emits `configured plugin path must be a directory`; a bare file at `.opencode/plugins/` is reached only through V2's auto-discovery of that directory, which is how the installed reporter loads. `ORKWORKS_PORT`/`ORKWORKS_SESSION_ID`/`ORKWORKS_REPORT_TOKEN` reach the plugin via `process.env`, standard Node runtime behavior rather than an OpenCode-specific grant. Attention mapping: the first `session.*`-prefixed event captures the native session ID, posts `/sessions/:id/harness-session`, and reports initial `idle` with the normalized event name `session.capture` (so the sidecar's event/status matrix stays a small exact allow-list regardless of which OpenCode event arrives first; `session.deleted`/`session.error` teardown events and children identified by a `session.created` parent ID cannot bind the capture); the capture event still flows through the state switch, so a `session.step.started` capture immediately also reports `working`; `session.execution.succeeded`, `session.execution.failed`, and `session.execution.interrupted` set `idle` — a shutdown interruption (`data.reason === 'shutdown'`) keeps OpenCode's execution claim per the V2 state updater, so the reporter does not treat it as a turn boundary; a turn-end while a permission/question is still pending stays `waiting_for_input` (deduped until the request resolves). `permission.asked` and `question.asked` track type-qualified `id` values and report `waiting_for_input`. `permission.replied`, `question.replied`, and `question.rejected` remove a matching `requestID` and report the effective state: still waiting while another request is pending, otherwise the current working or idle turn state. An explicit root `session.created` can replace the capture. A child creation leaves it intact. Attention POSTs are filtered to the captured session ID. | Feature-probed with live fixtures. The real ported reporter file, installed at `.opencode/plugins/orkworks-session-reporter.js` and auto-discovered (no config entry), was exercised end-to-end inside a real OpenCode 2.0.32 standalone `run` session with the final shipped bytes: the native session ID was captured (first session-scoped event observed: `session.inbox.enqueued`), the `/harness-session` identity POST (no auth) and the full attention arc — `idle` (`session.capture`) → `working` (`session.step.started`) → `waiting_for_input` (live `permission.asked`) → `working` (`permission.replied`) → `idle` (`session.execution.succeeded`) — reached a fixture receiver with the bearer token on attention POSTs. The sidecar event/status matrix and its exactness test pin this same vocabulary. `question.*` events, `session.execution.failed`, and `session.execution.interrupted` are backed by OpenCode's primary source (the V2 state updater projects `succeeded`/`failed`/non-shutdown `interrupted` to idle) but have not yet been triggered live, so coverage stays **limited** until those fixtures exist. Install only writes the OrkWorks-owned file; a foreign, un-marked file at the same path is left untouched (`ownership_ambiguous`). |
| Antigravity CLI 1.5.13–1.5.25 (verified; 1.6.7 docs re-checked) | [Hooks reference](https://antigravity.google/docs/hooks.md) (re-checked 2027-01-01 against CLI 1.6.7: still six events, no permission/question wait event), live `agy` 1.5.13 baseline (2026-11-20), [1.5.18 resume & Windows PowerShell 5.1 reporter fixtures](../validation/antigravity-resume-identity.md), [1.5.25 live installed-hook & transport-receipt E2E](../validation/antigravity-live-hook-e2e.md), and [1.5.15–1.5.25 native status & desktop UI checks](../validation/antigravity-native-status.md) | `.agents/hooks.json` is the workspace hooks file; it maps a hook *name* to a definition holding event arrays, and `~/.gemini/antigravity-cli/settings.json` is not loaded for hooks. OrkWorks owns one definition, `orkworks-harness-integration`, with one `command` handler on each of `SessionStart`, `PreInvocation` and `Stop`; the ownership marker is the `--marker` flag inside the command string because this schema has no marker field. Like Codex the command is `$HOME`-relative on POSIX, so a tracked file is byte-identical for every teammate. Every event's stdin carries `conversationId` and `cwd`; `PreInvocation` adds `invocationNum` and `Stop` adds `fullyIdle` and `terminationReason`. The reporter captures `conversationId` as `antigravity_hook` at confidence 0.98 on `SessionStart` (or the first `PreInvocation` with `invocationNum: 0`, which is how observed 1.5.18/1.5.25 resumes report identity), which feeds `agy --conversation={harnessSessionId}`. Both `/sessions/:id/harness-session` and attention reports carry `source: "antigravity_hook"` and the per-session `ORKWORKS_REPORT_TOKEN`; the sidecar validates the bearer token and matching Antigravity session (plus live session and exact event/status pair for attention) before mutating metadata or activating hook authority, and an installed hook alone does not activate it. Once an Antigravity session's native identity is bound by `antigravity_hook` (or at equal/higher confidence), differing conversation IDs are ignored (`IgnoredIdentityChange`) without replacing the bound ID or `reported_cwd`; repeating the bound ID refreshes `last_seen_at` and `reported_cwd`, while a first higher-confidence `antigravity_hook` report may still upgrade an earlier lower-confidence fallback. Attention: `PreInvocation` reports `working` on every model call and only a `Stop` with `fullyIdle: true` reports `idle`; a tool-using turn fires `PreInvocation`/`PostInvocation` once per model call and one `Stop`. The reporter prints nothing, because Antigravity hook output can steer the agent. `PreToolUse` and `PostToolUse` are deliberately not installed: `PreToolUse` output carries a permission `decision`, and an observer must never take part in permissions. Bare `/clear` and `/new` are declared in `labelResetCommands` (ADR 0040, #433; verified 2026-11-29 against official CLI docs and installed `agy 1.5.20`) and reset the OrkWorks session label lifecycle only without altering native conversation identity or attention authority. Session model discovery runs `<resolved-launch-command> models` (parsing `<id>  <displayName>` stdout rows, ignoring stderr progress) and falls back to the static catalog with Orchestrator display names on failure; Antigravity remains `peon: null` (no Orchestrator in Peon) and Orchestrator planner/executor pairing stays native in `agy`. | Feature-probed, limited: macOS arm64 fixtures now cover baseline hooks (`1.5.13`), headless `--continue`/`--conversation` resume via first `PreInvocation` (`1.5.18`), live installed-hook execution and authenticated HTTP `200` transport receipts across fresh launch and exact resume (`1.5.25`), and Windows PowerShell 5.1 reporter replay in CI. Hook payloads still include no permission/question wait event (re-checked on `1.6.7` docs), so Needs You is not a hook signal here; Peon preserves the whole attention tuple and never invents or resolves Antigravity waits. Workspace hooks ran without a trust prompt, so activation is not trust-gated. Install only the owned definition; a foreign definition under the same name, an unrecognized key inside it, or a duplicate owned handler is ambiguous and is never overwritten. Coverage remains **limited** (`#1996`) until native Windows Antigravity client/desktop attention, published installers, human-operated confirmation, continue-resume question answering and command rejection, root/child/peer/reset attribution (`#3043`), disk-level fallback attention provenance, and complete descendant cleanup are qualified. |
| Gemini CLI (retired) | [Hooks reference](https://geminicli.com/docs/hooks/reference/) | Legacy `gemini` settings and historical sessions remain readable; new sessions never select or launch this retired client. | Existing owned settings are preserved rather than migrated. |
| GitHub Copilot CLI 1.0.90 (installed) | [Official v1.0.90 release](https://github.com/github/copilot-cli/releases/tag/v1.0.90), [immutable Hooks reference snapshot](https://github.com/github/docs/blob/9e72f0302c563395de401479ec87f241a811397e/content/copilot/reference/hooks-reference.md) | `.github/copilot/settings.local.json` supports inline `hooks`; command hooks use version 1 JSON configuration. Payloads include `sessionId`, `cwd`, and numeric `timestamp`. The `notification` event distinguishes `permission_prompt`, `elicitation_dialog`, background `agent_idle`/`agent_completed`, and shell-completion events. Separate `userPromptSubmitted` and `agentStop` events fire on prompt submission and when the agent is about to finish a turn; `agentStop` can block completion and force continuation, so it does not prove the turn ended. The shared reporter registers the native ID with the live report token and launch generation before attention; only `permission_prompt` and `elicitation_dialog` open Needs You, and the numeric event timestamp is validated. `sessionId` is captured via the shared reporter and feeds `ResumeStrategy::Exact` (`copilot --resume {harnessSessionId}`); `--continue` was verified empirically (not documented) to recover the most recent session machine-wide regardless of cwd, so no `latestCwd`/`latestRepo` fallback is declared for it. | Feature-probed, limited: the v1.0.90 release does not publish a hook payload schema; the immutable Hooks reference defines the general Copilot contract without binding it to this release. A live 1.0.90 `permission_prompt` payload matching that contract is recorded, and the ordinary-turn fixture produced no notification event. The version-to-schema check is unavailable from published primary sources, so this is not version-verified evidence. Generation is issued only when the exact owned notification hook is installed and active. Install only owned local entries; unsupported event/payload variants are a no-op until exact fixtures and version evidence pass. |
| Aider (retired) | [MVP scope](../../specs/orkworks-mvp.md) | Keep the historical identity and stored overrides. No active binding, probe or provider. | Ignore the old `integrations/aider.json` workspace preference. Leave it and user configuration untouched. |
| Generic shell | No deterministic extension point | None. | Unsupported; all integration mutation requests are no-ops with a conflict response. |

### Claude Code 2.1.352 interactive inventory

[Native inventory comparison](../validation/claude-interactive-inventory.md)
has no attention authority outside the [development trial](#try-native-claude-attention-in-development).
The [disposable macOS probe](../validation/claude-interactive-inventory.md#installed-clear-pairs-on-macos)
observed paired clear hooks and matching inventory IDs on fresh and
exact-resumed launches, including abbreviated input. The old ID remained
resumable after a clear. This explains how the saved and current identities
can diverge. No production polling, new identity binding or attention
authority is qualified. Existing hook activation rules above still apply.

### Claude delegated work comparison

The [parent and delegated work replay](../validation/claude-interactive-inventory.md#parent-and-delegated-work)
checks the documented SubagentStart and SubagentStop identities and
parent task snapshots from Stop and SubagentStop. The example accepts
synthetic evidence only. Under [ADR 0164](../adr/0164-claude-foreground-readiness.md)
explicit integration setup on macOS also installs three synchronous hooks
with a separate sidecar-bundled Python 3 reporter. The installed build has
no qualified ordering, final stop or job completeness guarantee.

The reporter checks its configured event against the payload, limits input
to 256 KiB, rejects duplicate JSON keys and omits nested Stop callbacks,
blank agent types and continuing SubagentStop callbacks. Stop callbacks
require a boolean `stop_hook_active`. A parent Stop with this flag set
requests another foreground comparison. Report a busy registry as busy,
and an empty or uncertain registry as unknown. This replaces the parent
snapshot without settling tracked children or qualifying for Idle.
The reporter hashes the child ID. It recognizes up to 256 distinct running
shell and subagent tasks and reduces the list to busy, empty or unknown. It sends no command,
description, message, transcript, directory or task ID. Delivery is one
loopback request with a one-second socket timeout.

The `claude_jobs` source requires a matching `claudeJobs` observation.
Only the active authenticated launch and previously bound native ID can
contribute. The sidecar retains at most 256 active and completed child
digests per launch, separately from the parent task snapshot. Reservation
of a typed reset discards this evidence even on cancellation. Revocation
and replacement also discard it. HTTP 202 acknowledges receipt only.
Debug fields `active` and `idle_conflict` describe positive delegated
evidence and whether it conflicts with displayed Idle. False cannot prove
readiness. The `evidence` field distinguishes `ParentStop`, `Started` and
`RepeatedStart`. A child stop with a tracked start reports `MatchedStop` and
replaces the task snapshot. A stop without a tracked start reports
`UnmatchedStop` when recorded or `UntrackedStop` when the tracker is full.
A previously recorded completion reports `RepeatedStop`. These categories
describe delivery order and omit child digests.

On eligible Apple silicon launches a completion schedules a separate
sandboxed foreground comparison. It never delays the hook for a listing.
A standalone, non-sensitive Escape can request the same comparison once
the PTY writer confirms delivery. When the five most recent output records
together exceed 64 KiB, keep input metadata suppressed. For this comparison
alone, check the same pre-dispatch records after enqueue outside shared
locks. Reject any record over 64 KiB and any password prompt within or
across records. Discard the text before awaiting the writer.
Capture the binding before delivery
and drop the request if a newer job report supersedes it. Escape supplies
no parent Stop evidence, even if the previous turn ended with one.
An idle row alone therefore yields Unknown after Escape.
Keep the latest pending comparison per session, with eight pending sessions
at most. Wait 750 ms for redraws, then allow up to four seconds for the
foreground slot and four seconds for the read. The delay proves nothing.
The worker requires the same owned child, launch, exact bound interactive
row and unchanged runtime input, output and attention across the read.
Later job events supersede the result. A valid same-launch start that
reuses a completed ID or exceeds the tracker limit also invalidates a
pending read. Until the tracker resets, a later empty parent snapshot
cannot establish Idle.

The POSIX Claude submission and macOS job reporters can include
`claudePromptDigest` on the attention and harness-session routes respectively.
Use lowercase hex SHA-256 over three UTF-8 fields separated by one NUL each.
The fields are `orkworks:claude-prompt:v1`, the launch generation and the
lowercase hyphenated Claude prompt UUID. Never forward the raw prompt ID.
The digest is a comparison hint. It grants no authority and never reaches
storage, logs or the desktop.

Require a bound submission and the same digest and committed input count
on an empty parent Stop. Normally require exactly one more committed
input at submission receipt than at the last submission. A gap, missing ID or conflicting
submission invalidates the match. Repeating the same submission cannot clear
a dispute. Remember at most 256 distinct submission digests until tracker
reset. Reject further bindings at capacity. Older reporters still contribute
work observations. A late child stop can retire the child without clearing
a different prompt's busy snapshot. Ignore the task snapshot of a known
earlier prompt while another prompt is bound. Missing or unseen digests
can still signal possible work.

Live hooks have no execution sequence within a prompt. After a parent Stop
or matched child stop reports busy or unknown tasks, withhold Idle even on
repeated empty reports. Recover on a newly matched submission with
newer committed input or the automatic continuation below. Keep tracked children and ambiguous starts across
submissions. A pending prompt wins over work.
An idle candidate requires an empty parent Stop, no outstanding jobs and
independent idle evidence. Unknown covers missing readiness. Outside the development trial, candidates never change attention or
retention eligibility. They never establish identity.

Claude can submit a new prompt without a keystroke. For comparison only,
allow an unseen digest at unchanged input on the very next prompt receipt
after this uninterrupted sequence on the bound prompt.

1. A single child starts with no active work, ambiguity or dispute.
2. The parent reports a busy Stop.
3. The tracked child reports a busy SubagentStop.

Require the same input and prompt receipt counter throughout those reports.
An intervening job, Escape or submission consumes the opportunity. The
submission cannot clear busy tasks. Its own matching empty Stop and fresh
idle evidence are still required. A delayed unseen submission can mimic
this pattern, so keep production results diagnostic.

### Inspect Claude comparisons in development

On Apple silicon, run `pnpm --dir apps/desktop dev` with a debug sidecar and
the installed job hooks. In the launch terminal, look for
`[Claude comparison]` followed by a foreground or job label from
[ADR 0166](../adr/0166-development-claude-diagnostics.md). Use one active
Claude session for attribution. The channel includes no identifiers.
A job label and a foreground comparison arrive independently. A missing
record can mean a dropped, stale or unavailable observation. Never infer
Idle from silence or Jobs inactive. Packaged apps do not enable the channel.

### Try native Claude attention in development

On Apple silicon, use Claude Code 2.1.352 at the verified Homebrew path.
Check that the owned Claude integration and reporters are current. Start
the development desktop with a debug sidecar from the same checkout.

```sh
ORKWORKS_CLAUDE_NATIVE_ATTENTION=1 pnpm --dir apps/desktop dev
```

The [ADR 0164 trial](../adr/0164-claude-foreground-readiness.md#amendment-2026-12-31--opt-in-development-attention)
requires the development argument and full active bundle. Allow up to four
seconds for the verified inventory image at launch. Missing or late evidence
leaves the original policy in place. Recheck qualification on every launch,
including exact resume. Unset the flag and restart to end the trial.

Qualified sessions start Unknown. Accepted submission and active work can
show Working before the first notification. Only the authenticated prompt
path opens Needs You. An inventory wait alone cannot fabricate a request.
Ignore delayed idle notifications. Require a matching empty Stop and fresh
idle sample for Idle. Unknown appears in Other and cannot trigger an alert.
Peon retains descriptions. Preserve user and agent ownership, outstanding
requests, failures, blocks and capacity. Disable active automatic archival
for these runs. No change to historical cleanup or Taskmaster permissions.

### Claude clear comparison

Under [ADR 0154](../adr/0154-claude-clear.md), explicit Claude integration
installation or reconciliation adds one synchronous `SessionEnd` entry with
matcher `clear`. A dedicated sidecar-bundled reporter leaves the shared
notification reporter unchanged. The previous bundle can show drift until
reconciled while its current notification hook remains eligible at launch.
New managed worktrees inherit the exact complete parent bundle, including
older configurations without job hooks or without both comparisons. Other drift stays ineligible.
Uninstall removes owned entries and leaves unrelated hooks alone. No
settings file is changed by checking status. Verify the managed hook with
the [Claude diagnostics](claude-hook-troubleshooting.md).

The reporter requires `SessionEnd` and reason `clear`, omits agent-scoped or
conflicting payloads and sends one request with a one-second transport
timeout. The existing authenticated harness-session route accepts source
`claude_clear_end`, the bound native ID, confidence and launch generation.
The reporter omits the directory, command text and hook payload. HTTP 202
means observation only. It cannot acknowledge retirement or register an ID.

For an active matching Claude generation with declared `/clear` and no
typed reservation, the sidecar remembers the first end receipt time in
memory. A different-ID clear start within ten seconds consumes the receipt
and emits a debug message without IDs. A typed reservation takes precedence
and discards the observation. The normal identity check still rejects an
unreserved replacement. No paired observation grants attention authority
or alters resume availability. Restart and
generation changes discard observations. A receipt alone cannot establish
root ownership, event causality or durability.

On macOS a Claude launch with a prompt hook generation also records the
direct PTY child PID and OS start time in memory. The normal exit waiter
holds the sole lifetime marker. Authenticated clear reports sample that
child outside the transition lock. The debug field `root_matched` is true
only when both samples match the launch, generation and epoch, the start
sample follows the end receipt, and the waiter still holds its marker.
An unavailable sample, including on other platforms, yields false. A match
does not tie either native conversation ID to a particular process. A
wrapper process can remain alive while its descendants change. The PTY waiter remains the only reaper.

On Apple silicon, launches of the direct Homebrew Claude Code 2.1.352
executable can prepare a private image outside the hook deadline. Verify
the exact launcher and target, SHA-256, size, Apple signature and product
requirement. Run a sandboxed `--version` check with an empty private
configuration during preparation. Use the signed Claude catalog bundled from the release-list
branch or a compatible newer local cache, with the same seven-day freshness
limit and no download. Reject invalid evidence. The bundled list expires
2027-01-03 at 18:47:59 UTC. An unavailable image skips comparison.

For an eligible bound end and then a different-ID start with a matching
baseline, run only `agents --json` outside the prompt fence. Allow one
probe at a time across clear and foreground checks, with 500 ms for a
clear probe and 256 KiB per stream. A busy probe slot skips the comparison.
A clear callback never waits behind a foreground read. Without a baseline
the pair has no inventory match and identity rules stay unchanged. Clear the environment,
use a private working directory, deny network and writes, and restrict
user data reads to the default Claude sessions directory. Discard output.
The debug flag `inventory_matched` requires root continuity around both
probes, unique interactive rows for the exact PID and respective UUIDs,
and equal positive inventory start times. False includes unavailable
evidence. There is no periodic polling.

### Antigravity 1.5.18 resume evidence

The [bounded resume fixtures](../validation/antigravity-resume-identity.md)
confirmed headless `--continue` and `--conversation=<id>` retained the fresh
fixture's conversation ID. Neither emitted SessionStart in these trials; the
first PreInvocation carried `invocationNum: 0`, exercising the reporter's existing
identity fallback. Subsequent fully idle Stop payloads and sanitized reporter
replay established expected Working/Idle reports. The first interactive
exact-resume probe stopped at startup permission without a prompt. A later
[trusted-workspace exact-resume trial](../validation/antigravity-native-status.md#trusted-workspace-exact-resume-native-status-2026-11-27)
captured native Working, question Blocked, Working and Done around Escape;
its first PreInvocation retained the fresh fixture ID and both roots exited zero.
That trial is native protocol evidence. A separate [source-built exact-resume
desktop check](../validation/antigravity-native-status.md#source-built-exact-resume-desktop-question-check-2026-11-27)
observed Needs You/Attention 1 during a resumed structured question and
Working/Idle with Attention 0 after Escape/Skip, with Peon disabled. It retains
UI-route/native-history evidence rather than independent ID equality, metadata
origin or reporter-transport receipts. Resumed answer/command rejection,
Windows and other versions remain unqualified. The earlier 1.5.13 capture
retains its own scope; integration coverage remains limited.

### Opt-in POSIX Antigravity transport receipts

For a separately authorized, bounded qualification trial, the source POSIX
reporter accepts `ORKWORKS_ANTIGRAVITY_RECEIPT_DIR`. Create a fresh private
trial directory first; pass its absolute physical path (without symlink
components) in the intended trial environment. For example:

```bash
trial_receipts="$(mktemp -d "${TMPDIR:-/tmp}/orkworks-agy-receipts.XXXXXX")"
trial_receipts="$(cd "$trial_receipts" && pwd -P)"
export ORKWORKS_ANTIGRAVITY_RECEIPT_DIR="$trial_receipts"
```

Select that environment only for the owned trial. The reporter does not create
or repair the destination: it must already belong to the effective user and
have no group/other permission bits. The writer rejects relative paths,
symlink components and unsafe destinations; it uses opened directory descriptors
and never overwrites existing slots. It atomically publishes up to 32 private
`receipt-NN.json` records, each at most 1 KiB, then stops retaining new records.
A full directory, invalid result or write failure leaves transport and reporter
exit behavior unchanged and produces no hook stdout. Missing receipts mean
missing evidence; stop the qualification rather than infer delivery. Interrupted
writes may leave private `.pending-*` files; do not reuse a trial directory.

Each schema-version-1 record contains an independent random `receiptId`, a
local `observedAt` timestamp taken after report attempts, the recognized
`SessionStart`/`PreInvocation`/`Stop` event and fixed `harnessSessionPost` and
`attentionPost` results. An attempted POST retains numeric `curlExit` and a
three-digit `httpStatus` (`000` when no response arrived). A skipped route
retains only `not_applicable`, `missing_identity`, `missing_environment` or
`missing_token`. Raw payloads, credentials, session/native IDs, paths, URLs,
response bodies and free-text errors are excluded. Slot order and timestamps
do not prove invocation order across concurrent hooks. These local diagnostics
are neither signed receipts nor proof of the originating OS process.

Capture is off when the variable is absent or empty; request bodies, endpoints,
timeouts and authentication are unchanged. Existing normal integration
reconciliation must install the updated reporter before use; repository source
alone does not establish installed bytes. This option is POSIX-only and does
not enable Windows capture. Reconcile owned reporter assets through the normal
Settings flow and record the installed fingerprint before a separately authorized
trial; do not edit global hooks or another session to enable it.

A successful HTTP response establishes the route response, not an applied
attention mutation. The native Antigravity terminal profile can accept a late
hook while preserving native attention. Pair receipts with independently
retained own-session metadata/provenance and installed-hook evidence. An
owner-authorized macOS arm64 CLI 1.5.25 live E2E trial
([live hook E2E evidence](../validation/antigravity-live-hook-e2e.md)) retained
five authenticated HTTP `200` transport receipts across a fresh launch
(`SessionStart`, `PreInvocation`, `Stop`) and exact resume (`PreInvocation`,
`Stop`) alongside persisted `antigravity_hook` (0.98) identity retention and
matching native ID across resume. [#1996](https://github.com/Rambolarsen/orkworks/issues/1996)
remains open and Antigravity coverage remains limited (native Windows client,
published installers, disk-level attention provenance on fallback paths, and
root/child/peer identity attribution in `#3043` remain open). This diagnostic
option grants no native launch budget or permission authority.

### Short discovery probe ownership

Source version/help probes, Codex isolation help and the OpenCode exact-resume
path selector use one private native process owner. Unix probes have a fresh
process group, signaled before direct-child reaping; Windows children enter an
unnamed kill-on-close Job while suspended, before configured code runs. Cleanup
also follows successful output. Argument, working directory, cache, output
and exit policies remain caller-owned. Common version and image probes, Codex isolation help
and Unix native Codex version and help checks use
the [approved environment allowlist](../superpowers/specs/2026-11-07-probe-process-ownership-design.md#common-detection-environment).
OpenCode exact resume adds only the path settings listed in that contract.
Keep login environments scoped to their callers.

The operation budget stays three seconds, with at most one second of cleanup
settlement inside its remaining time. Sixty-four active or pending-reap owners
per sidecar bound admission; saturation fails unavailable without queuing or
retry. Drop requests cleanup even when the caller is never polled again, and
sidecar shutdown closes admission before a bounded cleanup drain. Ownership or
cleanup failure cannot establish capability evidence. A detached Unix session
or brokered external process can escape this native set; production never chases
it by process name or stale PID. This is ordinary native cleanup, not host
confinement or immediate physical-exit proof. See the
[approved contract](../superpowers/specs/2026-11-07-probe-process-ownership-design.md).
Published installers may predate these source changes.

### Coding tool account quota

Settings quota reads support enabled built-in `codex` (command `codex`),
`antigravity` (command `agy`), `copilot` (command `copilot`), and `claude-code`
(command `claude`) configurations.

For Codex on Unix and Windows, the adapter uses the [Codex App Server account protocol](https://learn.chatgpt.com/docs/app-server#6-rate-limits-chatgpt)
against the installed `codex` executable (resolved to an absolute path before
changing to the private temporary directory) without pinning an exact CLI
version or rejecting script/npm wrappers, relying on the pre/post executable
identity check and strict read-only protocol validation.
It compares the scope reported by `account/read` and `accountSession/list`
on both sides of `account/rateLimits/read`, with token refresh and workspace
metadata refresh flags off. The rate-limit reply must also identify the same
billing account. A missing or different account ID produces an unavailable
reading, including replies from custom usage endpoints that omit that field.
Requests to sign in, switch accounts, start a thread, or consume a reset are
outside the exchange. Unsupported account types, unverified billing routes,
account changes, malformed responses and unknown quota failures produce an
unavailable reading. The scoped stale exception below applies only to a
verified internal error. The operation uses a private temporary working directory, bounded stdio, and the
existing owned Codex process cleanup on Unix. On Windows the quota exchange
uses overlapped stdio pipes and a private kill-on-close Job assigned before
resuming the child. The Job is terminated after success, timeout, failure, or
cancellation. Account and protocol validation are identical on both platforms.

For Antigravity CLI, the adapter runs `agy usage --json` in a private temporary
working directory via `probe_process` with bounded output (512 KiB) and an
18-second timeout. It validates `status == "SUCCESS"`, `command.name == "usage"`,
group names, `remaining_fraction` in `[0.0, 1.0]`, window duration strings, and
optional RFC 3339 reset timestamps. Failed commands, malformed payloads, or
missing buckets produce an unavailable reading. No account identifiers or raw
CLI responses are retained.

For GitHub Copilot CLI on Unix and Windows, the adapter spawns `copilot --headless --stdio
--log-level none --log-dir <tmpdir> --no-auto-update` in a private temporary
working directory with `XDG_CACHE_HOME` redirected into that directory and
ambient token environment variables cleared (retaining `HOME`, `PATH`,
`TMPDIR`, and the Windows profile, temporary-directory and OS/path variables
needed for native executable launch and stored sign-in), using bounded
`Content-Length` JSON-RPC framing (512 KiB / 32 frames / 18-second timeout),
pre/post executable identity checks, and invocation-owned
cleanup (process group on Unix or suspended-child Job on Windows). When
`account.list` is supported, it accepts either the direct account array
(observed on Copilot CLI 1.0.54) or the wrapped `accounts` array and
requires a single native `github.com` account before and after `account.getQuota({ accountId })`; when
`account.list` returns `-32601` (method not found), it calls
`account.getQuota({})` directly against the native stored sign-in. Unlimited
entitlements are surfaced with `unlimited: true`; counted snapshots validate
`remainingPercentage` in `[0.0, 100.0]` and optional RFC 3339 `resetDate`. No
raw account identifiers, tokens, or raw RPC responses are retained.

**Verified stale readings (Codex and modern Copilot only).** The existing
read-only account checks also run after a well-formed quota RPC internal
error (`-32603`; Copilot also requires a JSON-RPC 2.0 error envelope). No other error, malformed response, missing account or
legacy unscoped Copilot read qualifies. The same account must be verified
before and after the failed read; Codex account-change notifications reject
the result. The sidecar retains at most one reading per eligible tool, with
its original observation timestamp and an opaque comparison key derived
using a process-random secret from the provider-specific account scope and
the checked executable identity. It does not retain raw account IDs,
credentials or responses, serialize the key, or log it. The cache is bounded
to the last workspace adoption/configuration scope and the sidecar process
lifetime; it is dropped on mismatched scope, unknown account, cancellation,
or probe conflict. No new persistence, provider destinations or sign-in
operations are introduced. The Settings panel never reconstructs a stale
reading from a null result or shows stale data after a failed transport or
remount; it requires the exact reading already displayed in that panel.
Antigravity, unscoped Copilot and the existing Claude status-line path do
not gain stale retention because they cannot establish this account proof.

For Claude Code, which exposes no non-interactive quota CLI, the Claude
integration installer adds an owned `statusLine` command to
`.claude/settings.local.json` whenever `.claude/settings.local.json` itself
does not already define a foreign `statusLine`. During active Claude turns, the
reporter forwards only validated `rate_limits` (`five_hour` and `seven_day`
`used_percentage` in `[0.0, 100.0]` and optional `resets_at`) to
`POST /sessions/:id/rate-limits` (4 KiB cap, authenticated by
`ORKWORKS_REPORT_TOKEN`), then dynamically resolves and delegates the verbatim
stdin payload to any lower-precedence user-configured `statusLine` command in
project `.claude/settings.json` or user
`${CLAUDE_CONFIG_DIR:-~/.claude}/settings.json` (with `ORKWORKS_REPORT_TOKEN`
and `ORKWORKS_PROMPT_HOOK_GENERATION` stripped and an
`ORKWORKS_STATUSLINE_CHAINING=1` recursion guard). A custom `statusLine`
configured directly in `.claude/settings.local.json` is still preserved
untouched. The sidecar accepts enabled built-in `claude-code` configured with
either `"claude"` or an absolute executable path override, retains the latest
validated snapshot in memory and in private workspace metadata
(`<workspace_metadata_root>/claude-quota.json`, written atomically through
`HeldDir` with `0600` owner-only mode on Unix and a 4 KiB read cap), bound to
the active workspace and a SHA-256 digest of the configured launch command
(never the raw path). Each live `claude-code` `SessionRuntime` captures the
SHA-256 digest of its launched or resumed executable, and
`POST /sessions/:id/rate-limits` rejects (`409 Conflict`) reports from closed
or unbound sessions or from sessions whose launch-time digest no longer
matches the current `claude-code` command. On `POST /harnesses/usage/refresh`,
the sidecar reloads
a matching persisted snapshot on cold start, filters out expired windows
(`resetsAt <= now`, or elapsed >= window duration when `resetsAt` is absent),
and removes the file once all windows expire. No prompts, transcripts, account
identifiers, or raw payloads are retained.

### OpenCode server isolation

OpenCode 2.2.5's installed `--help` advertises `--standalone` for a private
server. On 2026-11-02 the shared `serve --service` process had none of
`ORKWORKS_SESSION_ID`, `ORKWORKS_PORT`, or `ORKWORKS_REPORT_TOKEN`, although
its log showed the reporter loading. Both of that day's OrkWorks OpenCode
records had no captured native ID. Plugins run in the server, as described
in the [server plugin reference](https://opencode.ai/v2/docs/build/plugins/server).

The built-in launch and all resume templates now include `--standalone` so
the private server inherits the owning launch's reporting environment.
Existing exact `--session` and explicitly selected latest `--continue`
arguments remain intact. This is source command/capability evidence, not a
live end-to-end qualification of every version/platform or a published-installer
claim. Existing sessions must be relaunched through the updated source;
records without captured identity cannot be repaired by guessing a native ID.
Custom or explicitly overridden command arrays retain their chosen arguments.

### Resume identity delivery and availability

Source safeguards from #1340 retry OpenCode identity delivery up to three times
for transport errors, 429 and server failures. Each request has a two-second
deadline; reporter cleanup cancels it. Failed capture remains pending for later
matching-session events. Attention is withheld until identity delivery succeeds;
permanent HTTP rejection does not receive an immediate retry. These changes
require normal Settings reconciliation of the owned reporter and a new launch.

Claude identity registration retains bearer, launch-generation, harness and
active-runtime checks. A valid report for a Claude runtime still in `creating`
returns 503 without binding identity or changing attention. Both reporter platforms
retry `SessionStart` identity transport failures/503 up to three times, with
two-second requests and short delays. Rejected authority and ended runtimes keep
their existing rejection. Exhausting the retry budget leaves identity unknown;
a later ordinary hook can still capture it. This is bounded startup recovery,
not durable delivery through an indefinite sidecar outage.

Exact OpenCode resume now asks the configured executable for `debug paths db`
with the discovery environment plus [named OpenCode and XDG paths](../superpowers/specs/2026-11-07-probe-process-ownership-design.md#authority-and-caller-compatibility).
Retain the command working directory, three-second deadline and 8 KiB per output
stream. Never retry with the parent environment. The [documented path selector](https://opencode.ai/v2/docs/cli/#paths)
respects channel and `OPENCODE_DB`, does not start a server and does not open the
database. Read-only inspection on installed OpenCode 2.2.5/macOS arm64 found
`session_v2` with a `TEXT` primary-key `id`. The source checks that table/key shape
and exact ID using a read-only connection with a 100 ms busy timeout. Missing,
unreadable, corrupt, in-memory or unsupported stores reject launch; legacy-only
`session` rows do not prove V2 availability. Remote/custom resume argument shapes
cannot be verified by this local probe and fail explicitly. Normal list polling
does not run this executable probe; explicit resume revalidates the target after it.

This is bounded native availability evidence, not an OrkWorks SQLite migration
or a live resume qualification on every tool version/platform. The native CLI
still creates missing IDs, so an independent deletion after the preflight check
remains a native-store race; this change does not own a native deletion lock or issue SQL writes.
No historical IDs are inferred and no live session is restarted or resumed.
Read-only here means no SQL writes or native conversation-data changes. SQLite
may create/use its normal WAL coordination files; this is not a promise of zero
filesystem or shared-memory activity. Immutable mode is unsuitable for a native
store that another OpenCode process may still change.

OpenCode pending-form recovery ([#2045](https://github.com/Rambolarsen/orkworks/issues/2045))
feature-probes the plugin's `session.context` API. After a later recognized work,
turn-end or resolution event, the captured form's native question ownership must
match a completed question tool in the exact session's context before it clears.
Unknown forms, permission and legacy-question waits, missing/mismatched/running
tools, malformed/failed reads, absent APIs and cleanup preserve waiting.
Reads have a two-second deadline and at most one outstanding call; there is no
polling or terminal-text inference. Official 2.4.1 plugin/client/schema packages
and installed macOS arm64 source establish this narrow contract, not installed
end-to-end qualification. The plugin adapter does not expose the general
client's pending-form API. See the [recovery contract](../superpowers/specs/2026-09-26-opencode-prompt-attention-design.md#native-pending-form-recovery-2045).

### Terminal launch color hints

[ADR 0127](../adr/0127-runtime-terminal-launch-color.md) defines an optional
launch hint for a verified reader. A runtime that accepts it gets
`COLORFGBG=0;15` for light or `15;0` for dark, and its first replay marker
carries the same mode. Production qualification is empty. A Shell fixture
exercises the transport. Production eligibility requires exact executable,
version, platform, launcher, theme compatibility and live readability evidence.
Other launches retain the inherited environment and the manual terminal
appearance setting. The [color detection design](../superpowers/specs/2026-11-30-terminal-color-detection-design.md)
records the qualification gates.

### Managed terminal color replies

[ADR 0128](../adr/0128-live-pty-color-reply-ownership.md) gives the live PTY
driver authority over fixed OSC 10 and 11 replies in a qualified runtime.
The test-only Unix Shell fixture exercises a fresh query before attachment
and authenticated replies while attached in light and dark modes.
Attachment replay forwards the original bytes. In the forced-eviction
fixture, the sidecar reconstructs the checkpoint and recovers the retained
query without sending another reply. Native Electron applies the checkpoint
and forwards human input without sending a renderer reply. A legacy replay
marker that carries a color mode without a managed palette leaves the renderer
responsible for the replies. The native Electron fixture checks both OSC 10
and OSC 11 reply bytes for the bound dark mode. The authenticated Unix
Shell fixture confirms that a client can answer the original OSC 11 query
with its own palette bytes on both legacy paths, with or without a bound
launch hint. Color changes,
uncertainty about raw input, loss of the reader, and stop or exit prevent a
pending reply from being sent. The native exit fixture keeps the raw PTY open
after its Shell child exits and checks that the observed exit blocks the
pending reply while the PTY still accepts writes. Production harness
qualification is empty.

The 2026-12-02 [controlled Codex trial](../superpowers/specs/2026-11-30-terminal-color-detection-design.md#controlled-codex-trial-results)
used CLI 0.172.0 on macOS arm64 with `--no-daemon` and a loopback-only synthetic
provider. Across 11 startup/resume comparisons, the full OSC pair selected
syntax colors independently of `COLORFGBG`, while incomplete replies and
fixed themes retained dark syntax. Matching light code reached only 3.14:1
minimum contrast; manual and fixed-theme light controls reached 1.36:1.
The isolated `/diff` command failed, so diff readability and the conditional
embedded reattachment trial remain unverified. Codex remains unqualified;
production automatic light switching is not enabled by this evidence.

### Codex terminal status

The sidecar reads live OSC 7501 frames for Codex sessions (ADR 0093). Once a
runtime emits a valid Codex state, its terminal status replaces hook attention;
the hook mappings below then apply only to legacy non-emitting runtimes.
Working, blocked permission/question/auth, idle/done and error map to Working,
Needs You, Idle and Failed. Clear/unknown withdraws only this source's own
attention. Blocked `kind=permission` and `kind=question` additionally project
live-only `attentionReason` (`"approval"` / `"question"`), while `kind=auth` and
legacy non-OSC Codex hooks retain generic Needs You. The bounded parser supports
chunked ST/BEL frames and ignores foreign/malformed output. It does not consume
replayed history.

This is best-effort UI evidence at `backend_inference` priority with
`codex_terminal` origin. Explicit user/agent attention is never overwritten;
Peon summaries continue without competing attention inference. Silence does not
clear a wait. Input waits for the next UI status rather than guessing a clear.
No hook reinstall, configuration, native observer or API-only marker is needed.
See the [approved design](../superpowers/specs/2026-10-25-codex-automatic-approval-signal-design.md)
for the live evidence and accepted missed/spoofed-frame limitations.

#### Codex attention outcome and verification

**Outcome B for current Codex attention.** The input is structured runtime
output from the displayed Codex UI. The original decision matrix places
structured-output parsing in the harness integration. ADR 0093 accepts the
bounded, live sidecar reader for this specific signal. A blocked frame is
best-effort display evidence and can be missed or spoofed.
[Shared decision matrix](../superpowers/specs/2026-07-03-multi-harness-attention-adapters-design.md#harness-decision-matrix)
· [ADR 0093](../adr/0093-codex-terminal-program-status.md)

The legacy `PermissionRequest` hook signals an approval request before it is
decided. Automatic review can resolve it without showing a prompt.
[Codex hooks reference](https://learn.chatgpt.com/docs/hooks#permissionrequest)

The table records existing sidecar fixtures from commit
`843415ce573bf344182489e00bdf24ec67b850ab`. The accepted design also records
an earlier human-run trial on Codex 0.164.0 for macOS arm64.
[Native trial evidence](../superpowers/specs/2026-10-25-codex-automatic-approval-signal-design.md#evidence-and-limits)

| Criterion | Evidence |
| --- | --- |
| Prompt and resolution | The terminal trace projects permission and question waits as Needs You with live reasons. It follows subsequent Working, Done and Clear frames. The simulated automatic trace goes from Working to Done without a wait. The legacy hook fixture checks the transition from `waiting_for_input` to `idle` on Stop. [Terminal trace](https://github.com/Rambolarsen/orkworks/blob/843415ce573bf344182489e00bdf24ec67b850ab/crates/orkworksd/src/session_application.rs#L13842) · [Legacy fixture](https://github.com/Rambolarsen/orkworks/blob/843415ce573bf344182489e00bdf24ec67b850ab/crates/orkworksd/src/http/session_handlers.rs#L6045) |
| Metadata priority | Terminal status preserves explicit user and agent attention in both live and persisted metadata. A recognized frame supersedes legacy hook attention for that runtime. Peon can still update summaries. [Explicit-source fixture](https://github.com/Rambolarsen/orkworks/blob/843415ce573bf344182489e00bdf24ec67b850ab/crates/orkworksd/src/session_application.rs#L13899) · [Peon fixture](https://github.com/Rambolarsen/orkworks/blob/843415ce573bf344182489e00bdf24ec67b850ab/crates/orkworksd/src/session_application.rs#L14244) |
| Staleness | The shared age rule protects ordinary agent-tier attention at 15 seconds and allows Peon to overwrite it at 16. The matching-hook policy preserves a 60-second-old wait while the hook owns the same tuple. An observation older than accepted terminal input leaves persisted status, live attention and the pending input buffer intact. [Source-priority test](https://github.com/Rambolarsen/orkworks/blob/843415ce573bf344182489e00bdf24ec67b850ab/crates/orkworksd/src/metadata.rs#L5867) · [Matching-hook policy test](https://github.com/Rambolarsen/orkworks/blob/843415ce573bf344182489e00bdf24ec67b850ab/crates/orkworksd/src/metadata.rs#L5987) · [Attention route fixture](https://github.com/Rambolarsen/orkworks/blob/843415ce573bf344182489e00bdf24ec67b850ab/crates/orkworksd/src/http/session_handlers.rs#L5789) |
| Ended sessions and late delivery | The late-hook fixture ignores a delayed permission report after terminal status activates, including after Clear. Terminal status rejects a dead runtime and a mismatched generation. Legacy hook merges require alive persisted metadata and a live session handle. The no-handle fixture confirms that a late report leaves saved status intact even when the saved lifecycle still says alive. [Late hook](https://github.com/Rambolarsen/orkworks/blob/843415ce573bf344182489e00bdf24ec67b850ab/crates/orkworksd/src/session_application.rs#L14005) · [Dead runtime](https://github.com/Rambolarsen/orkworks/blob/843415ce573bf344182489e00bdf24ec67b850ab/crates/orkworksd/src/session_application.rs#L14208) · [Generation check](https://github.com/Rambolarsen/orkworks/blob/843415ce573bf344182489e00bdf24ec67b850ab/crates/orkworksd/src/session_application.rs#L13842) · [No-handle fixture](https://github.com/Rambolarsen/orkworks/blob/843415ce573bf344182489e00bdf24ec67b850ab/crates/orkworksd/src/session_application.rs#L14602) |

The legacy automatic-review gap and queued-question coverage remain tracked in
[#690](https://github.com/Rambolarsen/orkworks/issues/690) and
[#632](https://github.com/Rambolarsen/orkworks/issues/632).

### Antigravity terminal status

Current source enables a separate Antigravity OSC 7501 profile for stable
**CLI releases `>= 1.5.16` on macOS arm64**, using the shared bounded live-PTY parser
(and projecting the same live-only `attentionReason` `"approval"` / `"question"` values for
blocked `kind=permission` / `kind=question`, while keeping `kind=auth` generic).
The owner accepted narrowed coverage for 1.5.16/1.5.17 on 2026-11-26, 1.5.18
on 2026-11-27, and inheritance across compatible stable upgrades `>= 1.5.16` on
2026-12-06 ([#3050](https://github.com/Rambolarsen/orkworks/issues/3050)). The [native evidence and acceptance record](../validation/antigravity-native-status.md#owner-accepted-1518-source-activation-2026-11-27)
retains question answering/cancellation, explicit native No rejection and one
independently witnessed automatic command without a permission/question block
for 1.5.16–1.5.18. Rejection trials used strict session-only permissions;
automatic trials retained existing native policy. These are agent-operated
trials, not human-operated confirmation or published-installer qualification.
Separate source-built desktop checks establish 1.5.17 startup permission and
1.5.17/1.5.18 question attention/clearing, [1.5.18 question cancellation](../validation/antigravity-native-status.md#source-build-desktop-1518-question-cancellation-2026-11-27),
plus [1.5.18 command-permission
attention and clearing after explicit rejection](../validation/antigravity-native-status.md#source-build-desktop-1518-command-rejection-2026-11-27). In native terminal qualification,
both 1.5.17 and 1.5.18 root exits were confirmed; the 1.5.16 rejection collector left root
cleanup unconfirmed as documented. All-descendant cleanup remains unproven.
This limited admission does not claim per-release live qualification beyond 1.5.18,
full qualification, or a published-installer update. Versions below 1.5.16,
prereleases, build-tagged versions, custom routes, and other platforms remain
outside the source profile.

The launch check admits only built-in command templates, exact resume
(`--conversation=<id>`), built-in `--continue` (`latest_cwd`) resume
([#3077](https://github.com/Rambolarsen/orkworks/issues/3077); verified on a
1.5.25 macOS arm64 source-built sidecar with Peon disabled in the
[continue-resume validation check](../validation/antigravity-native-status.md#source-built-continue-resume-native-attention-check-2026-12-06),
plus rendered `Needs approval` / `Attention 1` startup-approval evidence in an
isolated source-built desktop in the
[continue-resume desktop check](../validation/antigravity-native-status.md#source-built-continue-resume-desktop-startup-approval-check-2026-12-06)
and rendered `Question` / `Attention 1` → Escape → `Working` / `Idle` /
`Attention 0` clearing in the
[continue-resume desktop question check](../validation/antigravity-native-status.md#source-built-continue-resume-desktop-question-cancellation-check-2026-12-06)),
and the source-owned initial-prompt argument. `worktree_instruction_request`
remains exact-resume-only. A canonical resolved executable and a
successful bounded version probe returning an exact `MAJOR.MINOR.PATCH` release
`>= 1.5.16` qualify fresh and resumed runtimes, then force
`AGY_CLI_OSC7501=on` and `AGY_CLI_OSC7501_MESSAGES=brief`. The diagnostic strict
permission override is never applied to production launches. Existing sessions
and user settings are not changed. Custom commands, `LatestRepo` / `None` resume
strategies, changed argv, unsupported
versions and other platforms remain legacy. No reporting capability or model
request is sent by the version probe. Synthetic executable/PTY tests exercise
successful qualification, nonzero/noisy/prerelease/timeout fallback, canonical
executable selection, forced emission and live-frame ingestion without starting
a coding tool.

The profile accepts only root `app=antigravity` states, discards `msg` without
interpretation, and rejects IDs, titles, foreign apps and unknown fields. Its
attention origin is `antigravity_terminal` at `backend_inference` priority.
The first accepted state suppresses later authenticated attention hooks for that
runtime, while identity reporting continues. A validated `PreInvocation`
newer than the session's own quota detection can still arm a recheck of
subsequent output without changing native attention. Authenticated Antigravity hooks
carry `agent` priority with `harness_hook` origin; separate agent reports retain
`direct_agent` origin. Working resolves a native wait;
idle/done and error map to Idle and Failed. Clear/unknown withdraws only this
source's own tuple. Explicit user and separate agent attention remain protected;
input, silence and replay cannot clear a wait. This is spoofable, best-effort
terminal evidence, with no permission authority. See [ADR 0120](../adr/0120-antigravity-native-terminal-attention.md).

For all Antigravity sessions, including non-emitting runtimes, Peon continues
summaries and descriptive metadata while preserving the complete attention
tuple, including Peon’s separate idle-timeout path. Existing waits are not bulk-cleared; an ordinary authorized transition
must resolve them. Non-emitting and unqualified runtimes retain their hooks’ legacy Working/Idle role.

### Prompt attention authority

Codex's source reporter also has a marker-gated API-only instruction path for
[#789](https://github.com/Rambolarsen/orkworks/issues/789). Integration reconciliation
copies `session-metadata.py` into stable reporter storage. Missing, corrupt, or
release-stale helper bytes mark the integration drifted and offer reconciliation.
Packaged and Windows-installed artifact verification require that helper. A `SessionStart` with
`ORKWORKS_SESSION_METADATA_API_VERSION=1` emits additional context instructing the
agent to bootstrap and use revisioned metadata patches, with no JSON-file fallback.
The helper performs authenticated GET, validation-only PATCH, and a same-revision
follow-up GET from its caller's execution context before each write. Host-hook execution is not the agent-context
handshake. The embedded capability and launch marker remain absent pending migration
and installed-context verification; native startup/clearing gates remain unchanged.


The owner approved a separate [non-native completion mitigation](../superpowers/specs/2026-10-23-codex-hook-completion-mitigation-design.md)
on 2026-10-23. Its dormant correlation/storage core uses immediate permission
waits and one-use exact-completion proofs with live and durable attention
ownership. No launch or relay currently calls it: coordinated producers,
actual child-context API access, complete ordered delivery and a single-root
configuration still lack installed qualification. No completion capability,
metadata launch marker or shipping row is enabled. Current hook behavior below
is unchanged; this core alone does not fix #690.

The [bounded qualification design](../superpowers/specs/2026-12-28-hook-diagnostic-expiry-design.md)
uses [ADR 0165](../adr/0165-codex-diagnostics.md). Newly launched Codex
sessions receive `ORKWORKS_CODEX_DIAGNOSTIC_PROTOCOL=1`. The marker is a
compatibility hint. The updated reporters invoke the local Python helper
after normal delivery for `PreToolUse`, `PermissionRequest` and `PostToolUse`.
Only the live session bearer can obtain a single-use ticket from
`POST /sessions/:id/codex-diagnostic-report`. Only Electron main can use
`POST /sessions/:id/codex-diagnostic-control` to check, start, inspect,
finish or dismiss the slot. The desktop checks the original frame and
workspace generation across confirmation and each request. No persistence
or export is enabled. Missing probes cannot establish complete coverage.

The #690 serial capture gate has passed; current behavior below is unchanged.
[Accepted ADR 0076](../adr/0076-codex-owned-native-approval-observer.md) and its
[written design](../superpowers/specs/2026-10-03-codex-native-approval-status-design.md)
define the approved implementation: owned native observation, a two-second
grace, and conservative resolution. The owner approved implementation on
2026-10-05. This remains unshipped: the exact version/platform compatibility
table stays empty until its production verification gates pass. Native
startup and the installed diagnostic separately remain closed until the
owned-listener contract in [#763](https://github.com/Rambolarsen/orkworks/issues/763)
proves the target before bearer delivery.

For a runtime without OSC 7501, Codex's `PermissionRequest` maps to `waiting_for_input`, with one known
exception: it also fires when `approvals_reviewer = "auto_review"` resolves the
request with no human prompt. `PreToolUse` and `PostToolUse` cannot resolve
a wait. The POSIX and PowerShell reporters leave the legacy account trace
untouched. A working session can
remain Needs You until `Stop` ([#690](https://github.com/Rambolarsen/orkworks/issues/690); amendment
in [ADR 0051](../adr/0051-codex-deterministic-attention-hooks.md)). `Stop`
marks an idle turn, and conversational questions in terminal output do not
establish a prompt. Any turn-scoped resolution stays gated on real captured payload
evidence. Peon can provide a nonprompt status, summary, phase, and diagnostics
before a validated hook executes; after activation, its descriptive fields
cannot replace hook-owned attention. The current Codex bundle has no direct
event for a queued question opening or resolving, so such prompts can be
missed; [#632](https://github.com/Rambolarsen/orkworks/issues/632) tracks that
signal gap.

OpenCode's older question and current permission events carry `id` and
`sessionID` when asked, then `requestID` and `sessionID` when replied to or
rejected (OpenCode 2 moves these fields from the V1 `properties` envelope to
`data`; verified live against 2.0.32). The reporter tracks pending question
and permission IDs separately for the captured session. `question.asked` and
`permission.asked` report `waiting_for_input`; matching `question.replied`,
`question.rejected`, and `permission.replied` report the remaining effective
state. Turn events (`session.step.started`, `session.execution.succeeded`,
`session.execution.failed`, and `session.execution.interrupted`) update
turn state without clearing an outstanding request; a shutdown interruption
(`reason === 'shutdown'`) keeps OpenCode's execution claim and is not a turn
boundary. The capture POST carries the normalized
event name `session.capture`, and the sidecar's exact event/status matrix
rejects every other pair. The reporter includes its event name,
`source: "opencode_hook"`, and the per-session `ORKWORKS_REPORT_TOKEN`; the
sidecar validates the bearer token, live session, harness, and event/status
pair before activating that session's hook authority. An installed plugin
alone does not activate it. Existing installations must reconcile the
OpenCode integration through Settings to receive the new reporter bytes —
the V1-shape file installed before OpenCode 2 stopped loading it.

OpenCode 2.2.5 replaces `question.*` with the generic form lifecycle. On
2026-11-04, the installed macOS binary's embedded schema and the
[official V2 API](https://dev.opencode.ai/v2/docs/api) agreed on
`form.created` carrying `data.form.{id, sessionID}` and `form.replied` /
`form.cancelled` carrying `data.{id, sessionID}`. The source reporter now
tracks form IDs separately from permission and older question IDs:
creation reports `waiting_for_input`; matching reply/cancellation restores
the remaining effective state. Only the nested form owner may open a form
wait, and all resolutions remain scoped to the captured native session.
This fixes the ignored form lifecycle behind
[#1364](https://github.com/Rambolarsen/orkworks/issues/1364): the affected
session had an outstanding question tool while OrkWorks retained `working`.
Schema-backed reporter tests and sidecar matrix checks cover these events;
this is not a captured live form event or end-to-end delivery qualification.
Receiving the fix requires the updated sidecar and Settings reconciliation
of the owned reporter, followed by a fresh launch or explicitly chosen
resume. Reloading a reporter cannot recover a form opened before subscription.

Before OpenCode activation, Peon may supply nonprompt status and descriptive
fields. For Codex and OpenCode, a Peon-inferred chat question cannot create
**Needs You** or prompt fields; the next Peon reconciliation also clears an
older Peon-sourced wait to unknown or a newer nonprompt status. After
activation, Peon preserves the full OpenCode attention tuple and can still
update summaries and diagnostics. OpenCode 2.3.2 uses `data.parentID` on
`session.created` to identify child sessions. The reporter ignores those
creations, including the older nested `data.info.parentID` shape, and
excludes known children from initial capture. These changes address the
observed Peon overwrite and child-session recapture in
[#1912](https://github.com/Rambolarsen/orkworks/issues/1912).
The updated sidecar and reconciled reporter apply to fresh launches. OpenCode attention coverage remains **limited**: live OpenCode
2.0.32 fixtures confirm the plugin loads and the event stream delivers
`permission.asked`/`permission.replied` payloads to the reporter, but the
recorded POSTs went to a local fixture receiver rather than a live
OrkWorks-launched sidecar session, so delivery through real launch
augmentation is not yet confirmed end to end. A lost reply or reject
may leave **Needs You** until a later recognized event, accepted input, or
session death; plugin reload cannot reconstruct requests already pending.
Before Claude Code or GitHub Copilot prompt authority activates, turn events
(Boundary: [ADR 0073](../adr/0073-other-harness-prompt-attention-authority.md))
are attention no-ops. They must not write session-wide `agent` metadata, which
would temporarily prevent Peon from writing prompt fields under the current
record-wide source-priority rule. The sidecar's existing committed-terminal-
input transition continues to clear waits independently. Peon prompt inference
remains available until an accepted, session-correlated prompt notification from
Claude's `Notification` hook or Copilot's `notification` hook arrives. Only
recognized prompt types activate authority. Before activation, recognized
nonprompt notifications do not write attention or readiness-only state. After
activation, mapped lifecycle notifications below may update or clear attention
without activating authority again. Each Claude/Copilot report must carry the
event's native ID (`session_id` or `sessionId`), the live session's report
token, and the immutable generation inherited from that session's launch
environment.
Before sending attention, the reporter
must register that ID through `POST /sessions/:id/harness-session` using the
same token and generation, with `Authorization: Bearer <ORKWORKS_REPORT_TOKEN>`
on both requests, and must stop if registration fails.
This includes the first prompt notification, so it is registered before
attention validation runs. Identity registration alone does not activate prompt
authority. The owned hook set also reports Claude `SessionStart` and Copilot
`sessionStart` solely to bind a replacement native ID after an explicit
recorded reset; those lifecycle events never write attention or activate
prompt authority by themselves. Their registration request carries the event
name and `source` in `sessionStartEvent` and `sessionStartSource`, and the
sidecar accepts only the harness-specific pair matching the recorded reset.
For a Claude clear claim, both the configured event and the payload
`hook_event_name` must equal `SessionStart`, with string `source` equal to
`clear`. The managed reporters withhold the replacement fields if
`agent_id`, `agent_type` or `reason` is present, including explicit nulls.
This conservative rule also excludes a named main agent carrying
`agent_type`. Ordinary identity registration retains its existing rules.
The absence of these fields cannot prove process ownership.

The first successful registration binds the current conversation epoch to one
native ID. A different ID can rebind only for an exact reset command declared
in the persisted harness definition: Claude `SessionStart(source=clear)` or
Copilot `sessionStart(source=new)`. Before dispatching that command to the
PTY, OrkWorks opens a single-use reservation for the current epoch. A matching
lifecycle registration for a replacement ID that arrives before the PTY write
acknowledgement is held as a candidate, along with any following reports for
that ID; it does not change the binding, epoch, prompt tuple, or attention
yet. The lifecycle registration is not reported as accepted until delivery
resolves. On successful delivery acknowledgement, OrkWorks commits the reset,
advances the epoch, retires the old ID, clears the prior prompt tuple under
the record-wide source rule, and preserves the launch generation. A queued
candidate binds the replacement ID and queued reports are checked afterward;
if there is no candidate, the committed reservation stays available for one
matching lifecycle registration. Until a replacement binding is accepted,
reports and exact-resume lookups using the old ID are rejected; the sidecar
does not fall back to the prior conversation. Failed or canceled delivery closes the
reservation, discards its candidate reports, and leaves the existing binding,
epoch, and tuple unchanged. Only one reset delivery may be pending per
session; a later exact reset supersedes an unmatched committed reservation.
[ADR 0154](../adr/0154-claude-clear.md) defines a Claude-only exception
requiring a verified prior binding, paired clear hooks and a fresh root
identity check. It remains inactive pending installed qualification.
Ordinary registration and attention reports cannot rebind; startup, resume,
fork, and unrecorded reset events cannot rebind either. Copilot's event
timestamp must be later than reservation creation, and successful delivery
acknowledgement is still required. Claude's lifecycle event has no documented
timestamp, so receipt order cannot tie a delayed report to the reset that
produced it. Copilot currently declares only bare `/clear` and `/new`;
prompt-bearing forms and `/reset` remain outside the accepted label-reset
scope in [ADR 0040](../adr/0040-harness-declared-session-label-resets.md) and
[issue #326](https://github.com/Rambolarsen/orkworks/issues/326), even though [the Copilot CLI command reference](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference) lists them as
starting new conversations. They do not authorize rebind
under this proposal; expanding support requires separate spec and
implementation review. The event/source claim does not prove root-process
origin: any same-session process with the inherited report token can spoof it
during a reservation, so this contract retains a same-session
identity-replacement risk.
Attention must match the registered native ID, token, and
launch generation against the sidecar's current conversation-epoch binding.
Missing, invalid, stale,
unregistered, or mismatched values are rejected. A recognized prompt report
makes
the live session hook-authoritative for `observed_status`/`attention`,
`needsUserInput`, `detectedQuestion`, and `suggestedOptions`. Metadata source
is record-wide, so the sidecar cannot identify provenance for each prompt
field separately; treat the four fields as one tuple. On activation or
demotion, clear the whole tuple when the record-wide source is not `user`, and
preserve the whole tuple when it is `user`. This intentionally clears any
non-user tuple, including a newer accepted direct report, because the record
does not retain per-field provenance. Source priority governs later writes; it
cannot preserve individual non-user fields during this group clear. Do not
selectively retain fields based on assumed per-field ownership.
Peon continues summaries, phase, diagnostics, and workflow evidence.
When integration reconciliation detects that an owned notification hook is
missing or drifted, it ends prompt authority, clears the prompt tuple as a unit
under the record-wide source rule above, and restores Peon/terminal fallback.
Silence alone does not prove hook loss. For Claude, the recognized prompt notifications are
`permission_prompt`, `elicitation_dialog`, and `elicitation_url_dialog`. After
authority activates, `UserPromptSubmit` marks work and clears older waits, and
Generic successful `PostToolUse` must not clear a permission wait: its
`tool_use_id` cannot be matched to `PermissionRequest`, which has no such ID.
Claude `Stop` is not a completion signal: a different configured Stop hook can
block stopping, so OrkWorks must not report `idle` or clear a wait from that
event. `idle_prompt`
may report `idle` after its documented delay but does not resolve an
outstanding elicitation. After activation, `elicitation_response` and
`elicitation_complete` clear only an unambiguous outstanding elicitation; the
notification carries no elicitation request ID, so it must not clear a
permission wait or an ambiguous parallel elicitation. These events do not
establish authority by themselves. Before authority activates, these turn
events do not write attention. `PreToolUse` fires before the tool executes and
before the permission decision, so it must not write attention or clear a
pending prompt.
The source Claude adapter now installs `UserPromptSubmit` in place of the
owned legacy `PreToolUse` attention hook. Explicit Settings reconciliation
removes only that owned legacy entry and preserves foreign hooks plus the
synchronous `PostToolUse` `Write|Edit` plan-path hook. Existing installations
need reconciliation to receive the source reporter and new submission hook;
source support does not establish updated published installers or active profiles.
Both reporters require the raw Claude `hook_event_name` to exactly match
`Notification` or `UserPromptSubmit` before sending those attention reports,
register native identity first, and omit prompt and notification message text.

Private runtime prompt kind retains a sole Claude MCP or URL elicitation.
Another unresolved prompt involving an elicitation makes it ambiguous, including
mixed permission/elicitation waits. An unambiguous matching `elicitation_response`
or `elicitation_complete` moves attention to `working`; a zero, mismatched or
ambiguous clear leaves attention unchanged. Delayed `idle_prompt` cannot clear
an elicitation. Committed input or submission clears this bounded ambiguity;
session/reset clearing uses the same private runtime kind, and reset-held prompt
reports retain it. No request ID, persisted field or public DTO was added.
POSIX reporter and route fixtures, plus a native PowerShell transport fixture,
are synthetic checks against ADR 0073 and the official hook reference. They do
not extend the recorded live or release-specific qualification; coverage stays
**feature-probed, limited** and [#643](https://github.com/Rambolarsen/orkworks/issues/643)
remains open for its outstanding evidence.

Claude's `PermissionRequest` runs before
the permission flow and does not prove that a visible prompt was shown. Its
permission notification may be delayed about six seconds and has no event
timestamp or turn ID; a late notification may reopen stale attention and
cannot be reliably rejected as stale from documented fields alone. For
Copilot, `permission_prompt` and `elicitation_dialog` are prompt events; after
authority activates, `userPromptSubmitted` marks work. Generic successful
`postToolUse` must not clear a permission wait because its payload has no
invocation ID to correlate with the prompt. `agentStop` fires before the agent
is necessarily done because a configured hook can block it and force
continuation, so it does not write idle or clear a wait. Before activation,
`userPromptSubmitted` does not write attention.
An authenticated submission before activation still advances the hook-event
ordering fence, so a delayed older prompt cannot activate a superseded wait.
The source adapter installs `notification`, `sessionStart`, and
`userPromptSubmitted`; existing installations need explicit reconciliation in
Settings to add the submission hook. Both reporter platforms register the
native identity before sending a submission's `working` report, carrying its
numeric millisecond timestamp as UTC with six fractional digits and omitting
prompt text. Copilot submission transport fixtures are synthetic matches to
the immutable Hooks reference above; they do not extend live or version
qualification. Coverage remains **feature-probed, limited**.
Background `agent_idle`, `agent_completed`, and shell-completion notifications
do not mean the root session needs the user. The first two describe background
subagents, and `agentStop` is not final when another hook forces continuation;
the documented hooks provide no safe root-turn idle signal. After
`userPromptSubmitted`, `working` may persist until another authorized status
event or session end. Reliable root-idle reporting remains a separate
signal-design gap. Copilot event timestamps order
hook reports against one another and committed terminal input; older reports
must be rejected, but raw uncommitted typing must not advance the input time
used by this stale-report check. Copilot rejects an event timestamp equal to the committed-input
boundary as well as older timestamps: millisecond source precision cannot
prove that an equal-time event followed the input. This conservative rule can
miss a genuine prompt in that millisecond. Equal timestamps between accepted
hook reports use sidecar receive order; invalid or missing timestamps cannot
update attention. In both harnesses, a missing or inactive
integration before the first prompt-notification report preserves Peon prompt
fallback; explicit disable, uninstall, or reconciliation-detected
notification-hook drift after
activation returns future inference to fallback. Accepted terminal input means
sidecar-committed work, not raw typing or unsent input.

For the proposed authority, the Claude/Copilot native-ID registration and
attention routes both validate the session report token and unrevoked launch
generation. The token authenticates the report to the OrkWorks session, not the
harness process, because child processes inherit it. A process with access to
that session environment can submit matching values, so the protocol does not
prevent same-session process spoofing or prove that the harness emitted an
event. Event acceptance also checks the allowlisted harness/event/status
mapping and exact equality between the event's native session ID and the ID
accepted through the authenticated, generation-bound harness-session route.
The sidecar issues an immutable, per-live-session generation at launch only
when the integration is enabled and its owned prompt-notification hook is
available; otherwise the variable is absent and reports are rejected. It
passes the value as `ORKWORKS_PROMPT_HOOK_GENERATION`. Hook reporters inherit
it and forward that exact value for native-ID registration and each
attention report; they capture it at invocation start and never fetch the
session's current generation while submitting. Explicit disable, uninstall,
or reconciliation-detected notification-hook drift revokes that generation
before clearing the prompt tuple under the record-wide source rule above.
Reports from the revoked generation are rejected and cannot reactivate
authority. Re-enabling does not change the environment of an
already-running harness: that session stays on Peon/terminal fallback until it
is relaunched under a new OrkWorks live session with a fresh generation. Reports
without a generation are rejected. The generation fences lifecycle races; it
does not authenticate the sending process.

Claude and Copilot mappings use the feature-probed, limited coverage described
in [#643](https://github.com/Rambolarsen/orkworks/issues/643).

Decision rule: primary schema + reproducible fixture + version/tag evidence is
verified; primary schema + fixture without version evidence is feature-probed;
a documented event without stable payload schema is limited with unknown
activation; and a target that is not local-only or already ignored/untracked is
unsupported for installation.

## New-session image delivery

[ADR 0089](../adr/0089-new-session-image-context.md) and the
[image-context contract](../../specs/session-image-context.md) gate image delivery
separately from hooks/attention. On 2026-10-23, the opt-in
`image_context::tests::qualify_installed_image_delivery` fixture used the ordinary
OrkWorks session workflow, real PTY, and installed Codex 0.163.0 on macOS arm64
(configured GPT-6.1-Sol). A two-image prompt returned the circle/rectangle colors
red, green, blue, orange in order; an image-only prompt described the red circle
and green square. Storage paths included spaces and non-ASCII characters.

On 2026-10-25, the same opt-in fixture qualified Codex 0.164.0 on macOS
arm64 with configured GPT-6.1-Sol. The two-image response identified red, green,
blue, orange in order; the image-only response described the red circle and
green square. Both used the ordinary OrkWorks PTY launch with spaces and `é`
in the storage path. The unmodified gate first rejected 0.164.0; after adding
that exact version, both fixture cases passed. Codex 0.163.0 remains qualified. See
[#1057](https://github.com/Rambolarsen/orkworks/issues/1057). This is source
qualification evidence, not a claim about published installers.

On 2026-10-30, the owner approved [#1168](https://github.com/Rambolarsen/orkworks/issues/1168)
to replace exact-version admission with compatibility evidence: on macOS arm64,
stable Codex 0.163.0 and newer are admitted when the installed executable's
successful `--help` output advertises `--image <FILE>...`. Version/help probes
are bounded to three seconds and 64 KiB per stream. The fixture evidence above
qualifies the native delivery route; it does not claim visual qualification of
each newer CLI or provider/model. Missing image support, failed help probes and
unparseable/prerelease/old versions remain disabled. CLI upgrades with the same
interface no longer need a source allowlist update.

The initial Windows x64 source route qualified native Codex 0.172.0 with fixed
local NTFS storage. It requires successful native version and image-option
probes and uses the same pinned executable for PTY launch. The sidecar retains
verified image handles through launch and reports a startup error if an
attachment is unreadable. See the [Windows qualification plan](../superpowers/plans/2026-11-26-windows-codex-image-storage.md).

On 2026-11-29, the Windows x64 source route also qualified native Antigravity
CLI `agy.exe` 1.5.20 (Gemini 4 Neon High) with fixed local NTFS storage
([#2330](https://github.com/Rambolarsen/orkworks/issues/2330)). The opt-in
`image_context::tests::qualify_installed_image_delivery` fixture ran in a
trusted workspace with separate private metadata storage containing spaces and
`é`. Antigravity read both attached PNGs directly through `read_file` without
widening permissions or prompting for approval, returned `red green blue orange`
in order for the two-image prompt, described the red circle and green square in
a single turn for the image-only prompt, and failed before launch with
`ImageAttachmentUnavailable` and no spawned PID when an attachment was
exclusively locked. The initial Windows x64 policy admitted pinned native `agy.exe` when the bounded
`--version` probe reported exactly `1.5.20` and `--help` advertised
`--prompt-interactive`. OrkWorks passes explicit local image paths inside
`--prompt-interactive=<prompt>`, disables queued PTY prompt submission, and
keeps session labels and Peon hints bound to the clean user prompt. This is
source qualification evidence, not a claim about published installers.

On 2026-12-05, owner-approved stable upgrade compatibility qualified native
Codex 0.174.0 (GPT-6.2-Sol High) and Antigravity CLI 1.5.25 (Gemini 4 Neon
High) on Windows x64 fixed local NTFS. The source policy admits stable
versions at or above the initial floors (0.172.0 and 1.5.20 respectively),
with complete single-stream tool-specific version banners and successful
separate-stream help probes, bounded to three seconds and 64 KiB per stream,
rejecting overflow. The existing storage and pinned executable checks,
Antigravity argument restrictions, and shared discovery/Start checks remain.
Codex capture confirmed ordered, byte-identical images in one initial user
turn for image-only and multi-image starts; the image-only model omission
was also observed directly outside OrkWorks. Antigravity recognized both
visual fixtures. Both refused locked images before launch. See the
[qualification record](../superpowers/plans/2026-12-05-windows-image-compatibility.md).
This is delivery compatibility, not qualification of all later versions
or proof of every model's visual interpretation or installer availability.

On 2026-12-06, the macOS arm64 source route qualified installed Antigravity
CLI `agy` 1.5.25 (Gemini 4 Neon High) using the existing private Unix
(`0700`/`0600`) bundle store ([#3044](https://github.com/Rambolarsen/orkworks/issues/3044)).
The opt-in `image_context::tests::qualify_installed_image_delivery` fixture ran
against a trusted workspace with separate private metadata storage containing
spaces and `é`. Antigravity read the attached PNGs directly through `read_file`
without widening permissions or prompting for approval, returned `red green` /
`blue orange` in order for the two-image prompt, and described the red circle
and green square in a single turn for the image-only prompt. macOS arm64 admits
installed `agy` when stock startup arguments (with optional model selection) are
configured and bounded three-second, 64 KiB per-stream probes (rejecting
overflow) report a complete single-stream stable version banner at or above
`1.5.25` and advertise `--prompt-interactive` in a single stream. OrkWorks
passes explicit local image paths inside `--prompt-interactive=<prompt>`,
disables queued PTY prompt submission, and keeps session labels and Peon hints
bound to the clean user prompt. This is source delivery compatibility evidence,
not qualification of all later releases or a claim about published installers.

Native Codex `--image` auto-submits startup content. Supplying only image argv and
then using the queued PTY text creates two turns. The qualified route passes image
paths and literal text together in argv and disables the queued prompt for that
start. No shell interpolation or permission changes are used.

Claude Code 2.1.292 previously reached its external CLAUDE.md-import approval
chooser in an untrusted temporary directory and did not qualify; the fixture
did not automate that approval. On 2026-12-06, the macOS arm64 source route
qualified installed Claude Code `claude` 2.1.332 (Sonnet 5.5, medium effort)
using the existing private Unix (`0700`/`0600`) bundle store
([#3058](https://github.com/Rambolarsen/orkworks/issues/3058)). The opt-in
`image_context::tests::qualify_installed_image_delivery` fixture ran against a
trusted workspace with separate private metadata storage containing spaces and
`é`. Claude Code read the attached PNGs directly through its `Read` tool
without widening permissions or prompting for approval, returned `Red, green,
blue, orange` in order for the two-image prompt, and described the solid red
circle and solid green square in a single turn for the image-only prompt. macOS
arm64 admits installed `claude` when stock startup arguments (with optional
model selection) are configured and bounded three-second, 64 KiB per-stream
probes (rejecting overflow) report a complete single-stream stable version
banner `MAJOR.MINOR.PATCH (Claude Code)` at or above `2.1.332` and `Usage:
claude ... [prompt]` in a single stream. OrkWorks passes explicit local image
paths inside `-- <prompt>`, disables queued PTY prompt submission, and keeps
session labels and Peon hints bound to the clean user prompt. This is source
delivery compatibility evidence, not qualification of all later releases or a
claim about published installers.

On 2027-01-01, the Windows x64 source route gained a native Claude Code
(`claude.exe`) delivery path reusing the existing fixed local NTFS private
bundle store and executable pinning built for Codex/Antigravity
([#4364](https://github.com/Rambolarsen/orkworks/issues/4364)); no new
storage/ACL/retention design was required. Admission reuses the same
`is_qualified_claude_code_version`/`has_claude_code_prompt_usage` predicates
as macOS arm64 — a complete single-stream stable version banner
`MAJOR.MINOR.PATCH (Claude Code)` at or above `2.1.332` and `Usage: claude ...
[prompt]` in a single `--help` stream on the pinned `.exe` — confirmed against
the installed `claude.exe 2.1.358` on this Windows x64 machine. OrkWorks
passes explicit local image paths inside `-- <prompt>`, disabling queued PTY
prompt submission. Live Windows x64 OrkWorks PTY qualification against
installed `claude.exe 2.1.358` (Opus 5.6, medium effort) ran in this trusted
worktree with separate private metadata storage containing spaces and `é`.
Claude Code read the attached PNGs directly through its `Read` tool without
widening permissions or prompting for approval, returned `Red, green, blue,
orange` in order for the two-image prompt, described the red circle and green
square in a single turn for the image-only prompt, and failed before launch
with `ImageAttachmentUnavailable` and no spawned PID when an attachment was
exclusively locked — matching the macOS arm64 evidence above. This is source
delivery qualification evidence, not a claim about published installers.

OpenCode 2 (`opencode v2.4.5`, GLM-5.3-Flash) was also qualified on 2026-12-06
on macOS arm64 using the existing private Unix (`0700`/`0600`) bundle store
([#3065](https://github.com/Rambolarsen/orkworks/issues/3065)). The opt-in
`image_context::tests::qualify_installed_image_delivery` fixture ran against a
trusted workspace with separate private metadata storage containing spaces and
`é`. OpenCode read the attached PNGs directly through its `read` tool without
widening permissions or prompting for approval, returned `Red, green, blue,
orange` in order for the two-image prompt, and described the red circle and
green square in a single turn for the image-only prompt. macOS arm64 admits
installed `opencode` when stock startup arguments (`--standalone` and/or
`--model {model}`) are configured and bounded three-second, 64 KiB per-stream
probes (rejecting overflow) report a complete single-stream stable version
banner `opencode vMAJOR.MINOR.PATCH` at or above `2.4.5` and advertise
`--prompt` in a single stream. OrkWorks passes explicit local image paths
inside `--prompt=<prompt>`, disables queued PTY prompt submission, and keeps
session labels and Peon hints bound to the clean user prompt. This is source
delivery compatibility evidence, not qualification of all later releases or a
claim about published installers.

On 2026-12-06, live macOS arm64 PTY qualification of GitHub Copilot CLI
(`copilot` 1.0.90 with `GPT-6 Luna` using plain paths inside
`--interactive=<prompt>`, and `copilot` 1.0.121 with `MAI Code 2 Flash` using
`@"path"` inside `--interactive=<prompt>`) did not qualify
([#3071](https://github.com/Rambolarsen/orkworks/issues/3071)): in both cases
Copilot stopped at its interactive `Allow path access` approval chooser for the
private `0700`/`0600` `session-images` file outside the workspace. Per
[ADR 0089](../adr/0089-new-session-image-context.md) and the
[image-context contract](../../specs/session-image-context.md), OrkWorks does
not automate approval dialogs, pass `--allow-all-paths`, pass `--add-dir`
(which widens directory access and loads `.github/skills`/`.github/agents` as
trusted configuration), or use Copilot's non-interactive `--attachment` flag
for interactive sessions.

Copilot, custom tools and platforms outside the qualified profiles remain
unsupported for new-session image context. Existing text-only startup is
unchanged. A capability response or synthetic argv test alone cannot qualify
another delivery route.

## Ordinary storage reporting preparation

The source helper separately accepts
`ORKWORKS_SESSION_STORAGE_PROTOCOL=sidecar-v1`, using the same authenticated
revisioned API bootstrap without the native metadata marker. Unknown ordinary
versions fail before reporting rather than downgrading. Parent launch environment
filtering strips this marker case-insensitively. A launch sets it only for the
built-in Codex tool, in a SQLite workspace, when the installed reporter and helper
match the running build byte for byte. Otherwise the launch goes on without explicit
reports, and the existing workspace hook notice shows the missing or outdated hook.
SQLite workspaces exist only in builds with the `sqlite-activation` feature.
Codex SessionStart source reporters select API-only helper context when the
ordinary marker is present. Other tool/installed/sandbox profiles remain subject
to their own qualification; HTTP hook reporting alone does not qualify general
agent metadata writes. See the [compatibility evidence](../validation/session-storage-producers.md).

This changes neither installed helpers nor #789/native eligibility. General bootstrap/get/patch still require an
explicit already-authorized relay when direct access is unavailable; the automatic
managed-relay exception remains worktree-only.

## Explicit metadata helper proxy

The accepted [ordinary-session storage contract](../../specs/session-storage.md)
requires independently qualified mediated writers before format-2 activation.
Producer work in #1242 must not reuse #789's gated native eligibility marker as
ordinary-storage qualification; current native gates remain closed. The
[delivery plan](../superpowers/plans/2026-11-01-sqlite-session-storage.md) records
the transition. No installed producer or migration is qualified by this approval.

The source `session-metadata.py` supports an explicit trusted HTTP relay for
bootstrap/get/patch, for example `python3 <helper> bootstrap --http-proxy
http://127.0.0.1:<proxy-port>`. The argument follows the command. The proxy is
trusted with the bearer capability; a loopback address alone is not identity
proof. Select the actual owner-authorized sandbox-managed proxy, rather than
silently adopting ambient proxy variables. The helper accepts only literal
IPv4 loopback HTTP URLs with an explicit valid port and optional trailing slash.
It pins the origin to the inherited sidecar port and session metadata route.
Redirects, failed proxies and invalid responses never trigger direct/file
fallback. Omit the option for unchanged direct access; ambient proxy variables
remain ignored. Automatic bootstrap callers do not select this option yet.

For the narrow `worktree` command, the owner-approved 2026-10-31 transport
amendment qualifies Codex's runtime-injected `HTTP_PROXY` only when
`CODEX_NETWORK_PROXY_ACTIVE=1`. The URL must pass the same strict loopback
grammar; a present lowercase `http_proxy` must match uppercase exactly. Missing,
invalid or ambiguous managed URLs fail before any request. Unmarked ambient
settings remain ignored, explicit `--http-proxy` takes precedence, and a selected
relay failure never falls back to direct access. These inherited runtime inputs
are trusted environment provenance, not proof against environment replacement.
This does not activate automatic routing for bootstrap/get/patch.

This is source helper support under the [approved proxy design](../superpowers/specs/2026-10-24-sandbox-metadata-proxy-design.md).
Installed distributions must receive the updated helper through normal Settings
reconciliation before this syntax is available there. API-only launch markers,
producer qualification, native clearing and completion rollout remain separately
gated; a successful explicit bootstrap does not upgrade an existing session.

## Ordered completion transport preparation

The [approved ordered relay design](../superpowers/specs/2026-10-24-ordered-completion-relay-design.md)
adds a dormant POSIX queue and standalone source publisher. Sender sequence and
acknowledgement are stored atomically under one retained lock, with bounded
pending storage and per-writer in-flight markers. Corruption, unknown identity,
gaps, failure or lost consumer fences disable assistance. Legacy identity and
approval mailboxes keep their existing behavior. No normal reporter invocation,
stable installed-asset entry, source capability, launch marker or qualification
row uses this path. Native callback completeness and effective launch/producer
qualification remain independent gates; local queue tests cannot prove them.

## Native application opening

The owner approved #1015 on 2026-10-24: the selected-session top-bar **Open in…**
menu opens the same local conversation in its corresponding desktop application.
It never starts a new conversation or falls back to the latest one.

- Codex uses `codex://threads/<native-session-uuid>`, documented in
  [ChatGPT commands](https://learn.chatgpt.com/docs/reference/commands).
  ChatGPT retains the `codex` scheme for compatibility.
- Claude Code uses `claude --desktop --resume <native-session-uuid>` from the
  session directory, documented in
  [Coming from the CLI](https://code.claude.com/docs/en/desktop#coming-from-the-cli).
  This requires Claude Code 2.1.285+, macOS or x64 Windows, subscription login
  and Claude Desktop. A running terminal/background session cannot be moved.
  The menu requires a dead local session and never silently ends one.

Installed capability inspection on 2026-10-24 found Claude Code 2.1.308 with
`--desktop` and `--resume` in its help, and the installed ChatGPT and Claude
applications registering `codex` and `claude` respectively. This is capability
evidence, not a live transfer test or a claim about published OrkWorks installers.
Authentication, missing native transcripts and app-specific refusal remain
launch-time errors. Other coding tools and custom/overridden definitions have no qualified native
destination in this first slice.

The renderer supplies a session ID and expected canonical workspace identity only. Electron
reloads the session and resolved coding-tool definition from the current sidecar,
checks exact native UUID identity, validates the directory and supported platform,
and probes the configured Claude command for `--desktop` support. Native commands
use fixed argv, bounded output/time, and an environment stripped
of OrkWorks capabilities. Generation cancellation prevents stale workspace work
from opening an app. No general URL or command execution capability is exposed;
ordinary external/terminal links retain their HTTP(S)-only policy.

On Unix the configured executable is called directly. Windows uses the absolute
OS command interpreter to support native executables and npm `.cmd`/`.bat`
shims, following [Node's Windows process contract](https://nodejs.org/api/child_process.html#spawning-bat-and-cmd-files-on-windows).
Only the literal `claude --help` or `claude --desktop --resume <validated-uuid>`
command is admitted: no path, custom flag, prompt or renderer text is interpolated.
AutoRun and delayed expansion are disabled. `NoDefaultCurrentDirectoryInExePath`
excludes implicit current-directory command lookup, following the
[Windows command-search contract](https://learn.microsoft.com/en-us/windows/win32/api/processenv/nf-processenv-needcurrentdirectoryforexepathw).
The renderer has no shell API.

### Project-folder opening

The owner-requested #1601 extension adds Visual Studio Code to the same menu.
It opens the selected session's current `worktreeBinding.root`, or `cwd` when
there is no binding, independently of native identity and lifecycle. The entry
is shown only when the OS reports a registered `vscode` application handler;
invalid/missing directories leave an installed destination disabled with a reason.
The neutral Open in… trigger and destination entries have icons.

The existing workspace-bound bridge accepts only a fixed destination selector
(`native` or `vscode`), never renderer-provided paths, commands or URLs. Electron
loads the authoritative session, validates an absolute existing directory and
rechecks the selected directory after capability inspection before dispatch.
Generation cancellation remains binding. VS Code uses the documented
[project URL](https://code.visualstudio.com/docs/configure/command-line#_opening-vs-code-with-urls)
with path segments encoded and a trailing slash, without query parameters,
commands, shell execution or conversation transfer. Windows local drive paths
are supported; network share paths are unavailable in this slice. Installation
inspection is capability evidence, not a live opening test or installer claim.

## Explicit task-worktree helper

Codex and Claude Code `SessionStart`, and Copilot `sessionStart`, supply scoped
task-worktree reporting instructions when the existing session capability is
available. Claude/Codex use `hookSpecificOutput.additionalContext`; Copilot uses
root `additionalContext`. Only Codex may combine the separately gated general
metadata instructions. The native Windows reporter resolves a nonempty
`python.exe` application and skips context generation if none is available,
without changing lifecycle reporting. It does not launch the WindowsApps
`python3.exe` alias. The generated worktree and metadata commands name
`python.exe` on Windows and retain `python3` on POSIX. They still run in the
actual agent tool context; a working interpreter is required there. See the
[qualification evidence](../validation/harness-workspace-signals.md)
for live delivery, platform fixtures and unverified native signals. `session-metadata.py worktree PATH`
(or `worktree --clear`) runs from the actual agent context and sends only a
revisioned worktree patch. Its optional explicit HTTP proxy has the same transport
restrictions as the general helper. The generated context includes the explicit
proxy invocation for an already owner-authorized sandbox-managed relay. Select
that verified relay in the actual tool context; a direct socket can return EPERM
in a proxy-enforced sandbox even when networking is enabled. Ambient proxy
variables or a loopback address alone do not establish relay trust. If no
authorized route is available, report the missing binding; do not change sandbox
policy or substitute metadata-file writes. General bootstrap/get/patch/instructions
retain the API-only marker gate; a marked Codex SessionStart combines both
contexts in one response. Stable helper reconciliation still owns installed bytes.
This is cooperative reporting, not automatic worktree discovery, and does not
relax any #789/native/completion gate. See [ADR 0094](../adr/0094-explicit-session-worktree-binding.md).

### Launch-scoped instruction delivery (qualified source)

Owner approval on 2026-11-05 covers the [concrete design](../superpowers/specs/2026-11-04-launch-scoped-worktree-instructions-design.md).
A private launch selector admits only source-owned OpenCode commands with current
owned assets and qualified 2.2.5/macOS arm64 evidence. Its context hook checks the
selected ID and absent parent through exact native read-back, then renders the
shared narrow helper with fixed argv and bounded time/output. The reporter
checks for the session ID, port and report token before selection. It passes
only the executable search path (when set) and three constant presence markers
to the pinned text renderer. Recheck this assumption whenever the helper pin
changes. Event reporting and later worktree commands use their own original
session environment. New-launch argv
and env select the same OS-random ID; exact resume preserves its requested argv;
latest/custom/unqualified launches remain unscoped. Inherited selector names
are stripped case-insensitively. Legacy identity/attention capture, public APIs,
durable metadata and Git fallback contracts remain unchanged. The separately
owner-authorized actual-source fixture passed on 2026-11-05;
source preparation is enabled for this qualified profile. See the
[qualification record](../validation/harness-workspace-signals.md#actual-source-native-qualification-2026-11-05).
Source changes alone do not update installed assets or existing session environments.
