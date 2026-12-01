"""One orderly hosted NTFS preflight boot, under the fixture's ordinary user."""

import asyncio
from contextlib import ExitStack
import ctypes as c
from ctypes import wintypes as w
import json
from pathlib import Path
import re
import subprocess
import sys
from time import monotonic
from uuid import uuid4

SOURCE = Path(__file__).resolve().parent
# -I omits the script directory. Only the provisioning-owned source is needed.
sys.path.insert(0, str(SOURCE))

import ntfs_registry_durability as fixture
from ntfs_hosted_wire import (
    expect, frame_digest, read_frame, verify_publish_marker, verify_recovery, write_frame,
)


ANCHOR = "R:\\OrkWorksNtfs"
DRIVE = "R:\\"
BUILD = 26300
PYTHON = "3.14.10"
FRAME_SECONDS = 60
CHILD_SECONDS = 15
ERROR_LOCK_VIOLATION = 33


def _bind(dll, name, result, *args):
    fn = getattr(dll, name)
    fn.restype, fn.argtypes = result, args
    return fn


class _Dcb(c.Structure):
    _fields_ = [
        ("length", w.DWORD), ("baud", w.DWORD), ("flags", w.DWORD),
        ("reserved", w.WORD), ("xon_limit", w.WORD), ("xoff_limit", w.WORD),
        ("byte_size", c.c_ubyte), ("parity", c.c_ubyte), ("stop_bits", c.c_ubyte),
        ("xon", c.c_char), ("xoff", c.c_char), ("error", c.c_char),
        ("eof", c.c_char), ("event", c.c_char), ("reserved1", w.WORD),
    ]


class Serial:
    """Exclusive synchronous COM1 with driver and whole-frame timeouts."""

    def __init__(self):
        self._pending = bytearray()

    def __enter__(self):
        kernel = c.WinDLL("kernel32", use_last_error=True)
        handle, dword, ptr = w.HANDLE, w.DWORD, c.c_void_p
        def bind(name, result, *args):
            return _bind(kernel, name, result, *args)

        create = bind("CreateFileW", handle, w.LPCWSTR, dword, dword, ptr, dword, dword, handle)
        self._close = bind("CloseHandle", w.BOOL, handle)
        self._read = bind("ReadFile", w.BOOL, handle, ptr, dword, c.POINTER(dword), ptr)
        self._write = bind("WriteFile", w.BOOL, handle, ptr, dword, c.POINTER(dword), ptr)
        set_state = bind("SetCommState", w.BOOL, handle, c.POINTER(_Dcb))
        set_timeouts = bind("SetCommTimeouts", w.BOOL, handle, ptr)
        self._handle = create(r"\\.\COM1", fixture.GENERIC_READ | fixture.GENERIC_WRITE,
                              0, None, fixture.OPEN_EXISTING, 0, None)
        if self._handle == c.c_void_p(-1).value:
            raise c.WinError(c.get_last_error())
        try:
            # 115200 8N1, binary, enabled DTR/RTS, no software/hardware flow control.
            dcb = _Dcb(length=c.sizeof(_Dcb), baud=115200, flags=0x1011, byte_size=8,
                       xon=b'\x11', xoff=b'\x13')
            fixture._check(set_state(self._handle, c.byref(dcb)))
            # Return immediately with queued data, or wait up to one second for the first byte.
            # A write waits at most five seconds. FlushFileBuffers would have no timeout.
            timeouts = (dword * 5)(0xFFFFFFFF, 0xFFFFFFFF, 1000, 0, 5000)
            fixture._check(set_timeouts(self._handle, timeouts))
        except BaseException:
            self._close(self._handle)
            raise
        return self

    def __exit__(self, *exc):
        fixture._check(self._close(self._handle))

    def _read_chunk(self):
        buf, count = c.create_string_buffer(4096), w.DWORD()
        fixture._check(self._read(self._handle, buf, len(buf), c.byref(count), None))
        return buf.raw[:count.value]

    def readline(self, limit):
        deadline = monotonic() + FRAME_SECONDS
        while True:
            end = self._pending.find(b"\n", 0, limit)
            if end >= 0 or len(self._pending) >= limit:
                take = end + 1 if end >= 0 else limit
                line = bytes(self._pending[:take])
                del self._pending[:take]
                return line
            if monotonic() >= deadline:
                raise TimeoutError("timed out receiving a COM1 frame")
            self._pending.extend(self._read_chunk())

    def write(self, data):
        deadline = monotonic() + FRAME_SECONDS
        written = 0
        while written < len(data):
            if monotonic() >= deadline:
                raise TimeoutError("timed out sending a COM1 frame")
            chunk = data[written:]
            count = w.DWORD()
            fixture._check(self._write(self._handle, c.create_string_buffer(chunk), len(chunk),
                                       c.byref(count), None))
            if not count.value:
                raise TimeoutError("COM1 write made no progress")
            written += count.value
        return written

    def flush(self):
        # WriteFile writes to the device directly through the configured driver timeout.
        pass


