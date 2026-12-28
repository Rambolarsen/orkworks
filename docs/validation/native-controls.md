---
type: Validation Evidence
title: Native delegation controls
description: Reproduce the limits of Codex and Claude hook evidence for one read-only research assignment.
tags: [taskmaster, codex, claude, validation]
status: stable
---

# Native delegation controls

Both integrations lack evidence for [native research](../adr/0163-native-delegation.md).
Propose an ordinary session before review, subject to its own checks.
If a reviewed native route loses evidence, stop for review. After an uncertain
dispatch, hold the slot until reconciliation confirms termination.
The [selection rules](../../specs/taskmaster.md#research-execution-strategy)
also require read isolation and resource limits. These checks leave both open.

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
