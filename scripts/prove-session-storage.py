#!/usr/bin/env python3
"""Proves the switch to SQLite with the real sidecar: data, recovery and failures.

Everything lives in temporary homes and workspaces that this script creates and
removes. It needs a build with the `sqlite-activation` feature:

  cargo build --release --features sqlite-activation \\
    --manifest-path crates/orkworksd/Cargo.toml
  python3 scripts/prove-session-storage.py

`--small-volume` names a folder on a disk of about 100 MB. The script fills that disk.
"""

import argparse
import contextlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import sys
import time

from session_storage_driver import (
    DRAWING, RESUMED_BY, ROOT, TOOLS, WINDOWS, OwnerTerminal, Sidecar, Terminal, create_project,
    identity, record_template, storage_command, switch, temporary_home, write_history)

HISTORY = 300
KILLED_HISTORY = 3000
PROTOCOL = "1,2"
SLOWEST_KEY_MS = 100
# A shared runner can delay one key, so 30 keys may hold one key over the limit. No
# key may pass the ceiling: that is a stall in the sidecar, not a noisy runner.
STALLED_KEY_MS = 250
KEYS_PER_OUTLIER = 30
MIB = 1024 * 1024


def require(condition, text):
    if not condition:
        raise AssertionError(text)


def files(folder):
    return {p.relative_to(folder).as_posix(): p.read_bytes() for p in folder.rglob("*") if p.is_file()}


def legacy_tree(data):
    return {name: content for folder in ("sessions", "session-state")
            for name, content in ((f"{folder}/{k}", v) for k, v in files(data / folder).items())}


def slow_key_problem(times):
    """Why these key times fail the typing limit, or None. One key per 30 may be slow."""
    if not times:
        return "no key was timed"
    if max(times) > STALLED_KEY_MS:
        return f"a key took {max(times)} ms, over the {STALLED_KEY_MS} ms ceiling"
    slow = sum(1 for elapsed in times if elapsed > SLOWEST_KEY_MS)
    if slow > len(times) // KEYS_PER_OUTLIER:
        return f"{slow} keys took more than {SLOWEST_KEY_MS} ms"
    return None


def typing_works(terminal, marker, keys=30, tool="claude-code"):
    times = []
    for index in range(keys):
        elapsed = terminal.type(f"~{marker}{index:03x}")
        require(elapsed is not None, "a typed key was lost")
        times.append(round(elapsed))
        time.sleep(0.02)
    problem = slow_key_problem(times)
    require(problem is None, f"{tool}, {marker}: {problem}, all keys in order: {times}")


def until(check, text, seconds=15):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(0.1)
    raise AssertionError(text)


def detail(sidecar, session):
    return sidecar.expect("GET", f"/sessions/{session}")[0]


def output(sidecar, session):
    return json.dumps(sidecar.expect("GET", f"/sessions/{session}/terminal-output")[0]["lines"])


def rename(sidecar, session, title):
    body = {"workspaceIdentity": sidecar.workspace, "action": "set", "title": title}
    return sidecar.call("POST", f"/sessions/{session}/title", body)[0]


def act(sidecar, session, action):
    token = detail(sidecar, session)["actions"]["sessionActionToken"]
    sidecar.expect("POST", f"/sessions/{session}/state", {"action": action, "token": token})


def ended(sidecar, state):
    """One list, page by page, or `None` if it changed in between."""
    found, cursor = [], ""
    while cursor is not None:
        query = f"&cursor={cursor}" if cursor else ""
        status, raw, _ = sidecar.call("GET", f"/sessions/history?limit=100&state={state}{query}")
        if status == 409 and b"history_changed" in raw:
            return None
        require(status == 200, f"the list answered {status}: {raw[:300]!r}")
        page = json.loads(raw)
        found += [row["id"] for row in page["rows"]]
        cursor = page["cursor"]
    return found


def past(sidecar):
    """The ended sessions. The archived ones have a list of their own."""
    found = []
    for state in ("closed", "archived"):
        lists = (ended(sidecar, state) for _ in range(20))
        found += next(found for found in lists if found is not None)
    return found


def all_ended(data):
    try:
        records = [json.loads(path.read_text()) for path in (data / "sessions").glob("*.json")]
    except (OSError, ValueError):
        return False  # A record is being replaced.
    return all(record["lifecyclePhase"] == "ended" for record in records)