def _hex_id(value, width):
    return (isinstance(value, str) and re.fullmatch(f"[0-9a-f]{{{width}}}", value)
            and value != "0" * width)


def make_scratch(receipt, volume, *, path_type=Path):
    if (not isinstance(receipt, dict)
            or receipt.keys() != {"anchor", "path", "volume", "fileId", "ancestorIds"}
            or receipt["anchor"] != ANCHOR or receipt["volume"] != volume
            or not _hex_id(volume, 16) or not _hex_id(receipt["fileId"], 32)
            or not isinstance(receipt["path"], str)
            or not isinstance(receipt["ancestorIds"], list) or len(receipt["ancestorIds"]) != 2
            or not all(_hex_id(value, 32) for value in receipt["ancestorIds"])
            or len({receipt["fileId"], *receipt["ancestorIds"]}) != 3):
        raise ValueError("invalid hosted scratch binding")
    anchor, path = path_type(ANCHOR), path_type(receipt["path"])
    fixture._verify_base_path(anchor, path)
    if str(path) != receipt["path"] or str(path.parent) != ANCHOR:
        raise ValueError("noncanonical hosted scratch path")
    return fixture.ScratchBase(anchor, path, volume, receipt["fileId"],
                               tuple(receipt["ancestorIds"]))


def _receipt(scratch):
    return {"anchor": str(scratch.anchor), "path": str(scratch.path), "volume": scratch.volume,
            "fileId": scratch.file_id, "ancestorIds": list(scratch.ancestor_ids)}


def relay_marker(serial, nonce, scratch, marker):
    frame = {"kind": "marker", "nonce": nonce, "lockError": ERROR_LOCK_VIOLATION,
             "scratch": scratch, "marker": marker}
    write_frame(serial, frame)
    ack = expect(read_frame(serial), "ack", nonce, fields=("phase", "sha256"))
    if ack["phase"] != marker["phase"] or ack["sha256"] != frame_digest(frame):
        raise ValueError("host acknowledgement does not match the paused marker")


def _verify_lock(scratch, marker):
    try:
        fixture.read_recovery(scratch, marker)
    except OSError as error:
        if error.winerror == ERROR_LOCK_VIOLATION:
            return
        raise
    raise ValueError("fixture writer does not hold the witnessed registry lock")


async def _publish(serial, nonce, volume, ancestors):
    anchor = Path(ANCHOR)
    scratch = fixture.create_base(anchor, anchor / (fixture.ROOT_PREFIX + uuid4().hex))
    if (scratch.volume, scratch.ancestor_ids) != (volume, ancestors):
        raise ValueError("hosted publication scratch binding changed")
    with fixture._parent(fixture._Windows(), scratch, first_use=True):
        pass
    receipt = _receipt(scratch)

    proc = await asyncio.create_subprocess_exec(
        sys.executable, "-I", "-B", str(SOURCE / "ntfs_hosted_guest.py"),
        "--writer", nonce, json.dumps(receipt, separators=(",", ":")),
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        limit=fixture.MAX_MARKER_BYTES, creationflags=subprocess.CREATE_NO_WINDOW,
    )
    try:
        previous = None
        for phase in ("before-move", "after-move"):
            line = await asyncio.wait_for(proc.stdout.readline(), timeout=CHILD_SECONDS)
            marker = fixture.read_marker(line, volume=volume, case="initial",
                                         nonce=nonce, previous=previous)
            if marker["phase"] != phase:
                raise ValueError("unexpected hosted publication phase")
            _verify_lock(scratch, marker)
            relay_marker(serial, nonce, receipt, marker)
            _verify_lock(scratch, marker)
            proc.stdin.write(f"continue {nonce}\n".encode("ascii"))
            await asyncio.wait_for(proc.stdin.drain(), timeout=CHILD_SECONDS)
            previous = marker
        extra, _ = await asyncio.wait_for(proc.communicate(), timeout=CHILD_SECONDS)
        if extra or proc.returncode != 0:
            raise ValueError("fixture writer did not exit cleanly")
    finally:
        if proc.returncode is None:
            # EOF disarms the paused writer. The host controls orderly VM shutdown.
            proc.stdin.close()
            await asyncio.wait_for(proc.wait(), timeout=CHILD_SECONDS)


def _writer(nonce, receipt):
    scratch = make_scratch(receipt, receipt["volume"])

    def pause(marker):
        print(json.dumps(marker, ensure_ascii=True, separators=(",", ":")), flush=True)
        if sys.stdin.readline() != f"continue {nonce}\n":
            raise ValueError("fixture writer was not released")

    fixture.publish(scratch, "initial", nonce, pause)


