#!/usr/bin/env python3
"""Measures the real sidecar with a growing session history, in JSON or in SQLite.

Everything lives in a temporary home and workspace that this script creates and
removes. It never reads or writes the caller's own sessions. Budgets come from
docs/superpowers/specs/2026-11-01-sqlite-session-storage-design.md.

SQLite needs a build with the `sqlite-activation` feature:

  cargo build --release --features sqlite-activation \\
    --manifest-path crates/orkworksd/Cargo.toml
  python3 scripts/measure-session-storage.py --format sqlite --records 724,10000
"""

import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import threading
import time
import urllib.parse

from session_storage_driver import (
    ROOT, WINDOWS, WORDS, Sidecar, Terminal, create_project, record_template, switch,
    temporary_home, write_history)

LIVE_SESSIONS = 5
READS = 200
COLD_READS = 20
KEYS = 1000
KEY_INTERVAL = 0.02
REFRESH_INTERVAL = 2.0
PAGE_LIMIT = 50
# Only for these five synthetic tools. Both hosted baselines were below 13 KiB.
SQLITE_LIST_BYTES = 32 * 1024
MIB = 1024 * 1024


def percentile(values, share):
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, max(0, -(-len(ordered) * share // 100) - 1))]


def summary(values):
    return {
        "count": len(values),
        "p50Ms": round(percentile(values, 50), 2),
        "p95Ms": round(percentile(values, 95), 2),
        "p99Ms": round(percentile(values, 99), 2),
        "maxMs": round(max(values), 2),
    }


def type_keys(terminals, count):
    """Types in turn into every terminal at a fixed pace."""
    latencies, lost = [], 0
    due = time.perf_counter()
    for index in range(count):
        terminal = terminals[index % len(terminals)]
        # Unique, so that an earlier echo or the tool's own output cannot match.
        elapsed = terminal.type(f"~{index:04x}")
        if elapsed is None:
            lost += 1
        else:
            latencies.append(elapsed)
        if index % 200 >= 200 - len(terminals):
            terminal.send({"type": "input", "data": "\r"})
        due += KEY_INTERVAL
        time.sleep(max(0, due - time.perf_counter()))
    return {**summary(latencies), "lost": lost}


class Refresh(threading.Thread):
    """Reads the session list as often as the app does while it has no push updates."""

    def __init__(self, sidecar, storage, sessions):
        self.expected = sorted(sessions) if storage == "sqlite" else None
        self.first_bytes = None
        super().__init__(daemon=True)
        self.sidecar, self.stopped = sidecar, threading.Event()
        self.times, self.bytes, self.error = [], 0, None

    def run(self):
        try:
            while not self.stopped.is_set():
                rows, raw, elapsed = self.sidecar.expect("GET", "/sessions")
                if self.expected is not None:
                    if len(raw) > SQLITE_LIST_BYTES:
                        raise RuntimeError(f"SQLite GET /sessions returned {len(raw)} bytes, limit {SQLITE_LIST_BYTES}")
                    if (not isinstance(rows, list)
                            or any(not isinstance(row, dict) or not isinstance(row.get("id"), str) for row in rows)
                            or sorted(row["id"] for row in rows) != self.expected):
                        raise RuntimeError("SQLite GET /sessions did not list exactly the running sessions")
                if self.first_bytes is None:
                    self.first_bytes = len(raw)
                self.times.append(elapsed)
                self.bytes = max(self.bytes, len(raw))
                self.stopped.wait(REFRESH_INTERVAL)
        except (OSError, RuntimeError, ValueError, http.client.HTTPException) as error:
            self.error = error

    def finish(self):
        self.stopped.set()
        self.join()
        if self.error:
            raise self.error
        return {**summary(self.times), "firstResponseBytes": self.first_bytes, "responseBytes": self.bytes}


def drop_windows_file_cache():
    """What the tool RAMMap does with its commands to empty the memory lists."""
    import ctypes
    from ctypes import wintypes

    class Privilege(ctypes.Structure):
        _pack_ = 4
        _fields_ = [("count", wintypes.DWORD), ("id", ctypes.c_int64), ("attributes", wintypes.DWORD)]

    kernel, advapi = ctypes.WinDLL("kernel32", use_last_error=True), ctypes.WinDLL("advapi32", use_last_error=True)
    kernel.GetCurrentProcess.restype = wintypes.HANDLE
    token = wintypes.HANDLE()
    adjust, query, enabled = 0x20, 0x8, 0x2
    if not advapi.OpenProcessToken(
            wintypes.HANDLE(kernel.GetCurrentProcess()), adjust | query, ctypes.byref(token)):
        return False
    try:
        for name in ("SeProfileSingleProcessPrivilege", "SeIncreaseQuotaPrivilege"):
            wanted = Privilege(1, 0, enabled)
            found = advapi.LookupPrivilegeValueW(
                None, name, ctypes.byref(wanted, Privilege.id.offset))
            ctypes.set_last_error(0)
            if not (found and advapi.AdjustTokenPrivileges(
                    token, False, ctypes.byref(wanted), 0, None, None)) or ctypes.get_last_error():
                return False
    finally:
        kernel.CloseHandle(token)
    everything = ctypes.c_size_t(-1)
    if not kernel.SetSystemFileCacheSize(everything, everything, 0):
        return False
    # First write what has changed, then forget everything that is only kept in case.
    memory_lists, flush_modified, purge_standby = 80, 3, 4
    return all(ctypes.WinDLL("ntdll").NtSetSystemInformation(
        memory_lists, ctypes.byref(ctypes.c_int(command)), 4) == 0
        for command in (flush_modified, purge_standby))


def drop_file_cache():
    """True when the operating system's file cache could be emptied."""
    if WINDOWS:
        return drop_windows_file_cache()
    command = ["purge"] if sys.platform == "darwin" else ["sh", "-c", "sync; echo 3 > /proc/sys/vm/drop_caches"]
    sudo = [] if os.geteuid() == 0 else ["sudo", "-n"]
    return subprocess.run(sudo + command, capture_output=True).returncode == 0


def page(sidecar, **query):
    path = "/sessions/history?" + urllib.parse.urlencode({"limit": PAGE_LIMIT, **query})
    value, raw, elapsed = sidecar.expect("GET", path)
    if len(raw) > 256 * 1024:
        raise RuntimeError(f"a page of {len(raw)} bytes exceeds the limit")
    return value, elapsed


def browse(sidecar, reads):
    """Reads on from page to page, and from the top when the list has changed."""
    times, cursor, restarts = [], None, 0
    while len(times) < reads:
        path = "/sessions/history?" + urllib.parse.urlencode(
            {"limit": PAGE_LIMIT, **({"cursor": cursor} if cursor else {})})
        status, raw, elapsed = sidecar.call("GET", path)
        if status == 409 and b"history_changed" in raw and restarts < reads:
            restarts, cursor = restarts + 1, None
            continue
        if status != 200:
            raise RuntimeError(f"a page answered {status}: {raw[:300]!r}")
        times.append(elapsed)
        cursor = json.loads(raw)["cursor"]
    return {**summary(times), "restarts": restarts}


def search(sidecar, queries, reads):
    times, rows = [], 0
    for index in range(reads):
        value, elapsed = page(sidecar, q=queries[index % len(queries)])
        times.append(elapsed)
        rows = max(rows, len(value["rows"]))
    return {**summary(times), "mostRows": rows}


def measure(args, storage, count, home):
    workspace = create_project(home)
    record, data = record_template(args.binary, home, workspace)
    write_history(record, data, count)
    result = {"storage": storage, "records": count}
    if storage == "sqlite":
        started = time.perf_counter()
        switch(args.binary, home, workspace)
        result["switchSeconds"] = round(time.perf_counter() - started, 1)
        result["databaseMiB"] = round((data / "session-store/v1.sqlite").stat().st_size / MIB, 1)
    protocol = "1,2" if storage == "sqlite" else "1"

    if storage == "sqlite":
        cold, stopped, emptied = [], 0, True
        for _ in range(COLD_READS):
            sidecar = Sidecar(args.binary, home, protocol)
            try:
                # Opening checks the whole database, which fills the file cache.
                sidecar.open(workspace)
                emptied = drop_file_cache() and emptied
                # A read that waits for the disk for longer than a second is stopped.
                status, raw, elapsed = sidecar.call("GET", f"/sessions/history?limit={PAGE_LIMIT}")
                if status == 503 and b"history_unavailable" in raw:
                    stopped += 1
                elif status != 200:
                    raise RuntimeError(f"a cold page answered {status}: {raw[:300]!r}")
                cold.append(elapsed)
            finally:
                sidecar.stop()
        result["pageCold"] = {**summary(cold), "stopped": stopped, "fileCacheEmptied": emptied}

    sidecar = Sidecar(args.binary, home, protocol)
    terminals = []
    try:
        result["openMs"] = round(sidecar.open(workspace)[2])
        sessions = [
            sidecar.expect("POST", "/sessions", {"harnessId": "claude-code"})[0]["id"]
            for _ in range(LIVE_SESSIONS)]
        terminals = [Terminal(sidecar, session) for session in sessions]
        time.sleep(3)
        refresh = Refresh(sidecar, storage, sessions)
        refresh.start()
        result["typing"] = type_keys(terminals, KEYS)
        result["refresh"] = refresh.finish()
        if storage == "sqlite":
            reading = threading.Event()
            errors = []

            def read_history():
                try:
                    result["pageWarm"] = browse(sidecar, READS)
                    result["searchSelective"] = search(
                        sidecar, [f"Session {n}" for n in range(1, count, max(1, count // 20))], READS)
                    result["searchBroad"] = search(sidecar, WORDS, READS)
                    reading.set()
                    # Keep the store busy until the typing below is done.
                    while reading.is_set():
                        page(sidecar, q="session")
                except Exception as error:  # noqa: BLE001 - reported by the caller
                    errors.append(error)
                    reading.set()

            refresh = Refresh(sidecar, storage, sessions)
            refresh.start()
            reader = threading.Thread(target=read_history, daemon=True)
            reader.start()
            reading.wait()
            result["typingDuringSearch"] = type_keys(terminals, KEYS)
            reading.clear()
            reader.join()
            if errors:
                raise errors[0]
            result["refreshDuringSearch"] = refresh.finish()
        time.sleep(5)
        result["sidecarRssMiB"] = round(sidecar.rss() / MIB, 1)
    finally:
        for terminal in terminals:
            terminal.close()
        sidecar.stop()
    return result


def check(results):
    """The accepted budgets that these numbers can decide, for SQLite only."""
    failures = []

    def limit(run, name, value, most):
        if value > most:
            failures.append(f"{run['records']} records, run {run['run']}: {name} is {value}, limit {most}")

    sql = [run for run in results if run["storage"] == "sqlite"]
    for run in sql:
        limit(run, "warm page p95", run["pageWarm"]["p95Ms"], 100)
        limit(run, "cold page p95", run["pageCold"]["p95Ms"], 250)
        limit(run, "cold pages that failed", run["pageCold"]["stopped"], 0)
        if not run["pageCold"]["fileCacheEmptied"]:
            failures.append(f"{run['records']} records, run {run['run']}: no cold page was measured, "
                            "because the file cache could not be emptied")
        limit(run, "selective search p95", run["searchSelective"]["p95Ms"], 250)
        limit(run, "broad search p95", run["searchBroad"]["p95Ms"], 250)
        for typing in ("typing", "typingDuringSearch"):
            limit(run, f"{typing} p95", run[typing]["p95Ms"], 50)
            limit(run, f"{typing} p99", run[typing]["p99Ms"], 100)
            limit(run, f"{typing} lost keys", run[typing]["lost"], 0)
        smallest = min(other["records"] for other in sql)
        for base in sql:
            if base["run"] != run["run"] or base["records"] != smallest:
                continue
            growth = lambda name, share: round(run[name][share] - base[name][share], 2)
            for typing in ("typing", "typingDuringSearch"):
                limit(run, f"{typing} p95 growth", growth(typing, "p95Ms"), 5)
                limit(run, f"{typing} p99 growth", growth(typing, "p99Ms"), 10)
            limit(run, "sidecar memory growth in MiB",
                  round(run["sidecarRssMiB"] - base["sidecarRssMiB"], 1), 32)
    return failures


def show(report):
    """The results as a Markdown table."""
    columns = [
        ("page p95 cold", "pageCold", "p95Ms"), ("page p95 warm", "pageWarm", "p95Ms"),
        ("selective search p95", "searchSelective", "p95Ms"), ("broad search p95", "searchBroad", "p95Ms"),
        ("key p95", "typing", "p95Ms"), ("key p99", "typing", "p99Ms"),
        ("key p95, searching", "typingDuringSearch", "p95Ms"), ("key p99, searching", "typingDuringSearch", "p99Ms"),
        ("list p95", "refresh", "p95Ms"),
        ("first list bytes", "refresh", "firstResponseBytes"),
        ("peak list bytes", "refresh", "responseBytes"),
        ("peak list bytes during search", "refreshDuringSearch", "responseBytes")]
    lines = [f"{report['system']}, {report['processors']} processors, source {report['source']}", "",
             "| Storage | Records | " + " | ".join(name for name, _, _ in columns) + " | memory MiB | switch s |",
             "| --- |" + " ---: |" * (len(columns) + 3)]
    for run in report["results"]:
        cells = [str(run[part][share]) if part in run else "" for _, part, share in columns]
        cells += [str(run["sidecarRssMiB"]), str(run.get("switchSeconds", ""))]
        lines.append(f"| {run['storage']} | {run['records']} | " + " | ".join(cells) + " |")
    lines += ["", *(f"- OVER BUDGET: {failure}" for failure in report["failures"])]
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--binary", default=str(ROOT / "crates/orkworksd/target/release/orkworksd") + ".exe" * WINDOWS)
    parser.add_argument("--format", choices=["sqlite", "json", "both"], default="sqlite")
    parser.add_argument("--records", default="724,10000,100000")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--output", type=Path, help="also write the results to this file")
    args = parser.parse_args()
    args.binary = os.path.abspath(args.binary)
    with open(args.binary, "rb") as file:
        digest = hashlib.sha256(file.read()).hexdigest()
    head = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], capture_output=True, text=True)
    report = {
        "source": head.stdout.strip(), "binarySha256": digest, "system": platform.platform(),
        "machine": platform.machine(), "processors": os.cpu_count(), "results": []}
    formats = ["json", "sqlite"] if args.format == "both" else [args.format]
    for run in range(1, args.runs + 1):
        for count in map(int, args.records.split(",")):
            for storage in formats:
                with temporary_home() as home:
                    result = {"run": run, **measure(args, storage, count, home)}
                print(json.dumps(result), flush=True)
                report["results"].append(result)
    report["failures"] = check(report["results"])
    if args.output:
        args.output.write_text(json.dumps(report, indent=2) + "\n")
    print(show(report))
    return 1 if report["failures"] else 0


if __name__ == "__main__":
    sys.exit(main())