def create_json_workspace(binary, home, count):
    """Synthetic history, and one finished session of every tool as this build records it."""
    workspace = create_project(home)
    record, data = record_template(binary, home, workspace)
    write_history(record, data, count)
    sidecar = Sidecar(binary, home, PROTOCOL)
    try:
        sidecar.open(workspace)
        for tool in TOOLS:
            session = sidecar.expect("POST", "/sessions", {"harnessId": tool})[0]["id"]
            terminal = Terminal(sidecar, session)
            typing_works(terminal, "json", 3)
            terminal.close()
            sidecar.expect("DELETE", f"/sessions/{session}")
        # Without this the next start would finish the ending and change the record.
        until(lambda: all_ended(data), "the finished sessions did not end")
        time.sleep(1)
    finally:
        sidecar.stop()
    return workspace, data


def storage_of(binary, home, workspace):
    shown = storage_command(binary, home, "inspect", workspace)[1]
    return next(line for line in shown.splitlines() if line.startswith("Storage:"))[8:].strip()


def killed_switches(binary):
    """Kills the switch at different moments. The JSON files must stay as they were."""
    with temporary_home() as home:
        workspace, data = create_json_workspace(binary, home, KILLED_HISTORY)
        before = legacy_tree(data)
        found = []
        for delay in (0, 0.02, 0.1, 0.3):
            code = storage_command(
                binary, home, "switch", workspace, kill=("Importing the sessions...", delay))[0]
            require(code == OwnerTerminal.KILLED, "the switch ended before it could be killed")
            require(legacy_tree(data) == before, "a killed switch changed a JSON file")
            state = storage_of(binary, home, workspace)
            found.append(state)
            if state == "needs a restore":
                backup = max((home / ".orkworks/backups").resolve().glob("*/backups/*"), key=os.path.getmtime)
                code, shown = storage_command(binary, home, "restore", workspace, backup)
            elif state == "JSON files, switch interrupted":
                code, shown = storage_command(binary, home, "recover", workspace, "--discard")
            else:
                require(state == "JSON files", f"a killed switch left: {state}")
                code, shown = 0, ""
            require(code == 0, f"recovery after a killed switch failed:\n{shown}")
            require(legacy_tree(data) == before, "recovery changed a JSON file")
        switch(binary, home, workspace)
        require(storage_of(binary, home, workspace) == "SQLite", "the switch after them failed")
    return f"{len(found)} kills recovered, which left: {'; '.join(sorted(set(found)))}"


def compare_data(sidecar, sources, outputs):
    """Every record, organization choice and saved output against its JSON source."""
    for session, (record, state) in sources.items():
        found = detail(sidecar, session)
        differs = {key: (value, found["document"].get(key)) for key, value in record.items()
                   if found["document"].get(key) != value}
        require(not differs, f"{session} differs from its JSON record: {differs}")
        wanted = state["state"] if state else "closed"
        require(found["organization"]["state"] == wanted, f"{session} is not {wanted}")
        require(output(sidecar, session) == outputs[session], f"{session} lost its output")
    require(sorted(past(sidecar)) == sorted(sources), "the list differs from the JSON records")
    return f"{len(sources)} sessions match"


def codex_remembers(home, native):
    """The list of sessions that Codex keeps, without which OrkWorks refuses a resume."""
    (home / ".codex").mkdir(exist_ok=True)
    rollout = (home / ".codex").resolve() / f"{native}.jsonl"
    rollout.touch()
    with contextlib.closing(sqlite3.connect(home / ".codex" / "state_5.sqlite")) as database:
        database.execute("CREATE TABLE threads (id TEXT, rollout_path TEXT, name TEXT, title TEXT)")
        database.execute("INSERT INTO threads VALUES (?, ?, NULL, '')", (native, str(rollout)))
        database.commit()


def resume_when_ended(sidecar, session, strategy, seconds=15):
    """Resume once the sidecar has finished ending the session.

    An ended session is listed and readable as soon as its record is saved. The sidecar
    answers a resume with 409 until it has also released the runtime, which can come a
    moment later on a loaded runner. Only that answer is waited out, for a bounded time:
    a session that stays running, or any other refusal, still fails the proof.
    """
    deadline = time.monotonic() + seconds
    while True:
        status, raw, _ = sidecar.call("POST", f"/sessions/{session}/resume", {"strategy": strategy})
        if status == 409 and b"Session is currently running" in raw and time.monotonic() < deadline:
            time.sleep(0.1)
            continue
        if status != 200:
            raise RuntimeError(f"POST /sessions/{session}/resume answered {status}: {raw[:300]!r}")
        return json.loads(raw)


