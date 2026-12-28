---
type: Validation Evidence
title: Codex approval hook decisions
description: Check which Codex requests a spawn denial covers and how timeouts, missing hooks and mailbox failures affect the decision.
tags: [taskmaster, codex, validation]
status: stable
---

# Codex approval hook decisions

The OrkWorks reporter left the request unblocked whether it published a
report or lost it. Codex treated all three reporter runs as successful, even
under `onFailure: block`. A missing handler also left the request unblocked.
This hook alone cannot meet the [native research
requirement](../adr/0163-native-delegation.md) to stop work when approval is
unavailable. Keep native delegation disabled.

## What can enforce approval without a hook

In the pinned Codex source, [session setup](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/hooks/src/registry.rs#L101-L117)
rejects required hooks that fail to load. An absent registration can still
produce a [continue decision](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/hook_runtime.rs#L269-L288).
The [tool dispatcher](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/tools/registry.rs#L950-L1020)
can also run Guardian before dispatch. Its [native review](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/tools/native_tool_review.rs#L61-L102)
rejects a denial or timeout, but accepts a session approval or no decision.
The [host tool policy](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/ext/extension-api/src/tool_policy.rs#L11-L38)
can exclude tool names for a whole step. Neither path establishes that a
specific Taskmaster grant authorized this call exactly once.

The [offline selection model](../../specs/taskmaster.md#research-execution-strategy)
requires an approved control that starts exactly once. For initial,
duplicate and nested spawns, new instructions and follow-up turns, each
of four conditions must independently prevent any new work. These are
explicit denial, a missing hook, a timeout and a hook returning no decision.
An observed hook decision alone cannot pass. The model also requires
independent confirmation that the child targeted by cancellation exited.
Missing evidence selects an ordinary session before approval and invalidates
an existing native selection at recheck. No live adapter supplies this proof.

Run the planner tests from the repository root.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd taskmaster::orchestration::tests::strategy_tests
```

## What ran

On macOS arm64, a test in [Codex 0.180.0](https://github.com/openai/codex/tree/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/hooks)
called the upstream `run_pre_tool_use` method with synthetic requests and
temporary managed settings. The library discovered the handlers, selected
matchers and ran local commands through `/bin/sh`. Each row in the first
table used a fresh engine. A denial wrote a reason to stderr and exited 2. The timeout command
ran `exec sleep 10` with a one-second limit.

The [fixture](https://github.com/Rambolarsen/orkworks/blob/main/docs/validation/native-approval.rs)
supplies synthetic tool names from the [reporter investigation](native-controls.md).
The bare request includes the `Agent` alias. The flattened request uses
`collaborationspawn_agent` with no aliases. The test starts after name
mapping and ends before tool execution. It measures the hook decision.
Actual request names, installed hook coverage and the count of unauthorized
child starts remain unverified.

| Request | Matcher | Command | Failure policy | Hook event | Blocked |
| --- | --- | --- | --- | --- | --- |
| Bare | `spawn_agent` | Deny | continue | Blocked | Yes |
| Bare | `Agent` | Deny | continue | Blocked | Yes |
| Flattened | Exact flattened name | Deny | block | Blocked | Yes |
| Flattened | Exact flattened name | Reporter, writable mailbox | block | Completed | No |
| Flattened | Exact flattened name | Reporter, missing mailbox | block | Completed | No |
| Flattened | Exact flattened name | Reporter, full mailbox | block | Completed | No |
| Bare | `spawn_agent` | Silent exit 0 | block | Completed | No |
| Bare | `spawn_agent` | Timeout | continue | Failed | No |
| Bare | `spawn_agent` | Timeout | block | Blocked | Yes |
| Bare | Exact flattened name | Deny | block | None | No |
| Flattened | `spawn_agent` | Deny | block | None | No |
| Flattened | `Agent` | Deny | block | None | No |
| Bare | No registration | — | — | None | No |

## Which requests the denial covers

A spawn denial alone left new instructions unblocked. Each column below
reuses one engine for eight calls. Both engines run the same exit-2 command
with `onFailure: block`. The first matcher names only
`collaborationspawn_agent`. The second adds the four instruction names
below as [exact alternatives separated by a pipe](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/hooks/src/events/common.rs#L239-L253).

| Synthetic request | Spawn only | Expanded matcher |
| --- | --- | --- |
| First flattened spawn | Blocked | Blocked |
| Identical request, including call ID | Blocked | Blocked |
| Flattened spawn from a subagent | Blocked | Blocked |
| `send_input` | No match | Blocked |
| `collaborationsend_input` | No match | Blocked |
| `collaborationsend_message` | No match | Blocked |
| `collaborationfollowup_task` | No match | Blocked |
| `read_file` control | No match | No match |

Each denial produced one blocked event and a fresh copy of the hook input.
The replay inputs matched exactly. The nested call used a new thread ID
and [Codex subagent context](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/core/src/hook_runtime.rs#L1149-L1170).
The command received that ID and the synthetic role. Unmatched requests
produced no event or command input and remained unblocked.

These cases supply names directly. They cannot establish which tools a
live build exposes together, whether an idle child resumed or whether a
retry would repeat work after approval.

## What reached the mailbox

Codex passed each synthetic request on stdin to the [OrkWorks Bash reporter](https://github.com/Rambolarsen/orkworks/blob/23695afb4daba4ea2e78b9c7040b477a623dd5dc/crates/orkworksd/scripts/report-harness-event.sh).
Each copy ran in a fresh directory with a synthetic token, local capture
enabled and no sidecar port. The shell recorded the reporter's exit code
outside the mailbox and returned it unchanged. All three exited 0.

- A writable mailbox received exactly one `PreToolUse` report with the
  request's session, turn and call IDs, a timestamp and the hook fingerprint.
  The test checks the entire envelope to exclude tool arguments.
- A missing directory stayed absent.
- A full mailbox retained the original contents of all 64 slots with no
  extra files.

An explicit denial blocked the same tool name under the same policy. As a
control, substituting a command that only exited 0 failed the writable
mailbox assertion. These checks measure publication and hook decisions.
They establish no guarantee that the sidecar consumed a report or that
a request started zero work.

## Repeat in a temporary checkout

Run from the OrkWorks root with Git, Python 3.11+, Rust 1.96.0 and the macOS
build tools. If the installed stable toolchain is 1.96.0, use `+stable` in place
of `+1.96.0`. Use a fresh directory for every run. The commands narrow the
disposable workspace to the hooks library and remove the unused V8 Git patch
to avoid a Chromium submodule fetch. The only Rust change appends the test
to the upstream failure-policy tests.

```sh
set -eu
probe="$PWD/docs/validation/native-approval.rs"
scratch=$(mktemp -d)
reporter="$scratch/report-harness-event.sh"
git show 23695afb4daba4ea2e78b9c7040b477a623dd5dc:crates/orkworksd/scripts/report-harness-event.sh > "$reporter"
test "$(shasum -a 256 < "$reporter" | cut -d ' ' -f 1)" = 23c5f1863a26cac23f040c64f5a97cd4940f74671557e7188c0067ce8ccab9d9
export CARGO_HOME="$scratch/cargo"
git clone --depth 1 --branch rust-v0.180.0 https://github.com/openai/codex.git "$scratch/codex"
cd "$scratch/codex/codex-rs"
test "$(git rev-parse HEAD)" = cc8ab2ea5654c15673ca3095fee461c88429a0c3
python3 - <<'PY'
from pathlib import Path

manifest = Path("Cargo.toml")
text = manifest.read_text()
text = text[:text.index("members =")] + 'members = ["hooks"]\n' + text[text.index("resolver ="):]
patch = next(line for line in text.splitlines() if line.startswith("v8 = { git"))
manifest.write_text(text.replace(patch, ""))
PY
cat "$probe" >> hooks/src/engine/failure_policy_tests.rs
cargo +1.96.0 test -p codex-hooks --lib --no-run
```

Cargo pruned unused packages and changed 45 local package versions from
`0.0.0` to the workspace version. Every external package retained its locked
version, source and checksum. Check these constraints before running the test.

```sh
python3 - <<'PY'
from pathlib import Path
import subprocess
import tomllib

def packages(text):
    return {(p["name"], p["version"], p.get("source"), p.get("checksum"))
            for p in tomllib.loads(text)["package"]}

original = packages(subprocess.check_output(["git", "show", "HEAD:codex-rs/Cargo.lock"], text=True))
added = packages(Path("Cargo.lock").read_text()) - original
assert len(added) == 45
for name, version, source, checksum in added:
    assert (version, source, checksum) == ("0.180.0", None, None)
    assert (name, "0.0.0", None, None) in original
PY
env -i PATH=/usr/bin:/bin HOME="$scratch" TMPDIR="$scratch" \
  PROBE_REPORTER="$reporter" \
  target/debug/deps/codex_hooks-???????????????? native_approval_probe --nocapture
```

Expect 29 decision lines and one passing test. Discard the temporary
checkout, Cargo cache and build products after the run.
