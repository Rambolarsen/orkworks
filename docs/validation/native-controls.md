---
type: Validation Evidence
title: Native delegation controls
description: Check whether Codex and Claude hooks or SDKs can authorize and recover one read-only research assignment.
tags: [taskmaster, codex, claude, validation]
status: stable
---

# Native delegation controls

Both integrations lack evidence for [native research](../adr/0163-native-delegation.md).
Propose an ordinary session before review, subject to its own checks.
If a reviewed native route loses evidence, stop for review. After an uncertain
dispatch, hold the slot until reconciliation proves no start or confirms termination.
The [selection rules](../../specs/taskmaster.md#research-execution-strategy)
also require read isolation and resource limits. These checks leave both open.

## Adapter qualification

On 2026-12-28, both integrations stopped at the first check in
[ADR 0168](../adr/0168-native-research-adapter.md#qualification-order).
This review compared source and existing evidence. It launched no harness
and read no session history.

| Integration | Can Taskmaster prevent every unauthorized start? | Can it recover the exact assignment after losing the start reply? |
| --- | --- | --- |
| Codex 0.180.0 | Unverified. A missing registration can let a request through. | A recorded call can identify a child. The child can start before that record appears. |
| Claude Code 2.1.352 on Apple silicon | The OrkWorks job bundle observes starts without authorizing them. | The report identifies an agent under a parent generation. It lacks the assignment reference. |

### Codex can accept work before publishing a reply

The [hook trials](native-approval.md#what-can-enforce-approval-without-a-hook)
leave approval unresolved. Separately, the pinned [spawn contract](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/agent/api.rs#L62-L71)
allows an accepted child to survive caller cancellation. Codex
[admits the initial input](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/agent/control/spawn.rs#L1011-L1044)
before the caller publishes the result.

A [v1 spawn item](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/tools/handlers/multi_agents/spawn.rs#L108-L125)
starts with an empty receiver list. A [later item](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/tools/handlers/multi_agents/spawn.rs#L192-L221)
can pair the call with the new thread. The [v2 handler](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/tools/handlers/multi_agents_v2/spawn.rs#L130-L182)
emits child activity after spawn returns. A caller with the parent thread
and call ID could correlate a [recorded item](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/app-server-protocol/src/protocol/v2/item.rs#L482-L514).
If publication fails after input acceptance, that link can be missing.
[Listing descendants](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/app-server-protocol/src/protocol/v2/thread.rs#L1609-L1624)
establishes ancestry, which can include several assignments.

The [Rust host reservation](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/agent/host/types.rs#L45-L59)
assigns startup serialization and retry deduplication to the embedding
host. It does not supply those guarantees to the installed CLI integration.
No reviewed interface proved that a missing record meant zero work.

### Claude reports cannot identify an approved attempt

The [OrkWorks bundle](https://github.com/Rambolarsen/orkworks/blob/7d32af85de5c5fcf2ccac4b33eb6c9c0011106d2/crates/orkworksd/src/harness/integrations/claude.rs#L175-L198)
installs at most the first eight events. `PreToolUse` is ninth.
The [job reporter](https://github.com/Rambolarsen/orkworks/blob/7d32af85de5c5fcf2ccac4b33eb6c9c0011106d2/crates/orkworksd/scripts/report-claude-jobs.py#L38-L93)
sends a child digest, event and optional task summary under the parent
binding. Two attempts on the same agent can produce the same report.
The [interactive inventory](claude-interactive-inventory.md#installed-evidence-on-2026-12-20)
can miss even a running parent when process visibility is limited.

Current [hook documentation](https://code.claude.com/docs/en/hooks#block-the-action-when-a-hook-fails)
describes blocking a failed registered hook. The [Agent SDK](https://code.claude.com/docs/en/agent-sdk/subagents)
can correlate streamed messages with a parent tool call. Neither establishes
mandatory admission or durable assignment lookup in the pinned terminal
integration. We did not assess other installed policies.

### Can an SDK host close the gaps?

On 2026-12-28 we inspected the published SDKs separately from the installed
tools. Neither cleared the first check. To repeat the review, unpack the
linked packages without running them and inspect the declarations below.

**Codex 0.180.0.** The [TypeScript package](https://registry.npmjs.org/@openai/codex-sdk/-/codex-sdk-0.180.0.tgz)
reports `collab_tool_call` events with receiver IDs in `dist/index.d.ts`.
The [Python wheel](https://pypi.org/project/openai-codex/0.180.0/#files)
exposes a server request handler in `openai_codex/client.py`.
The [app server](https://developers.openai.com/codex/app-server/)
requests approvals for operations such as commands and file changes.
We found no required request for each native spawn or follow-up.
In `openai_codex/generated/v2_all.py`, `parentTurnId` and `rootTurnId`
trace turns. Forking a thread copies history. Neither operation recovers
the reserved child if Codex accepted input before recording the receiver.

**Claude Agent SDK for TypeScript 0.3.358.** A host can route matching
`Agent` calls to `canUseTool` with an [ask rule](https://code.claude.com/docs/en/agent-sdk/permissions).
A registered [blocking hook](https://code.claude.com/docs/en/agent-sdk/hooks#block-the-action-when-a-callback-fails)
can deny a call if its callback fails. The [package](https://registry.npmjs.org/@anthropic-ai/claude-agent-sdk/-/claude-agent-sdk-0.3.358.tgz)
also describes startup checks for `onFailure` in `sdk.d.ts` (lines 5659–5665).
An `Agent` rule alone misses [resumption through SendMessage](https://code.claude.com/docs/en/sub-agents#resume-subagents).
The same declarations describe automatic continuation after a background
notice (lines 7649–7652). We found no guarantee that every continuation
passes through the host for authorization.

For a known parent, `listSubagents` and `getSubagentMessages` can help
match a retained `parent_tool_use_id` to a recorded call. The SDK promises
`toolUseID` uniqueness within one assistant message. A missing transcript
can yield an empty array and the parent call field can be null
(`sdk.d.ts` lines 342–345, 1149–1159, 1408–1417 and 8124–8137).
The host cannot infer from an empty result that no work started.

### When to reopen qualification

Require evidence for the same build and configuration that a trusted
control covers every way to start work and that lookup by the original
reservation survives a lost reply. Check the interval after input
acceptance and before publication. An unknown outcome must hold the slot
without retry. Only an authoritative no-start result or confirmed exit of
the exact child can release it. These checks precede any separately
authorized disposable trial.

## Reproduce the observations

Run from the repository root with Node, Bash and Python 3. The Codex cases
and the POSIX interrupt case skip Windows. The Claude assignment comparison
also runs on Windows.

```sh
node --test docs/validation/native-controls.test.mjs
```

The [fixtures](https://github.com/Rambolarsen/orkworks/blob/main/docs/validation/native-controls.test.mjs) feed synthetic JSON to the repository
reporters with temporary homes and synthetic credentials. A stub catches curl
calls and an in-process HTTP replacement records the Claude body. The
interrupt test starts one disposable Node process. No coding harness or
sidecar runs.

## Codex 0.180.0

At tag `rust-v0.180.0`, a [missing matching handler](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/hooks/src/events/pre_tool_use.rs#L87-L104)
returns `should_block: false`. A matched command has a separate
[failure policy](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/hooks/src/events/pre_tool_use.rs#L319-L339).
The [name mapping](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/tools/registry.rs#L1382-L1404)
special-cases default and v1 spawn. Other names can
[join the namespace directly](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/tools/mod.rs#L66-L80).
The spelling `collaborationspawn_agent` alone gives no coverage for later work.

With the local approval mailbox enabled, the [Bash reporter](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/scripts/report-harness-event.sh)
returns success and empty stdout for each input.

| Synthetic input | What the mailbox can establish |
| --- | --- |
| Spawn twice with the same tool-use ID | Two observations share one ID. A replay still needs an admission check. |
| Nested spawn with a child ID under the same parent | The report retains the owning session and call IDs. It drops child identity and tool arguments. |
| Send input, [send a message or assign follow-up work](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/tools/handlers/multi_agents_spec.rs#L225-L283) | Each produces the same pre-tool fields. A follow-up can start an idle agent's turn. |
| [Interrupt a turn](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/tools/handlers/multi_agents_spec.rs#L400-L413) | The pre-tool event records a request. The agent can still receive work. |
| Post-tool event for the original spawn | The tool-use ID matches. The report carries no assignment result. |
| Missing mailbox directory | Publication fails silently. The reporter emits no denial. |

Explicit denial, timeout and a disconnected parent still require independent
evidence of the effects on child work. Counting observations cannot prove that
each unauthorized request started zero work.

## Claude Code

The [Claude integration](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/harness/integrations/claude.rs)
omits an owned `PreToolUse` hook. Its optional [job reporter](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/scripts/report-claude-jobs.py)
links start and stop by an agent digest. Two stops with different synthetic
answers and empty background task lists produce identical request bodies.
The transport identifies the parent generation and agent. A stale answer and
a fresh answer require independent checks against the assignment, plan
revision and approved input. This comparison covers the repository reporter
only. It leaves hook delivery and cancellation on a specific Claude build open.

### Interrupted child

The POSIX fixture sends `SIGINT` to its own Node child. The child acknowledges
the signal and answers a new calculation before any stop callback. The test
then supplies two synthetic callbacks to the reporter.

- With `stop_hook_active: true`, the reporter sends nothing. An observer
  sees the same silence as when a callback never arrives.
- With `stop_hook_active: false` and an empty task list, the reporter sends
  `SubagentStop`. The child still answers another calculation.

The fixture closes the IPC channel and independently observes a clean exit.
A final synthetic stop after exit produces exactly the same report as the
one sent while the child could still work. The fixture controls callback
timing. It cannot establish how Claude delivers interrupts or orders hooks.
Keep capacity reserved until independent evidence confirms termination of
the assigned child.

## Check the decision boundary

```sh
node --test docs/validation/research-file.test.mjs
cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd taskmaster::orchestration::tests::
```

The [ordinary research fixture](https://github.com/Rambolarsen/orkworks/blob/main/docs/validation/research-file.test.mjs) rejects replay across
launch generations, even with the new answer. The [offline Rust cases](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/taskmaster/orchestration/tests.rs)
cover holding capacity after cancellation, releasing it on terminal reconciliation,
and stopping an existing native selection when evidence disappears. These
supply acceptance criteria for a future adapter. Neither reporter establishes
those properties for a native child.