def resume(sidecar, tool, session):
    """Go on with an ended session, type in it, and end it again."""
    strategy = RESUMED_BY[tool]
    resumed = resume_when_ended(sidecar, session, strategy)
    require(resumed["id"] == session, f"{tool}: the resumed session has another ID")
    terminal = Terminal(sidecar, session)
    typing_works(terminal, "again", tool=tool)
    terminal.close()
    sidecar.expect("DELETE", f"/sessions/{session}")
    until(lambda: session in past(sidecar), f"{tool}: the resumed session did not end")
    require(detail(sidecar, session)["document"]["label"] == f"Life of {tool}",
            f"{tool}: the title was lost by a resume")
    require("~again" in output(sidecar, session), f"{tool}: the resumed output was not saved")
    if strategy == "exact":
        shown = "".join(line["text"] for line in json.loads(output(sidecar, session)))
        started = DRAWING.sub(b"", shown.encode()).decode().rpartition("started with:")[2]
        require(f"native-{session}" in started, f"{tool}: resumed another session of the tool")


def life_of_each_tool(sidecar, home, database):
    """Start, type, rename, end, search, resume, archive, restore, delete."""
    kept = []
    for tool in TOOLS:
        session = sidecar.expect("POST", "/sessions", {"harnessId": tool})[0]["id"]
        terminal = Terminal(sidecar, session)
        typing_works(terminal, "life", tool=tool)
        require(rename(sidecar, session, f"Life of {tool}") == 200, f"{tool}: rename failed")
        if RESUMED_BY[tool] == "exact":
            terminal.type("name yourself\r")
            until(lambda: detail(sidecar, session)["recorded"]["nativeId"], f"{tool}: no native ID")
            codex_remembers(home, f"native-{session}")
        terminal.close()
        sidecar.expect("DELETE", f"/sessions/{session}")
        until(lambda: session in past(sidecar), f"{tool}: the ended session is not in the list")
        found = detail(sidecar, session)["document"]
        require(found["label"] == f"Life of {tool}", f"{tool}: the title was not saved")
        require("~life" in output(sidecar, session), f"{tool}: the output was not saved")
        if RESUMED_BY[tool]:
            resume(sidecar, tool, session)
        act(sidecar, session, "archive")
        require(detail(sidecar, session)["organization"]["state"] == "archived", f"{tool}: archive")
        act(sidecar, session, "restore")
        gone = sidecar.expect("POST", "/sessions", {"harnessId": tool})[0]["id"]
        sidecar.expect("DELETE", f"/sessions/{gone}")
        until(lambda: gone in past(sidecar), f"{tool}: the second session did not end")
        require(rename(sidecar, gone, f"quokka{tool[:3]}") == 200, f"{tool}: second rename failed")
        require(b"quokka" in database.read_bytes(), f"{tool}: the title is not in the database")
        act(sidecar, gone, "delete")
        until(lambda: sidecar.call("GET", f"/sessions/{gone}")[0] == 404, f"{tool}: delete")
        until(lambda: b"quokka" not in database.read_bytes() and gone.encode() not in database.read_bytes(),
              f"{tool}: a deleted session is still in the database file")
        kept.append(session)
    return kept


def busy_database(sidecar, database, session):
    """Another program holds the database. Saving fails visibly and typing goes on."""
    running = sidecar.expect("POST", "/sessions", {"harnessId": "claude-code"})[0]["id"]
    terminal = Terminal(sidecar, running)
    holder = sqlite3.connect(database, isolation_level=None)
    try:
        holder.execute("BEGIN IMMEDIATE")
        status = rename(sidecar, session, "Saved while busy")
        require(status >= 500, f"a save that could not happen answered {status}")
        typing_works(terminal, "busy")
    finally:
        holder.close()
    until(lambda: rename(sidecar, session, "Saved after busy") == 200, "saving did not recover")
    require(detail(sidecar, session)["document"]["label"] == "Saved after busy", "wrong title")
    terminal.close()
    sidecar.expect("DELETE", f"/sessions/{running}")
    until(lambda: running in past(sidecar), "the session did not end")
    return f"save refused with {status}"


def damage(database):
    for name in (f"{database}-wal", f"{database}-shm"):
        Path(name).unlink(missing_ok=True)
    content = bytearray(database.read_bytes())
    for start in range(4096, len(content), 8192):
        content[start:start + 512] = b"\xff" * 512
    database.write_bytes(content)


