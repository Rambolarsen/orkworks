"""Exercise the color qualification inputs against a synthetic Unix PTY child."""

import errno
import fcntl
import json
import os
import pty
import select
import struct
import subprocess
import sys
import termios
import time
from dataclasses import asdict, dataclass
from typing import Optional


PROBE = b"\x1b[c\x1b[6n\x1b]10;?\x1b\\\x1b]11;?\x1b\\"
PROBE_WINDOW_NS = 250_000_000
FIXTURE_TIMEOUT = 4
TERMINAL_SIZE = (24, 100)
TERMINAL_ENV = {
    "TERM": "xterm-256color",
    "COLORTERM": "truecolor",
    "FORCE_COLOR": "1",
    "CLICOLOR": "1",
    "TERM_PROGRAM": "OrkWorks",
}
PALETTES = {
    "light": {10: "1f1f/2323/2828", 11: "f7f7/f8f8/f9f9"},
    "dark": {10: "c9c9/cece/d6d6", 11: "1111/1313/1919"},
}
TRANSCRIPT = {
    "prompt": "Show the updated status assignment without editing any files.",
    "assistant": 'The updated assignment is:\n\n```python\nstatus = "ready"\n```\n',
    "path": "status.py",
    "before": 'status = "old"\n',
    "after": 'status = "ready"\n',
}


@dataclass(frozen=True)
class Case:
    name: str
    colorfgbg: Optional[str]
    display_palette: str
    reply_slots: tuple[int, ...] = ()
    syntax_theme: Optional[str] = None


CASES = (
    Case("fallback", None, "dark"),
    Case("hint-light", "0;15", "dark"),
    Case("hint-dark", "15;0", "dark"),
    Case("replies-light", None, "light", (10, 11)),
    Case("replies-dark", None, "dark", (10, 11)),
    Case("conflict-light", "15;0", "light", (10, 11)),
    Case("conflict-dark", "0;15", "dark", (10, 11)),
    Case("partial-light", None, "light", (11,)),
    Case("fixed-light", None, "light", (10, 11), "catppuccin-mocha"),
    Case("fixed-dark", None, "dark", (10, 11), "catppuccin-mocha"),
    Case("manual-light", None, "light"),
)

# The child owns the slave's line discipline. Its second input phase checks
# that an ordinary byte still reaches it after the terminal probe finishes.
SYNTHETIC_CHILD = r"""
import json, os, select, sys, termios, time, tty

if sys.argv[1] == "raw":
    tty.setraw(0)
    flags = termios.tcgetattr(0)
    flags[0] &= ~(termios.IXOFF | termios.IGNCR | termios.INLCR)
    flags[3] &= ~termios.ECHONL
    termios.tcsetattr(0, termios.TCSANOW, flags)

started_ns = time.clock_gettime_ns(time.CLOCK_MONOTONIC)
os.write(1, f"probe-start={started_ns}\n".encode("ascii") + bytes.fromhex(sys.argv[2]))
deadline_ns = started_ns + int(sys.argv[3])
probe_input = bytearray()
while len(probe_input) < 50:
    remaining = (deadline_ns - time.clock_gettime_ns(time.CLOCK_MONOTONIC)) / 1_000_000_000
    if remaining <= 0 or not select.select([0], [], [], remaining)[0]:
        break
    chunk = os.read(0, 50 - len(probe_input))
    if not chunk:
        break
    probe_input.extend(chunk)

os.write(1, b"\nready-for-key\n")
if not select.select([0], [], [], float(sys.argv[4]))[0]:
    sys.exit("synthetic child timed out waiting for the key")
size = os.get_terminal_size(0)
result = {
    "colorfgbg": os.environ.get("COLORFGBG"),
    "terminal_env": {key: os.environ[key] for key in json.loads(sys.argv[5])},
    "rows": size.lines,
    "cols": size.columns,
    "probe_input_hex": probe_input.hex(),
    "keystroke": os.read(0, 1).decode("ascii"),
}
os.write(1, b"\nresult=" + json.dumps(result).encode("ascii") + b"\nresult-end\n")
"""


def read_until(master: int, marker: bytes, deadline: float, initial: bytes = b"") -> bytes:
    data = bytearray(initial)
    while marker not in data:
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not select.select([master], [], [], remaining)[0]:
            raise TimeoutError(f"timed out waiting for {marker!r} on the PTY")
        try:
            chunk = os.read(master, 4096)
        except BlockingIOError:
            continue
        except OSError as error:
            if error.errno != errno.EIO:
                raise
            chunk = b""
        if not chunk:
            raise RuntimeError(f"PTY closed before {marker!r}")
        data.extend(chunk)
    return bytes(data)


