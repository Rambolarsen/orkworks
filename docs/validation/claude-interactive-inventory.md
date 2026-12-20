---
type: Validation Evidence
title: Claude interactive inventory comparison
description: Compare Claude foreground status with Peon while rejecting unbound or ambiguous interactive sessions.
tags: [claude, sessions, peon, qualification]
status: stable
---

# Claude interactive inventory comparison

**Limited to comparison.** [#3758](https://github.com/Rambolarsen/orkworks/issues/3758)
exercises the first Claude adapter in the [rollout plan](../superpowers/plans/2026-12-20-harness-attention.md).
The sidecar compiles the decoder and comparison harness only in tests.
Neither can launch a client, bind identity, publish attention or trigger cleanup.

## Installed evidence on 2026-12-20

On macOS with the Claude Code 2.1.352 Homebrew installation, a read-only
inventory probe used the documented [agents JSON interface](https://code.claude.com/docs/en/agent-view#list-sessions-as-json).
The sandbox returned an empty array. With process visibility, the probe found
an interactive Claude child of the sidecar. Its foreground status was idle
while Peon's latest state was working. The inventory UUID differed from the
session's saved resume UUID. The decoder returned a mismatch. This is an
unattributed discrepancy, not proof of an incorrect Peon decision or a
license to replace the saved identity. Process ancestry was a diagnostic
cross-check only. No transcript, inventory or private identifiers are
included in these fixtures.

The [saved SDK fixture](claude-saved-review-evidence.md) exercises history
reads. It does not qualify attachment to a running terminal. This command
provides a snapshot, with no request IDs, turn sequence or complete list of
delegated jobs in the observed interactive row. A missing row after a
disconnect establishes neither exit nor readiness.

## Reproduce offline

From the repository root with the [Rust test prerequisites](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/AGENTS.md)
installed, run both filters.

```sh
cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd runtime::claude_inventory::
cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd runtime::claude_comparison::
```

| Synthetic input | Expected observation |
| --- | --- |
| Busy, idle, permission prompt or explicit input request | Working, Idle, or Needs You candidate for a unique matching interactive process and native UUID |
| Idle foreground with a known background shell | Working until completion and fresh readiness |
| Unresolved prompt during work | Needs You. A snapshot cannot resolve a prompt |
| Missing, ambiguous, mismatched or malformed inventory, unsupported wait or input above 256 KiB | Unavailable. No fallback by name or directory |
| Replaced runtime, changed binding, reset reservation, changed input, output revision or attention write | Discard the pending observation |
| Peon absent, agreeing or disagreeing | Same candidate. Only the comparison result varies |

## Before activation

Qualify fresh and resumed identity separately using a disposable profile.
Correlate the launch, accepted hook identity, owned PID and process start
time across restart and reset. The current parser checks for a positive
start timestamp but does not establish ownership from it. Measure visibility
and timing under supported launch permissions. Bound transport time and
output before parsing, serialize sampling and reject samples from a previous
turn. Exercise missed prompts, blocked Stop, interrupts, overlapping jobs,
parent resumption and fast answers against installed versions. Until then,
foreground idle is only a candidate. The [existing hook contract](../agents/harness-integration-contracts.md)
and current Peon behavior remain in force.

## Claude clear identity qualification

[ADR 0154](../adr/0154-claude-clear.md) covers a clear after exact resume.
In the observed session Claude launched with the saved ID. A later clear
created a new conversation. This explains the mismatch but cannot establish
the input bytes or hook delivery. Do not adopt that replacement retroactively.

Run the offline checks with the same prerequisites as above.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd runtime::claude_clear::
```

The test-only transition takes authenticated, already classified clear events
as a precondition. Synthetic process identity and monotonic time exercise
prior binding, epoch changes, ID reuse, inventory mismatch and timeout.
A temporary metadata store exercises write failures and reopen after
retirement. The offline transition checks the saved ID and disables latest
fallback in the same transaction that retires it. A failed retirement can leave the old ID readable on disk.
A successful retirement followed by a failed replacement leaves no exact ID.

**Activation remains blocked.** Reopening a store does not simulate power
loss or prove a durable fence across restart. Before connecting this path,
qualify crash recovery after failed retirement, typed reservation exclusion,
prompt tuple clearing, managed hook authentication and ordering. Capture
redacted end and start fields for typed, autocomplete, nested and repeated
clears on disposable fresh and resumed sessions. Independently validate
the root handle and OS start time before and after the bounded probe.
No installed hook, live session or published status changes in this step.
