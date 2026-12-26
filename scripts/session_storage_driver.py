"""Drives the real sidecar and its maintenance command for the storage checks.

Used by measure-session-storage.py and prove-session-storage.py. Every home and
workspace is a temporary one that the caller creates.
"""

import base64
import contextlib
import http.client
import json
import os
from pathlib import Path
import pty
import random
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parent.parent
TOKEN = "qualification"
TOOLS = {
    "claude-code": "claude", "codex": "codex", "opencode": "opencode",
    "antigravity": "agy", "copilot": "copilot"}

# How each tool goes on with an ended session: by the name it gave the session, or
# in the same folder. Copilot names its sessions only through its installed hook,
# which a stand-in does not have.
RESUMED_BY = {
    "claude-code": "latest_cwd", "codex": "exact", "opencode": "latest_cwd",
    "antigravity": "latest_cwd", "copilot": None}

# A coding tool that keeps printing, as an agent does, and echoes what is typed.
# OrkWorks also runs a tool to ask for its options, and expects it to end.
FAKE_TOOL = """#!/bin/sh
echo "started with: $*"
case " $* " in *" --help "*|*" --version "*) exit;; esac
(while :; do echo "working on the next step $(date +%s)"; sleep 0.2; done) &
trap 'kill $!' EXIT
while read -r line; do case "$line" in *"name yourself"*)
    printf '{"harnessSessionId":"native-%s","source":"codex_hook","confidence":0.98}' "$ORKWORKS_SESSION_ID" |
        curl -sS -o /dev/null -X POST -d @- -H "Content-Type: application/json" \\
            -H "Authorization: Bearer $ORKWORKS_REPORT_TOKEN" \\
            "http://127.0.0.1:$ORKWORKS_PORT/sessions/$ORKWORKS_SESSION_ID/harness-session";;
esac; done
"""


class Sidecar:
    def __init__(self, binary, home, protocol):
        self.protocol = protocol
        self.connections = threading.local()
        env = {k: v for k, v in os.environ.items() if not k.startswith(("ORKWORKS_", "CODEX_"))}
        env.update(
            HOME=str(home), PATH=f"{home}/bin:{env['PATH']}", PEON_ENABLED="0", RUST_LOG="warn",
            ORKWORKS_RENDERER_TOKEN=TOKEN, ORKWORKS_OPEN_PLAN_TOKEN=TOKEN,
        )
        self.log = open(home / "sidecar.log", "ab")
        self.process = subprocess.Popen([binary], env=env, stdout=subprocess.PIPE, stderr=self.log)
        while True:
            line = self.process.stdout.readline().decode()
            if not line:
                raise RuntimeError("the sidecar stopped during startup")
            found = re.search(r"ORKWORKSD_PORT=(\d+)", line)
            if found:
                self.port = int(found[1])
                break
        # The sidecar logs to its output, and waits when nobody reads it.
        self.drain = threading.Thread(
            target=shutil.copyfileobj, args=(self.process.stdout, self.log), daemon=True)
        self.drain.start()

    def call(self, method, path, body=None, timeout=600):
        """Returns status, body bytes and the milliseconds until the last byte."""
        # One connection per thread, as the desktop does. A new one for each of the
        # thousands of requests would use up the ports of a Mac.
        connection = getattr(self.connections, "open", None)
        if connection is None:
            connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=timeout)
            self.connections.open = connection
        headers = {
            "content-type": "application/json",
            "x-orkworks-renderer-token": TOKEN,
            "x-orkworks-open-plan-token": TOKEN,
            "x-orkworks-session-read-protocol": self.protocol,
        }
        started = time.perf_counter()
        try:
            connection.request(method, path, None if body is None else json.dumps(body), headers)
            response = connection.getresponse()
            raw = response.read()
        except BaseException:
            self.connections.open = None
            connection.close()
            raise
        elapsed = (time.perf_counter() - started) * 1000
        return response.status, raw, elapsed

    def expect(self, method, path, body=None):
        status, raw, elapsed = self.call(method, path, body)
        if status != 200:
            raise RuntimeError(f"{method} {path} answered {status}: {raw[:300]!r}")
        return json.loads(raw) if raw else None, raw, elapsed

    def open(self, workspace):
        self.workspace = str(workspace)
        body = {"path": self.workspace, "workspaceIdentity": self.workspace}
        return self.expect("POST", "/workspace", body)

    def rss(self):
        shown = subprocess.run(
            ["ps", "-o", "rss=", "-p", str(self.process.pid)], capture_output=True, check=True)
        return int(shown.stdout) * 1024

    def stop(self):
        self.process.terminate()
        self.process.wait(60)
        self.drain.join(10)
        self.log.close()


