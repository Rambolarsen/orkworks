"""Startup-only behavioral fixture for the pinned Codex 0.160.0 binary."""

import base64
import errno
import hashlib
import json
import os
from pathlib import Path
import runpy
import select
import signal
import socket
import stat
import subprocess
import time
from types import SimpleNamespace


SCRIPTS = Path(__file__).resolve().parent
WireObserver = runpy.run_path(str(SCRIPTS / "qualify-codex-startup-wire.py"))["WireObserver"]
Screen = runpy.run_path(str(SCRIPTS / "qualify-codex-startup-screen.py"))["Screen"]
WIRE_CAP = 256 * 1024


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def gone(pid):
    try:
        os.killpg(pid, 0)
    except ProcessLookupError:
        return
    raise ValueError("owned process group remains")


def absent(path):
    try:
        path.lstat()
    except FileNotFoundError:
        return True
    return False


def identity(path, kind):
    info = path.lstat()
    require(info.st_uid == os.geteuid() and kind(info.st_mode), "fixture path identity")
    return (info.st_dev, info.st_ino, info.st_uid, info.st_mode)


def qualify_pair(control, isolated, healthy):
    require(control.choices and control.account and control.accepts > 0 and control.clean,
            "positive startup control incomplete")
    require(isolated.choices and not isolated.account and isolated.accepts == 0 and isolated.clean,
            "isolated startup incomplete")
    require(healthy, "listener health unconfirmed")


class Relay:
    """One nonblocking, single-threaded relay, only over two owned Unix endpoints."""
    def __init__(self, front, backend):
        require(absent(front) and len(os.fsencode(front)) < 104, "front path unavailable")
        self.front, self.backend = front, backend
        self.listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            self.listener.bind(str(front))
            front.chmod(0o600)
            self.front_identity = identity(front, stat.S_ISSOCK)
            self.listener.listen(16)
            self.listener.setblocking(False)
        except BaseException:
            self.listener.close()
            raise
        self.records = []
        self.active = []

    def assert_live(self):
        require(identity(self.front, stat.S_ISSOCK) == self.front_identity,
                "relay socket changed")

    def tick(self, timeout=0.02):
        reads = {self.listener: None}
        writes = {}
        for conn in self.active:
            for side, endpoint in enumerate(conn.endpoints):
                if endpoint is None:
                    continue
                if not conn.eof[side]:
                    reads[endpoint] = (conn, side)
                if conn.pending[side]:
                    writes[endpoint] = (conn, side)
        readable, writable, _ = select.select(list(reads), list(writes), [], timeout)
        if self.listener in readable:
            while True:
                try:
                    front, _ = self.listener.accept()
                except BlockingIOError:
                    break
                if len(self.records) >= 16:
                    front.close()
                    raise ValueError("relay connection bound")
                front.setblocking(False)
                record = SimpleNamespace(observer=WireObserver(), finished=False, forwarded=False)
                self.records.append(record)
                self.active.append(SimpleNamespace(
                    record=record, endpoints=[front, None], pending=[bytearray(), bytearray()],
                    eof=[False, False], write_closed=[False, False],
                ))
        for endpoint in readable:
            if endpoint is self.listener:
                continue
            conn, side = reads[endpoint]
            try:
                data = endpoint.recv(8192)
            except BlockingIOError:
                continue
            if not data:
                conn.eof[side] = True
                if side == 0 and conn.endpoints[1] is None:
                    conn.eof[1] = True  # bare discovery connection
                continue
            if conn.endpoints[1] is None:
                back = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                try:
                    back.settimeout(0.2)
                    back.connect(str(self.backend))
                    back.setblocking(False)
                except BaseException:
                    back.close()
                    raise
                conn.endpoints[1] = back
            direction = "client" if side == 0 else "server"
            conn.record.observer.feed(direction, data)
            pending = conn.pending[1-side]
            pending.extend(data)
            require(len(pending) <= WIRE_CAP, "relay pending bound")
            if side == 1:
                conn.record.forwarded = False
        for endpoint in writable:
            conn, side = writes[endpoint]
            try:
                count = endpoint.send(conn.pending[side])
            except BlockingIOError:
                continue
            require(count > 0, "relay write unavailable")
            del conn.pending[side][:count]
        for conn in self.active[:]:
            conn.record.forwarded = conn.record.observer.qualified and not conn.pending[0]
            if all(conn.eof) and not any(conn.pending):
                conn.record.observer.finish()
                conn.record.finished = True
                for endpoint in conn.endpoints:
                    if endpoint is not None:
                        endpoint.close()
                self.active.remove(conn)
                continue
            for side, endpoint in enumerate(conn.endpoints):
                if (endpoint is not None and conn.eof[1-side] and not conn.pending[side]
                        and not conn.write_closed[side]):
                    try:
                        endpoint.shutdown(socket.SHUT_WR)
                    except OSError as exc:
                        if exc.errno != errno.ENOTCONN:
                            raise
                    conn.write_closed[side] = True

    def close(self, clean):
        if clean:
            require(not self.active, "relay connections remain")
            self.assert_live()
        self.listener.close()
        for conn in self.active:
            for endpoint in conn.endpoints:
                if endpoint is not None:
                    endpoint.close()
        if clean:
            self.front.unlink()