def full_disk(binary, volume):
    """The disk fills up while a session runs."""
    with temporary_home(volume) as home:
        workspace, data = create_json_workspace(binary, home, 50)
        switch(binary, home, workspace)
        before = legacy_tree(data)
        sidecar = Sidecar(binary, home, PROTOCOL)
        fill = home / "fill"
        try:
            sidecar.open(workspace)
            running = sidecar.expect("POST", "/sessions", {"harnessId": "claude-code"})[0]["id"]
            terminal = Terminal(sidecar, running)
            with open(fill, "wb", buffering=0) as file:
                size = MIB
                while size >= 512:
                    try:
                        file.write(b"\0" * size)
                    except OSError:
                        size //= 2
            refused = 0
            for index in range(200):
                refused = rename(sidecar, running, f"Title {index} " + "x" * 60)
                if refused != 200:
                    break
            require(refused >= 500, f"a full disk was not reported: {refused}")
            typing_works(terminal, "full")
            fill.unlink()
            until(lambda: rename(sidecar, running, "Room again") == 200, "saving did not recover")
            terminal.close()
        finally:
            sidecar.stop()
        sidecar = Sidecar(binary, home, PROTOCOL)
        try:
            sidecar.open(workspace)
            require(detail(sidecar, running)["document"]["label"] == "Room again", "lost the title")
        finally:
            sidecar.stop()
        require(legacy_tree(data) == before, "a full disk changed a JSON file")
    return f"save refused with {refused}"


def prove(args, passed):
    binary = args.binary
    passed("Recovery: a killed switch", killed_switches(binary))
    with temporary_home() as home:
        workspace, data = create_json_workspace(binary, home, HISTORY)
        sources = {}
        for path in (data / "sessions").glob("*.json"):
            state = data / "session-state" / path.name
            sources[path.stem] = (
                json.loads(path.read_text()), json.loads(state.read_text()) if state.exists() else None)
        sidecar = Sidecar(binary, home, "1")
        try:
            sidecar.open(workspace)
            outputs = {session: output(sidecar, session) for session in sources}
        finally:
            sidecar.stop()
        before = legacy_tree(data)
        switch(binary, home, workspace)
        require(legacy_tree(data) == before, "the switch changed a JSON file")
        database = data / "session-store/v1.sqlite"

        sidecar = Sidecar(binary, home, PROTOCOL)
        try:
            opened = sidecar.open(workspace)[0]
            require(opened["sessionReadProtocol"] == 2, "the workspace did not open from SQLite")
            passed("Data: equal to the JSON files", compare_data(sidecar, sources, outputs))
            kept = life_of_each_tool(sidecar, home, database)
            passed("Coverage: a full session life", ", ".join(
                tool if RESUMED_BY[tool] else f"{tool} (without resume)" for tool in TOOLS))
            passed("Failure: busy database", busy_database(sidecar, database, kept[0]))
        finally:
            sidecar.stop()
        require(legacy_tree(data) == before, "a session life changed a JSON file")
        passed("Coverage: JSON files", "unchanged")

        code, shown = storage_command(binary, home, "backup", workspace)
        require(code == 0, f"the backup failed:\n{shown}")
        backup = max((home / ".orkworks/backups").resolve().glob("*/backups/*"), key=os.path.getmtime)
        damage(database)
        sidecar = Sidecar(binary, home, PROTOCOL)
        try:
            body = {"path": str(workspace), "workspaceIdentity": identity(workspace)}
            status, answer, _ = sidecar.call("POST", "/workspace", body)
            require(status >= 400, f"a damaged database opened: {status} {answer[:300]!r}")
        finally:
            sidecar.stop()
        require(legacy_tree(data) == before, "opening a damaged database changed a JSON file")
        passed("Failure: damaged database", f"the workspace stays closed with {status}")

        code, shown = storage_command(binary, home, "restore", workspace, backup)
        require(code == 0, f"the restore failed:\n{shown}")
        sidecar = Sidecar(binary, home, PROTOCOL)
        try:
            sidecar.open(workspace)
            found = set(past(sidecar))
            require(found >= set(sources) | set(kept), "the restored backup lacks sessions")
            require(detail(sidecar, kept[0])["document"]["label"] == "Saved after busy",
                    "the restored backup lacks a change from after the switch")
            require("~life" in output(sidecar, kept[1]), "the restored backup lacks saved output")
        finally:
            sidecar.stop()
        passed("Recovery: backup, damage, restore, reopen", f"{len(found)} sessions")
    if args.small_volume:
        passed("Failure: full disk", full_disk(binary, args.small_volume))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--binary", default=str(ROOT / "crates/orkworksd/target/release/orkworksd") + ".exe" * WINDOWS)
    parser.add_argument("--small-volume", help="a folder on a disk of about 100 MB to fill")
    args = parser.parse_args()
    args.binary = os.path.abspath(args.binary)
    if args.small_volume and WINDOWS:
        parser.error("--small-volume does not work on Windows, where the home folder cannot be moved")
    if args.small_volume and shutil.disk_usage(args.small_volume).total > 300 * MIB:
        parser.error("--small-volume is not on a small disk")

    def passed(gate, text):
        print(f"passed  {gate}: {text}", flush=True)

    prove(args, passed)
    return 0


if __name__ == "__main__":
    sys.exit(main())
