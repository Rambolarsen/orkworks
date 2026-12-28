"""Single invented case for the disposable Linux image. No host listener."""

import os
import socket
import struct
import sys


def respond(request, operation):
    if len(request) != 8:
        return None
    value = operation(*struct.unpack(">ii", request))
    if not -(2**31) <= value < 2**31:
        return None
    return b"i" + struct.pack(">i", value)


def serve_once(stream, operation):
    request = bytearray()
    while len(request) <= 8:
        chunk = stream.recv(9 - len(request))
        if not chunk:
            reply = respond(request, operation)
            if reply is not None:
                stream.sendall(reply)
            return
        request.extend(chunk)


def load_drivers():
    for index in range(3):
        args = ["insmod", f"/drivers/{index}.ko"]
        if os.spawnv(os.P_WAIT, "/usr/bin/kmod", args) != 0:
            raise RuntimeError("missing guest transport")


def main():
    # The builder installs this entry point only in the guest initramfs.
    if sys.platform != "linux" or os.getpid() != 1 or sys.argv[0] != "/init":
        raise RuntimeError("guest init only")
    load_drivers()
    os.setgroups([])
    os.setgid(65534)
    os.setuid(65534)
    from .add import add
    with socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM) as server:
        server.bind((socket.VMADDR_CID_ANY, 4162))
        server.listen(1)
        stream, _ = server.accept()
        with stream:
            stream.settimeout(10)
            serve_once(stream, add)
    # The external owner must destroy the guest after this one request.
    import time
    while True:
        time.sleep(3600)
