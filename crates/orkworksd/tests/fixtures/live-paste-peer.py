"""Owned synthetic terminal peer for #3168. No model, network, or user input."""
import hashlib
import os
from pathlib import Path
import sys

END = b"OW_END_3168"
MAX_INPUT = 8192


def terminal_io():
    if os.name != "nt":
        import tty
        tty.setraw(0)
        return lambda: os.read(0, 1), lambda data: os.write(1, data)

    # portable-pty deliberately supplies invalid standard handles on Windows.
    # Open the attached child's console directly, not the host console.
    import ctypes as c
    from ctypes import wintypes as w

    k = c.WinDLL("kernel32", use_last_error=True)
    k.CreateFileW.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, c.c_void_p,
                              w.DWORD, w.DWORD, w.HANDLE]
    k.CreateFileW.restype = w.HANDLE
    k.GetConsoleMode.argtypes = [w.HANDLE, c.POINTER(w.DWORD)]
    k.SetConsoleMode.argtypes = [w.HANDLE, w.DWORD]
    k.ReadConsoleW.argtypes = [w.HANDLE, c.c_void_p, w.DWORD,
                               c.POINTER(w.DWORD), c.c_void_p]
    k.WriteConsoleW.argtypes = k.ReadConsoleW.argtypes

    def check(ok):
        if not ok:
            raise OSError(c.get_last_error(), "console fixture operation failed")

    handles = [k.CreateFileW(name, 0xc0000000, 3, None, 3, 0, None)
               for name in ("CONIN$", "CONOUT$")]
    if any(h in (None, c.c_void_p(-1).value) for h in handles):
        raise OSError(c.get_last_error(), "attached console unavailable")
    inp, out = handles
    mode = w.DWORD()
    check(k.GetConsoleMode(inp, c.byref(mode)))
    # Clear processed, line and echo input; enable virtual terminal input.
    check(k.SetConsoleMode(inp, (mode.value & ~7) | 0x200))
    check(k.GetConsoleMode(out, c.byref(mode)))
    check(k.SetConsoleMode(out, mode.value | 5))

    def read():
        buf = c.create_unicode_buffer(1)
        count = w.DWORD()
        check(k.ReadConsoleW(inp, buf, 1, c.byref(count), None))
        return buf[:count.value].encode("utf-8")

    def write(data):
        value = data.decode("ascii")
        count = w.DWORD()
        check(k.WriteConsoleW(out, c.c_wchar_p(value), len(value), c.byref(count), None))
        if count.value != len(value):
            raise RuntimeError("partial fixture output")

    return read, write


def publish(name, value):
    # Files are test-only phase receipts, never production mode/authority.
    temp = Path(name + ".tmp")
    temp.write_text(value, encoding="ascii")
    temp.replace(name)


def capture(read):
    data = bytearray()
    while len(data) < MAX_INPUT:
        char = read()
        if not char:
            raise RuntimeError("input closed before phase sentinel")
        data.extend(char)
        if data.endswith(END):
            return bytes(data[:-len(END)])
    raise RuntimeError("fixture input limit exceeded")


def receipt(data):
    return f"{len(data)} {hashlib.sha256(data).hexdigest()} {data.count(bytes([13]))} {data.count(bytes([10]))}"


def main():
    scenario = sys.argv[1]
    if scenario not in ("legacy", "paste", "disable", "partial", "competing", "cancel"):
        raise ValueError("unknown scenario")
    read, write = terminal_io()
    if scenario != "legacy":
        # Split the enable across child writes; host may coalesce or suppress it.
        write(b"\x1b[?20")
        write(b"04h")
    write(b"OW_PEER_READY")
    publish("ready", "ready")
    data = capture(read)
    if scenario == "disable":
        write(b"\x1b[?2004l")
    publish("phase1", receipt(data))
    if scenario != "legacy":
        publish("phase2", receipt(capture(read)))
        write(b"\x1b[?2004l")


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        publish("error", type(exc).__name__ + ": " + str(exc))
        raise