def send_frame(client, message=None, close=False):
    payload = b"\x03\xe8" if close else json.dumps(message, separators=(",", ":")).encode("utf-8")
    require(len(payload) < 65536, "fixture health frame bound")
    header = bytes([0x88 if close else 0x81])
    if len(payload) < 126:
        header += bytes([0x80 | len(payload)])
    else:
        header += b"\xfe" + len(payload).to_bytes(2, "big")
    mask = os.urandom(4)
    client.sendall(header + mask + bytes(byte ^ mask[index%4] for index, byte in enumerate(payload)))


def health(relay, pump):
    require(not relay.active, "health overlaps measured traffic")
    prior = len(relay.records)
    deadline = time.monotonic() + 3
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
        client.settimeout(0.2)
        client.connect(str(relay.front))
        key = base64.b64encode(os.urandom(16))
        client.sendall(b"GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n"
                       b"Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n"
                       b"Sec-WebSocket-Key: " + key + b"\r\n\r\n")
        state = 0
        headers = bytearray()
        while time.monotonic() < deadline:
            pump()
            if select.select([client], [], [], 0)[0]:
                chunk = client.recv(8192)
                if not chunk:
                    require(state == 3, "health response ended early")
                if state == 0:
                    headers.extend(chunk)
                    require(len(headers) <= WIRE_CAP, "health header bound")
            if state == 0 and b"\r\n\r\n" in headers:
                send_frame(client, {"id": 0, "method": "initialize",
                                    "params": {"clientInfo": {"name": "orkworks-qualification",
                                                              "version": "1.0"}}})
                state = 1
            require(len(relay.records) <= prior + 1, "unexpected health connection")
            if len(relay.records) != prior + 1:
                continue
            observed = relay.records[prior]
            if state == 1 and observed.observer.initialized:
                send_frame(client, {"method": "initialized"})
                send_frame(client, {"id": 1, "method": "account/read",
                                    "params": {"refreshToken": False}})
                state = 2
            if state == 2 and observed.forwarded:
                send_frame(client, close=True)
                client.shutdown(socket.SHUT_WR)
                state = 3
            if state == 3 and observed.finished:
                break
        require(state == 3 and len(relay.records) == prior+1
                and relay.records[prior].forwarded and not relay.active,
                "fixture health unconfirmed")


def pump_peer(backend, drain_output, relay, verify):
    require(backend.poll() is None, "fixture peer exited")
    drain_output()
    if relay is not None:
        verify()
        relay.tick()
        verify()
        require(backend.poll() is None, "fixture peer exited during measurement")


def drain_arm(relay, prior, control, pump):
    pump()
    if not control:
        require(len(relay.records) == prior, "isolated startup contacted listener during drain")
    return not relay.active


