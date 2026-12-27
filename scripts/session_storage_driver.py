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

WINDOWS = os.name == "nt"
if WINDOWS:
    import _winapi
    import winpty  # From the package pywinpty: Python itself has no terminals on Windows.
else:
    import pty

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


# The same tool for Windows, which has no sh.
FAKE_WINDOWS_TOOL = """
import json, os, sys, threading, time, urllib.request
print("started with:", *sys.argv[1:], flush=True)
if "--help" in sys.argv or "--version" in sys.argv:
    sys.exit()
def work():
    while True:
        print("working on the next step", int(time.time()), flush=True)
        time.sleep(0.2)
threading.Thread(target=work, daemon=True).start()
for line in sys.stdin:
    if "name yourself" in line:
        session = os.environ["ORKWORKS_SESSION_ID"]
        body = {"harnessSessionId": f"native-{session}", "source": "codex_hook", "confidence": 0.98}
        urllib.request.urlopen(urllib.request.Request(
            f"http://127.0.0.1:{os.environ['ORKWORKS_PORT']}/sessions/{session}/harness-session",
            json.dumps(body).encode(), {
                "Content-Type": "application/json",
                "Authorization": f"Bearer {os.environ['ORKWORKS_REPORT_TOKEN']}"}))
"""

# What a terminal draws with. Windows puts it between the characters of a program.
DRAWING = re.compile(rb"\x1b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[=>78])")


def install_tool(folder, name):
    if WINDOWS:
        (folder / "tool.py").write_text(FAKE_WINDOWS_TOOL)
        (folder / f"{name}.cmd").write_text(f'@"{sys.executable}" "{folder / "tool.py"}" %*\n')
    else:
        (folder / name).write_text(FAKE_TOOL)
        (folder / name).chmod(0o755)


def identity(workspace):
    """The resolved path as Rust writes it, which is how OrkWorks names a workspace."""
    return "\\\\?\\" * WINDOWS + str(workspace)


