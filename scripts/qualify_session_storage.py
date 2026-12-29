"""Check and run the two macOS SQLite qualification groups from the repo root."""
import argparse
from collections import Counter
import json
from pathlib import Path
import subprocess

CARGO = ["cargo", "test", "--locked", "--features", "sqlite-activation",
         "--manifest-path", "crates/orkworksd/Cargo.toml"]
# Match scripts/test-rust.sh. libtest applies substring filters to every target.
FILTERS = ["runtime::", "session_store::", "workflow_observations::"]
GROUPS = {"runtime": FILTERS, "remaining": [f"--skip={name}" for name in FILTERS]}


def targets():
    messages = subprocess.check_output([*CARGO, "--no-run", "--message-format=json"], text=True)
    for line in messages.splitlines():
        item = json.loads(line)
        if item["reason"] == "compiler-artifact" and item["profile"]["test"] and item["executable"]:
            yield Path(item["executable"])


def listed(target, filters):
    output = subprocess.check_output([target, "--list", "--format=terse", *filters], text=True)
    names = []
    for line in output.splitlines():
        name, _, kind = line.rpartition(": ")
        if not name or kind not in ("test", "benchmark"):
            raise ValueError(f"Unexpected test listing for {target}: {line!r}")
        names.append(name)
    return names


def inventory():
    total = 0
    for target in targets():
        full = listed(target, [])
        runtime = listed(target, GROUPS["runtime"])
        remaining = listed(target, GROUPS["remaining"])
        expected = Counter(full)
        actual = Counter(runtime + remaining)
        if len(expected) != len(full) or expected != actual:
            raise ValueError(f"{target}: duplicate or mismatched tests, "
                             f"missing={expected - actual}, extra={actual - expected}")
        print(f"{Path(target).name}: {len(full)} listed, {len(runtime)} runtime, {len(remaining)} remaining")
        total += len(full)
    if not total:
        raise ValueError("No SQLite tests discovered")


def run_group(group):
    # Higher concurrency on three-core macOS runners breaks timing-sensitive tests.
    subprocess.run([*CARGO, "--no-fail-fast", "--", "--test-threads=2", *GROUPS[group]], check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("step", choices=["inventory", *GROUPS])
    step = parser.parse_args().step
    if step == "inventory":
        inventory()
    else:
        run_group(step)