def launch_tui(target, argv, env, cwd, relay, pump, control):
    import fcntl
    import pty
    import struct
    import termios

    require(not relay.active, "measured traffic overlap")
    prior = len(relay.records)
    screen = Screen()
    pid, master = pty.fork()
    if pid == 0:
        try:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
            os.chdir(cwd)
            os.execve(str(target), [str(target), *argv], env)
        finally:
            os._exit(127)
    deadline = time.monotonic() + 20
    status = None
    sent_quit = False
    saw_choices = False
    pty_eof = False
    try:
        os.set_blocking(master, False)
        while time.monotonic() < deadline:
            pump()
            if not control:
                require(len(relay.records) == prior, "isolated startup contacted listener")
            if not pty_eof and select.select([master], [], [], 0)[0]:
                try:
                    chunk = os.read(master, 8192)
                except OSError as exc:
                    if exc.errno != errno.EIO:
                        raise
                    chunk = b""
                if chunk:
                    replies = screen.feed(chunk)
                    if replies:
                        require(os.write(master, replies) == len(replies), "terminal reply incomplete")
                else:
                    pty_eof = True
            if not pty_eof and not sent_quit and screen.login_choices:
                if not control or any(r.forwarded for r in relay.records[prior:]):
                    saw_choices = True
                    require(os.write(master, b"q") == 1, "terminal quit incomplete")
                    sent_quit = True
                    deadline = time.monotonic() + 5
            if status is None:
                result, ended = os.waitpid(pid, os.WNOHANG)
                if result:
                    status = ended
                    gone(pid)
            # Wait for all already accepted traffic to settle after the process ends.
            if status is not None and pty_eof and not relay.active:
                if drain_arm(relay, prior, control, pump):
                    break
            if status is not None and not sent_quit:
                raise ValueError("TUI exited before login choices")
        require(status is not None and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0
                and sent_quit and saw_choices and pty_eof and not relay.active,
                "TUI settlement unconfirmed")
        relay.assert_live()
        records = relay.records[prior:]
        return SimpleNamespace(choices=saw_choices, account=any(r.forwarded for r in records),
                               accepts=len(records), clean=all(r.finished for r in records))
    finally:
        try:
            if status is None:
                try:
                    os.killpg(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                end = time.monotonic() + 2
                while time.monotonic() < end:
                    result, ended = os.waitpid(pid, os.WNOHANG)
                    if result:
                        status = ended
                        gone(pid)
                        break
                    time.sleep(0.02)
                require(status is not None, "TUI cleanup unconfirmed")
        finally:
            os.close(master)


def run_startup(target, home, workspace, check_identity):
    """Run only the authorized startup pair; caller retains scratch on failure."""
    codex_home = home / "c"
    codex_home.mkdir(mode=0o700)
    control_dir = codex_home / "app-server-control"
    control_dir.mkdir(mode=0o700)
    front = control_dir / "app-server-control.sock"
    alias = home / "backend.sock"
    root = Path("/private/tmp") / f"codex-daemon-{os.geteuid()}"
    physical = root / hashlib.sha256(os.fsencode(alias.parent.resolve() / alias.name)).hexdigest()
    lock = physical.with_suffix(".lock")
    require(absent(root) and absent(alias) and absent(front), "preexisting startup endpoint")
    require(len(os.fsencode(front)) < 104 and len(os.fsencode(alias)) < 104,
            "Darwin socket path bound")
    config_path = codex_home / "config.toml"
    config = (b'check_for_update_on_startup = false\ncli_auth_credentials_store = "file"\n'
              b'[features]\ndaemon_auto_start = false\nbedrock_setup_wizard = false\n')
    config_path.write_bytes(config)
    config_id = identity(config_path, stat.S_ISREG)
    home_id = identity(codex_home, stat.S_ISDIR)

    def verify_config():
        require(identity(codex_home, stat.S_ISDIR) == home_id
                and identity(config_path, stat.S_ISREG) == config_id
                and absent(codex_home / "auth.json")
                and not any(workspace.iterdir()), "fixture startup context changed")
        with config_path.open("rb") as stream:
            require(stream.read(len(config) + 1) == config, "fixture config changed")

    verify_config()
    env = {"HOME": str(home), "CODEX_HOME": str(codex_home), "LC_ALL": "C",
           "TERM": "xterm-256color", "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"}
    check_identity()
    backend = subprocess.Popen([target, "app-server", "--listen", "unix://" + str(alias)],
                               cwd=workspace, env=env, stdin=subprocess.DEVNULL,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    streams = [backend.stdout, backend.stderr]
    relay = None
    verify = None
    output_bytes = 0
    clean = False

    def drain_output():
        nonlocal output_bytes
        for stream in streams[:]:
            if select.select([stream], [], [], 0)[0]:
                chunk = os.read(stream.fileno(), 8192)
                output_bytes += len(chunk)
                require(output_bytes <= 512 * 1024, "backend output limit")
                if not chunk:
                    streams.remove(stream)

    def pump():
        pump_peer(backend, drain_output, relay, verify)

    try:
        for stream in streams:
            os.set_blocking(stream.fileno(), False)
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline and absent(alias):
            pump()
            time.sleep(0.02)
        require(not absent(alias), "fixture peer readiness deadline")
        root_id = identity(root, stat.S_ISDIR)
        require(stat.S_IMODE(root_id[3]) == 0o700, "physical socket root mode")
        alias_id = identity(alias, stat.S_ISLNK)
        require(Path(os.readlink(alias)) == physical, "unexpected backend alias")
        physical_id = identity(physical, stat.S_ISSOCK)
        lock_id = identity(lock, stat.S_ISREG)
        require(set(root.iterdir()) == {physical, lock}, "unexpected peer socket files")

        def verify_endpoints():
            check_identity()
            verify_config()
            require(identity(root, stat.S_ISDIR) == root_id
                    and identity(alias, stat.S_ISLNK) == alias_id
                    and Path(os.readlink(alias)) == physical
                    and identity(physical, stat.S_ISSOCK) == physical_id
                    and identity(lock, stat.S_ISREG) == lock_id
                    and set(root.iterdir()) == {physical, lock}, "peer endpoint identity changed")
            relay.assert_live()

        relay = Relay(front, alias)
        verify = verify_endpoints
        health(relay, pump)
        verify_endpoints()
        control = launch_tui(target, [], env, workspace, relay, pump, True)
        verify_endpoints()
        require(control.account and control.clean and control.accepts > 0, "ordinary startup control incomplete")
        health(relay, pump)
        verify_endpoints()
        isolated = launch_tui(target, ["--no-daemon"], env, workspace, relay, pump, False)
        verify_endpoints()
        health(relay, pump)
        verify_endpoints()
        qualify_pair(control, isolated, True)
        relay.close(True)
        relay = None
        os.killpg(backend.pid, signal.SIGTERM)
        deadline = time.monotonic() + 5
        while backend.poll() is None and time.monotonic() < deadline:
            drain_output()
            time.sleep(0.02)
        require(backend.returncode == 0, "peer graceful shutdown unconfirmed")
        gone(backend.pid)
        check_identity()
        require(absent(alias) and absent(physical) and absent(front)
                and identity(root, stat.S_ISDIR) == root_id, "socket cleanup unconfirmed")
        if not absent(lock):
            require(identity(lock, stat.S_ISREG) == lock_id, "fixture lock changed")
            lock.unlink()
        require(not any(root.iterdir()), "unexpected physical socket residue")
        root.rmdir()
        require(absent(root), "physical socket root remains")
        clean = True
    finally:
        try:
            if relay is not None:
                relay.close(False)
        finally:
            try:
                if backend.poll() is None:
                    try:
                        os.killpg(backend.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    try:
                        backend.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        raise ValueError("peer cleanup unconfirmed") from None
                    gone(backend.pid)
            finally:
                backend.stdout.close()
                backend.stderr.close()
    require(clean, "startup fixture incomplete")
    print("PASS paired native startup isolation and socket cleanup", flush=True)
