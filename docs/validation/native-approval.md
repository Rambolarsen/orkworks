---
type: Validation Evidence
title: Codex approval hook decisions
description: Reproduce which synthetic spawn requests the pinned PreToolUse engine blocks when a command denies, times out, stays silent or never matches.
tags: [taskmaster, codex, validation]
status: stable
---

# Codex approval hook decisions

A missing handler left the request unblocked. A matching command that exited
successfully without a decision also left it unblocked, even under
`onFailure: block`. This hook alone cannot meet the [native research
requirement](../adr/0163-native-delegation.md) to stop work when approval is
unavailable. Keep native delegation disabled.

## What ran

On macOS arm64, a test in [Codex 0.180.0](https://github.com/openai/codex/tree/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/hooks)
called the upstream `run_pre_tool_use` method with synthetic requests and
temporary managed settings. The library discovered the handlers, selected
matchers and ran local commands through `/bin/sh`. Each row used a fresh
engine. A denial wrote a reason to stderr and exited 2. The timeout command
ran `exec sleep 10` with a one-second limit.

The [fixture](https://github.com/Rambolarsen/orkworks/blob/main/docs/validation/native-approval.rs)
supplies two names from the [reporter investigation](native-controls.md).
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
| Bare | `spawn_agent` | Silent exit 0 | block | Completed | No |
| Bare | `spawn_agent` | Timeout | continue | Failed | No |
| Bare | `spawn_agent` | Timeout | block | Blocked | Yes |
| Bare | Exact flattened name | Deny | block | None | No |
| Flattened | `spawn_agent` | Deny | block | None | No |
| Flattened | `Agent` | Deny | block | None | No |
| Bare | No registration | — | — | None | No |

## Repeat in a temporary checkout

Run from the OrkWorks root with Git, Python 3.11+, Rust 1.96.0 and the macOS
build tools. Use a fresh directory for every run. The commands narrow the
disposable workspace to the hooks library and remove the unused V8 Git patch
to avoid a Chromium submodule fetch. The only Rust change appends the test
to the upstream failure-policy tests.

```sh
set -eu
probe="$PWD/docs/validation/native-approval.rs"
scratch=$(mktemp -d)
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
  target/debug/deps/codex_hooks-???????????????? native_approval_probe --nocapture
```

Expect ten decision lines and one passing test. Discard the temporary
checkout, Cargo cache and build products after the run.