def line_discipline(master: int) -> dict:
    iflag, oflag, cflag, lflag, *_ = termios.tcgetattr(master)
    input_flags = (termios.BRKINT | termios.PARMRK | termios.ISTRIP | termios.INLCR
                   | termios.IGNCR | termios.ICRNL | termios.IXON | termios.IXOFF)
    local_flags = termios.ECHO | termios.ECHONL | termios.ICANON | termios.ISIG | termios.IEXTEN
    raw_no_echo = (iflag & input_flags == 0 and lflag & local_flags == 0
                   and cflag & (termios.CSIZE | termios.PARENB) == termios.CS8)
    return {"iflag": iflag, "oflag": oflag, "cflag": cflag, "lflag": lflag, "raw_no_echo": raw_no_echo}


def run_case(case: Case, *, raw: bool = True) -> dict:
    env = dict(TERMINAL_ENV)
    if case.colorfgbg is not None:
        env["COLORFGBG"] = case.colorfgbg
    master, slave = pty.openpty()
    child = None
    try:
        os.set_blocking(master, False)
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", *TERMINAL_SIZE, 0, 0))
        child = subprocess.Popen(
            [sys.executable, "-I", "-S", "-B", "-c", SYNTHETIC_CHILD,
             "raw" if raw else "canonical", PROBE.hex(), str(PROBE_WINDOW_NS),
             str(FIXTURE_TIMEOUT), json.dumps(list(TERMINAL_ENV))],
            stdin=slave, stdout=slave, env=env,
        )
        os.close(slave)
        slave = None
        deadline = time.monotonic() + FIXTURE_TIMEOUT
        capture = read_until(master, PROBE, deadline)
        if not capture.startswith(b"probe-start="):
            raise RuntimeError("synthetic query batch is missing its start timestamp")
        stamp, query_output = capture.removeprefix(b"probe-start=").split(b"\n", 1)
        started_ns = int(stamp)
        observed_probe = query_output[:len(PROBE)]
        if observed_probe != PROBE:
            raise RuntimeError("unexpected synthetic query batch")
        flags = line_discipline(master)
        replies = []
        for slot in case.reply_slots:
            reply = f"\x1b]{slot};rgb:{PALETTES[case.display_palette][slot]}\x1b\\".encode("ascii")
            flags = line_discipline(master)
            elapsed_ns = time.clock_gettime_ns(time.CLOCK_MONOTONIC) - started_ns
            if not flags["raw_no_echo"] or not 0 <= elapsed_ns < PROBE_WINDOW_NS:
                break
            if os.write(master, reply) != len(reply):
                raise RuntimeError(f"short PTY write for OSC {slot}")
            elapsed_ns = time.clock_gettime_ns(time.CLOCK_MONOTONIC) - started_ns
            if elapsed_ns >= PROBE_WINDOW_NS:
                raise RuntimeError(f"OSC {slot} write completed after the probe deadline")
            replies.append({
                "slot": slot, "hex": reply.hex(), "elapsed_ms": elapsed_ns / 1_000_000,
                "line_discipline": flags,
            })
        read_until(master, b"ready-for-key", deadline, query_output[len(PROBE):])
        if os.write(master, b"k" if raw else b"k\n") != (1 if raw else 2):
            raise RuntimeError("short PTY write for the post-probe key")
        result = read_until(master, b"result-end", deadline)
        observed = json.loads(result.split(b"result=", 1)[1].splitlines()[0])
        if child.wait(timeout=FIXTURE_TIMEOUT) != 0:
            raise RuntimeError("synthetic child failed")
        return {
            "case": asdict(case), "query_batch_hex": observed_probe.hex(),
            "line_discipline": flags, "replies": replies, "child": observed,
        }
    finally:
        if slave is not None:
            os.close(slave)
        os.close(master)
        if child is not None and child.poll() is None:
            child.kill()
            child.wait(timeout=FIXTURE_TIMEOUT)


def main() -> None:
    cases = [run_case(case) for case in CASES]
    for case, result in zip(CASES, cases):
        replies = result["replies"]
        observed = result["child"]
        if (tuple(reply["slot"] for reply in replies) != case.reply_slots
                or observed["probe_input_hex"] != "".join(reply["hex"] for reply in replies)
                or observed["colorfgbg"] != case.colorfgbg
                or observed["terminal_env"] != TERMINAL_ENV
                or (observed["rows"], observed["cols"]) != TERMINAL_SIZE
                or observed["keystroke"] != "k"):
            raise SystemExit(f"synthetic PTY comparison failed for {case.name}")
    print(json.dumps({"source": "synthetic-pty-child", "transcript": TRANSCRIPT, "cases": cases}, indent=2))


if __name__ == "__main__":
    main()