def _recover(arm, volume, ancestors):
    scratch = make_scratch(arm["scratch"], volume)
    if scratch.ancestor_ids != ancestors:
        raise ValueError("read-only recovery volume or anchor changed")
    marker = arm["marker"]
    if not isinstance(marker, dict) or marker.get("phase") != "after-move":
        raise ValueError("read-only recovery needs the after-move marker")
    published_nonce = marker.get("nonce")
    if (not isinstance(published_nonce, str) or published_nonce == arm["nonce"]
            or not re.fullmatch("[A-Za-z0-9-]{1,64}", published_nonce)):
        raise ValueError("read-only recovery needs a fresh boot nonce")
    before = verify_publish_marker({**marker, "phase": "before-move"}, volume=volume,
                                   nonce=published_nonce)
    verify_publish_marker(marker, volume=volume, nonce=published_nonce, previous=before)
    recovery = fixture.read_recovery(scratch, marker)
    verify_recovery(recovery, marker)
    return recovery


def _refuse_exfat():
    anchor = Path(ANCHOR)
    base = anchor / (fixture.ROOT_PREFIX + uuid4().hex)
    try:
        fixture.create_base(anchor, base)
    except ValueError as error:
        if str(error) != "fixture requires NTFS":
            raise
    else:
        raise ValueError("fixture unexpectedly admitted exFAT")
    try:
        base.lstat()
    except FileNotFoundError:
        return
    raise ValueError("non-NTFS refusal created the base")


def _verify_volume(api, witness, stack):
    kernel = c.WinDLL("kernel32", use_last_error=True)
    name_for_mount = _bind(kernel, "GetVolumeNameForVolumeMountPointW",
                           w.BOOL, w.LPCWSTR, w.LPWSTR, w.DWORD)
    volume_name = c.create_unicode_buffer(64)
    fixture._check(name_for_mount(DRIVE, volume_name, len(volume_name)))
    if volume_name.value.casefold() != witness["volumePath"].casefold():
        raise ValueError("COM1 fixture drive no longer identifies the witnessed volume")
    if witness["filesystem"] == "NTFS":
        return fixture._hold_anchor(api, Path(ANCHOR), stack)
    if api.drive(DRIVE) != fixture.DRIVE_FIXED:
        raise ValueError("COM1 fixture volume must be fixed")
    root = stack.enter_context(api.open(Path(DRIVE), fixture.GENERIC_READ, directory=True))
    filesystem = c.create_unicode_buffer(16)
    fixture._check(api.volume(root, None, 0, None, None, None, filesystem, len(filesystem)))
    if filesystem.value != "exFAT":
        raise ValueError("COM1 fixture filesystem changed")
    return None, ()


def _read_witness(path):
    with path.open("rb") as stream:
        raw = stream.read(4097)
    if len(raw) > 4096:
        raise ValueError("oversize hosted disk witness")
    witness = json.loads(raw)
    if (not isinstance(witness, dict)
            or witness.keys() != {"nonce", "serial", "mode", "filesystem", "volumePath",
                                  "userSid", "writeCache"}
            or witness["mode"] not in ("publish", "recover", "exfat")
            or witness["filesystem"] != ("exFAT" if witness["mode"] == "exfat" else "NTFS")):
        raise ValueError("invalid hosted disk witness")
    return witness


def main():
    if len(sys.argv) == 4 and sys.argv[1] == "--writer":
        _writer(sys.argv[2], json.loads(sys.argv[3]))
        return
    if len(sys.argv) != 1:
        raise ValueError("unexpected hosted guest arguments")
    version = ".".join(map(str, sys.version_info[:3]))
    if sys.platform != "win32" or sys.getwindowsversion().build != BUILD or version != PYTHON:
        raise ValueError("hosted fixture requires the pinned Windows build and Python")
    witness = _read_witness(SOURCE / "witness.json")
    api = fixture._Windows()
    if api.acl._current_user()[1] != witness["userSid"]:
        raise ValueError("fixture is not running under the witnessed ordinary user SID")
    nonce, mode = witness["nonce"], witness["mode"]
    with ExitStack() as stack:
        volume, ancestors = _verify_volume(api, witness, stack)
        serial = stack.enter_context(Serial())
        write_frame(serial, {"kind": "ready", "nonce": nonce, "serial": witness["serial"],
                             "mode": mode, "volume": volume, "filesystem": witness["filesystem"],
                             "build": BUILD, "python": PYTHON, "writeCache": witness["writeCache"]})
        if mode == "publish":
            expect(read_frame(serial), "arm", nonce)
            asyncio.run(_publish(serial, nonce, volume, ancestors))
            write_frame(serial, {"kind": "published", "nonce": nonce})
        elif mode == "recover":
            arm = expect(read_frame(serial), "arm", nonce, fields=("scratch", "marker"))
            recovery = _recover(arm, volume, ancestors)
            write_frame(serial, {"kind": "recovered", "nonce": nonce, "recovery": recovery})
        else:
            expect(read_frame(serial), "arm", nonce)
            _refuse_exfat()
            write_frame(serial, {"kind": "refused", "nonce": nonce})


if __name__ == "__main__":
    main()