class Sidecar:
    def __init__(self, binary, home, protocol):
        self.protocol = protocol
        self.connections = threading.local()
        env = {k: v for k, v in os.environ.items() if not k.startswith(("ORKWORKS_", "CODEX_"))}
        env.update(
            HOME=str(home), PATH=os.pathsep.join([str(home / "bin"), env["PATH"]]),
            PEON_ENABLED="0", RUST_LOG="warn",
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
        self.workspace = identity(workspace)
        body = {"path": str(workspace), "workspaceIdentity": self.workspace}
        return self.expect("POST", "/workspace", body)

    def rss(self):
        pid = str(self.process.pid)
        if WINDOWS:
            command = ["powershell", "-NoProfile", "-Command", f"(Get-Process -Id {pid}).WorkingSet64"]
            return int(subprocess.run(command, capture_output=True, check=True).stdout)
        shown = subprocess.run(["ps", "-o", "rss=", "-p", pid], capture_output=True, check=True)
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
            running = subprocess.run(
                ["tasklist"] if WINDOWS else ["ps", "-axo", "pid,ppid,stat,etime,args"],
                capture_output=True, text=True).stdout
            running = "\n".join(line for line in running.splitlines() if WINDOWS or "orkworks" in line)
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
                if b"\x1b[6n" in payload:
                    # Windows waits until its terminal has said where the cursor is.
                    self.send({"type": "input", "data": "\x1b[1;1R"})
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
            if not self.condition.wait_for(lambda: wanted in DRAWING.sub(b"", self.output), 10):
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
            try:
                record = json.loads(found.read_text())
                if record["lifecyclePhase"] == "ended":
                    break
            except PermissionError:
                pass  # Windows refuses to open a file while it is being replaced.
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
        (data / "events" / f"{session}.terminal").write_bytes(b"saved output\r\n" * 20)
        if index % 10 == 1:
            state = {
                "version": 2, "sessionId": session, "createdAt": moment, "state": "archived",
                "favorited": False, "archivedAt": moment, "revision": 1, "changedAt": moment}
            (states / f"{session}.json").write_text(json.dumps(state))


class OwnerTerminal:
    """A program in a terminal of its own."""

    # Windows has no signals. Python ends a process there with the signal's number.
    KILL = signal.SIGTERM if WINDOWS else signal.SIGKILL
    KILLED = signal.SIGTERM if WINDOWS else -signal.SIGKILL

    def __init__(self, command, env):
        if WINDOWS:
            # Wide, because Windows breaks long lines itself.
            self.process = winpty.PtyProcess.spawn(command, env=env, dimensions=(100, 1000))
            self.pid = self.process.pid
        else:
            self.pid, self.terminal = pty.fork()
            if self.pid == 0:
                os.execve(command[0], command, env)

    def read(self):
        """What has been shown since, or `None` at the end."""
        try:
            if WINDOWS:
                return self.process.read(65536).encode()
            # Linux reports the end as an error, macOS with an empty read.
            return os.read(self.terminal, 65536) or None
        except (OSError, EOFError):
            return None

    def enter(self, words):
        if WINDOWS:
            self.process.write(words.decode() + "\r")
        else:
            os.write(self.terminal, words + b"\n")

    def kill(self):
        with contextlib.suppress(OSError):
            os.kill(self.pid, self.KILL)

    def finish(self):
        if WINDOWS:
            return self.process.wait()
        os.close(self.terminal)
        return os.waitstatus_to_exitcode(os.waitpid(self.pid, 0)[1])


def storage_command(binary, home, *arguments, kill=None):
    """Runs the owner's command in a terminal, because it accepts nothing else, and
    types the words it asks for. `kill` is a text and the seconds after it at which the
    process is killed. Returns the exit code and the text."""
    env = {k: v for k, v in os.environ.items() if not k.startswith(("ORKWORKS_", "CODEX_"))}
    env["HOME"] = str(home)
    terminal = OwnerTerminal([binary, "workspace-storage", *map(str, arguments)], env)
    raw, shown, seen = b"", b"", 0
    while (part := terminal.read()) is not None:
        raw += part
        shown = DRAWING.sub(b"", raw)
        if kill and kill[0].encode() in shown:
            time.sleep(kill[1])
            terminal.kill()
            break
        prompt = re.search(rb'Type "([^"]+)" to continue: ?$', shown[seen:])
        if prompt:
            seen = len(shown)
            terminal.enter(prompt[1])
    return terminal.finish(), shown.decode().replace("\r", "")


def switch(binary, home, workspace):
    code, shown = storage_command(binary, home, "switch", workspace)
    if code != 0:
        raise RuntimeError(f"the switch failed:\n{shown}")


@contextlib.contextmanager
def profile_folders(home):
    """Windows gives a program its user's real profile, whatever the environment says.
    So this uses the real one, only on a hosted runner and only where nothing is lost,
    and makes its folders appear in `home`."""
    if not WINDOWS:
        yield
        return
    real = [Path.home() / name for name in (".orkworks", ".codex")]
    if os.environ.get("GITHUB_ACTIONS") != "true":
        raise RuntimeError("on Windows this writes to your own profile, so it runs only on a hosted runner")
    if any(folder.exists() for folder in real):
        raise RuntimeError(f"one of these already exists: {', '.join(map(str, real))}")
    try:
        for folder in real:
            folder.mkdir()
            _winapi.CreateJunction(str(folder), str(home / folder.name))
        yield
    finally:
        for folder in real:
            with contextlib.suppress(OSError):
                os.rmdir(home / folder.name)
            shutil.rmtree(folder, ignore_errors=True)


@contextlib.contextmanager
def temporary_home(parent=None):
    """A home with a stand-in for every coding tool. A failure shows the sidecar's log."""
    home = Path(tempfile.mkdtemp(prefix="orkworks-storage-", dir=parent)).resolve()
    try:
        (home / "bin").mkdir()
        for name in TOOLS.values():
            install_tool(home / "bin", name)
        with profile_folders(home):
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