class Terminal:
    """The desktop's terminal connection, with the arrival time of each output."""

    def __init__(self, sidecar, session):
        self.socket = socket.create_connection(("127.0.0.1", sidecar.port))
        self.socket.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        key = base64.b64encode(os.urandom(16)).decode()
        self.socket.sendall((
            f"GET /sessions/{session}/terminal HTTP/1.1\r\nHost: 127.0.0.1:{sidecar.port}\r\n"
            "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            f"Sec-WebSocket-Protocol: orkworks.v1, orkworks.token.{TOKEN}\r\n\r\n").encode())
        self.stream = self.socket.makefile("rb")
        if b"101" not in self.stream.readline():
            raise RuntimeError("the terminal connection was refused")
        while self.stream.readline().strip():
            pass
        self.condition = threading.Condition()
        self.output = bytearray()
        self.ready = threading.Event()
        self.closed = None
        self.messages = []
        threading.Thread(target=self.read, daemon=True).start()
        started = time.monotonic()
        if not self.ready.wait(30) or self.closed:
            state = sidecar.call("GET", "/sessions")[1].decode(errors="replace")[:2000]
            running = subprocess.run(["ps", "-axo", "pid,ppid,stat,etime,args"],
                                     capture_output=True, text=True).stdout
            running = "\n".join(line for line in running.splitlines() if "orkworks" in line)
            late = "" if self.closed or not self.ready.wait(90) else (
                f", but did after {time.monotonic() - started:.0f} seconds")
            raise RuntimeError(
                f"the terminal {self.closed or 'showed no output in 30 seconds'}{late}\n"
                f"messages: {self.messages}\nsessions: {state}\nprocesses:\n{running}")
        self.send({"type": "resize", "rows": 40, "cols": 120})

    def read(self):
        try:
            while True:
                first, second = self.stream.read(2)
                size = second & 127
                if size == 126:
                    size = struct.unpack(">H", self.stream.read(2))[0]
                elif size == 127:
                    size = struct.unpack(">Q", self.stream.read(8))[0]
                payload = self.stream.read(size)
                if first & 15 == 9:
                    self.frame(10, payload)
                    continue
                if payload.startswith(b"{"):
                    if not self.ready.is_set():
                        self.messages.append(payload.decode(errors="replace")[:300])
                    continue
                with self.condition:
                    self.output += payload
                    self.condition.notify_all()
                self.ready.set()
        except (OSError, ValueError) as error:
            if not self.ready.is_set():
                self.closed = f"closed before any output ({error})"
                self.ready.set()

    def frame(self, opcode, payload):
        mask = os.urandom(4)
        size = len(payload)
        head = bytes([128 | opcode]) + (
            bytes([128 | size]) if size < 126 else bytes([254]) + struct.pack(">H", size))
        self.socket.sendall(head + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(payload)))

    def send(self, message):
        self.frame(1, json.dumps(message).encode())

    def type(self, text):
        """Milliseconds from sending the keys until the terminal shows them."""
        wanted = text.encode()
        with self.condition:
            self.output.clear()
        started = time.perf_counter()
        self.send({"type": "input", "data": text})
        with self.condition:
            if not self.condition.wait_for(lambda: wanted in self.output, 10):
                return None
        return (time.perf_counter() - started) * 1000

    def close(self):
        self.socket.close()


def record_template(binary, home, workspace):
    """One finished record as this build writes it, so fixtures follow its schema."""
    sidecar = Sidecar(binary, home, "1")
    try:
        sidecar.open(workspace)
        session = sidecar.expect("POST", "/sessions", {"harnessId": "claude-code"})[0]["id"]
        time.sleep(1)
        sidecar.expect("DELETE", f"/sessions/{session}")
        found = list(home.glob(f".orkworks/workspaces/*/sessions/{session}.json"))[0]
        for _ in range(100):
            record = json.loads(found.read_text())
            if record["lifecyclePhase"] == "ended":
                break
            time.sleep(0.1)
        else:
            raise RuntimeError("the template session did not end")
    finally:
        sidecar.stop()
    data = found.parent.parent
    for folder in ("sessions", "events"):
        for path in (data / folder).iterdir():
            path.unlink()
    return record, data


WORDS = "port parser terminal retry cache session worktree branch review test build merge".split()


def write_history(record, data, count):
    """Ties, archived sessions, long summaries and sessions whose folder is gone."""
    generator = random.Random(1247)
    states = data / "session-state"
    states.mkdir(exist_ok=True)
    for index in range(count):
        session = f"{generator.getrandbits(128):032x}"
        # Four records share each second.
        moment = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(1_760_000_000 + index // 4))
        item = dict(record, id=session, createdAt=moment, lastActivity=moment, lastOutputAt=moment)
        item["label"] = f"Session {index} about the {generator.choice(WORDS)}"
        length = 330 if index % 10 == 0 else 12
        item["summary"] = " ".join(generator.choice(WORDS) for _ in range(length))[:2000]
        if index % 5 == 0:
            item["cwd"] = item["cwd"] + f"/removed-{index}"
        (data / "sessions" / f"{session}.json").write_text(json.dumps(item))
        (data / "events" / f"{session}.terminal").write_text("saved output\r\n" * 20)
        if index % 10 == 1:
            state = {
                "version": 2, "sessionId": session, "createdAt": moment, "state": "archived",
                "favorited": False, "archivedAt": moment, "revision": 1, "changedAt": moment}
            (states / f"{session}.json").write_text(json.dumps(state))


def storage_command(binary, home, *arguments, kill=None):
    """Runs the owner's command in a terminal, because it accepts nothing else, and
    types the words it asks for. `kill` is a text and the seconds after it at which the
    process is killed. Returns the exit code and the text."""
    child, terminal = pty.fork()
    if child == 0:
        env = {k: v for k, v in os.environ.items() if not k.startswith(("ORKWORKS_", "CODEX_"))}
        env["HOME"] = str(home)
        os.execve(binary, ["orkworksd", "workspace-storage", *map(str, arguments)], env)
    shown, seen = b"", 0
    while True:
        try:
            part = os.read(terminal, 65536)
        except OSError:  # Linux reports the end this way, macOS with an empty read.
            break
        if not part:
            break
        shown += part
        if kill and kill[0].encode() in shown:
            time.sleep(kill[1])
            with contextlib.suppress(ProcessLookupError):
                os.kill(child, signal.SIGKILL)
            break
        prompt = re.search(rb'Type "([^"]+)" to continue: $', shown[seen:])
        if prompt:
            seen = len(shown)
            os.write(terminal, prompt[1] + b"\n")
    os.close(terminal)
    return os.waitstatus_to_exitcode(os.waitpid(child, 0)[1]), shown.decode().replace("\r", "")


def switch(binary, home, workspace):
    code, shown = storage_command(binary, home, "switch", workspace)
    if code != 0:
        raise RuntimeError(f"the switch failed:\n{shown}")


@contextlib.contextmanager
def temporary_home(parent=None):
    """A home with a stand-in for every coding tool. A failure shows the sidecar's log."""
    home = Path(tempfile.mkdtemp(prefix="orkworks-storage-", dir=parent)).resolve()
    try:
        (home / "bin").mkdir()
        for name in TOOLS.values():
            (home / "bin" / name).write_text(FAKE_TOOL)
            (home / "bin" / name).chmod(0o755)
        yield home
    except Exception:
        with contextlib.suppress(OSError):
            print((home / "sidecar.log").read_text()[-3000:], file=sys.stderr)
        raise
    finally:
        shutil.rmtree(home, ignore_errors=True)


def create_project(home, name="project"):
    workspace = home / name
    workspace.mkdir()
    git = ["git", "-C", str(workspace), "-c", "user.name=x", "-c", "user.email=x@example.com"]
    subprocess.run([*git, "init", "-q", "-b", "main"], check=True)
    subprocess.run([*git, "commit", "-q", "--allow-empty", "-m", "start"], check=True)
    return workspace
