"""Offline command and evidence checks for the no-NIC Claude trial guest.

The caller owns the running QEMU process and QMP stream. This module does
not create, boot, or shut down a guest.
"""
from ipaddress import IPv4Address
import json
from pathlib import Path
import re
import socket


_MAX_FRAME_BYTES = 4096
_MAX_MONITOR_CHARS = 64 * 1024
_CHALLENGE = re.compile(r"[0-9a-f]{32}")
_DEVICE_LINE = re.compile(r'^dev:\s+([A-Za-z0-9_.-]+),\s+id\s+"[^"]*"(?:\s.*)?$')
_DEVICE_TYPE = re.compile(r"[A-Za-z0-9_.-]+")


def qemu_arguments(executable, scratch, boot_disk, input_image):
    """Build the only allowed preflight boot command from staged paths."""
    paths = [Path(value) for value in (executable, scratch, boot_disk, input_image)]
    if any(not path.is_absolute() or ".." in path.parts or
           any(char in str(path) for char in ",\r\n\0") for path in paths):
        raise ValueError("invalid QEMU fixture path")
    executable, scratch, boot_disk, input_image = paths
    if (executable.name != "qemu-system-x86_64" or boot_disk != scratch / "boot.raw"
            or input_image.suffix != ".iso" or len(set(paths)) != len(paths)):
        raise ValueError("unexpected staged QEMU inputs")

    args = [
        str(executable), "-machine", "q35,smm=on", "-accel", "kvm", "-cpu", "host",
        "-m", "8192", "-smp", "4", "-S", "-nodefaults", "-nic", "none",
        "-display", "none", "-monitor", "none", "-no-reboot",
        "-qmp", f"unix:{scratch / 'qmp.sock'},server=on,wait=off",
        "-serial", f"file:{scratch / 'com1.log'}",
        "-device", "VGA",
        "-drive", "if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.secboot.fd",
        "-drive", f"if=pflash,format=raw,unit=1,file={scratch / 'uefi.raw'}",
    ]

    for role, path, cdrom in (("boot", boot_disk, False), ("input", input_image, True)):
        backend = {"driver": "file", "filename": str(path), "node-name": role + "-file"}
        image = {"driver": "raw", "file": role + "-file", "node-name": role}
        if cdrom:
            backend["read-only"] = image["read-only"] = True
        device = "ide-cd,bus=ide.1" if cdrom else "ide-hd,bus=ide.0,bootindex=1"
        args.extend(("-blockdev", json.dumps(backend), "-blockdev", json.dumps(image),
                     "-device", f"{device},drive={role},id={role}-device"))
    return args


def monitor_inventory(observed_argv, qmp, *, challenge, phase):
    """Read the two pinned, observational QMP commands through the owner."""
    if not isinstance(challenge, str) or not _CHALLENGE.fullmatch(challenge) or phase not in ("boot", "teardown"):
        raise ValueError("invalid monitor observation context")
    tree = qmp("human-monitor-command", **{"command-line": "info qtree"})
    network = qmp("human-monitor-command", **{"command-line": "info network"})
    if any(not isinstance(output, str) or len(output) > _MAX_MONITOR_CHARS
           for output in (tree, network)):
        raise ValueError("invalid QEMU monitor response")
    devices = []
    for row in tree.splitlines():
        row = row.strip()
        if row.startswith("dev:"):
            matched = _DEVICE_LINE.fullmatch(row)
            if not matched:
                raise ValueError("unsupported QEMU device row")
            devices.append(matched[1])
    if not devices:
        raise ValueError("QEMU reported no device inventory")
    return {"argv": list(observed_argv), "devices": devices, "challenge": challenge,
            "phase": phase, "networkClients": network.strip().splitlines()}


def verify_inventory(observation, expected_argv, allowed_devices):
    """Compare effective arguments and the full device count with approved inputs."""
    allowed = list(allowed_devices)
    if not allowed or any(not isinstance(item, str) or not _DEVICE_TYPE.fullmatch(item) for item in allowed):
        raise ValueError("missing or malformed approved QEMU device inventory")
    if not isinstance(observation, dict) or set(observation) != {
        "argv", "devices", "networkClients", "challenge", "phase",
    }:
        raise ValueError("invalid QEMU inventory")
    if observation["argv"] != expected_argv or observation["networkClients"] != []:
        raise ValueError("unexpected QEMU configuration or active network backend")
    devices = observation["devices"]
    if not isinstance(devices, list) or any(not isinstance(item, str) for item in devices):
        raise ValueError("invalid QEMU device list")
    if sorted(devices) != sorted(allowed):
        raise ValueError("unexpected QEMU device inventory")


class HostCanary:
    """One owned listener with positive controls and a connection count."""

    def __init__(self, address, *, challenge):
        if not isinstance(address, str) or str(IPv4Address(address)) != address or address == "0.0.0.0":
            raise ValueError("expected one explicit host IPv4 address")
        if not isinstance(challenge, str) or not _CHALLENGE.fullmatch(challenge):
            raise ValueError("invalid canary boot challenge")
        self._challenge = challenge
        self._socket = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        try:
            self._socket.bind((address, 0))
            self._socket.listen(8)
        except OSError:
            self._socket.close()
            raise
        self.address = self._socket.getsockname()
        self._unexpected = 0
        self._before = None

    def __enter__(self):
        try:
            self._before = self._checkpoint()
        except OSError:
            self._socket.close()
            raise
        return self

    def __exit__(self, *_error):
        self._socket.close()

    def _checkpoint(self):
        self._socket.settimeout(1)
        with socket.create_connection(self.address, timeout=1) as control:
            expected = control.getsockname()
            for _ in range(8):
                candidate, peer = self._socket.accept()
                candidate.close()
                if peer == expected:
                    return True
                self._unexpected += 1
        return False

    def evidence(self):
        """Add a second positive control after collecting the guest receipt."""
        if self._before is None:
            raise ValueError("host canary evidence is unavailable or already consumed")
        before = self._before
        self._before = None
        after = self._checkpoint()
        self._socket.setblocking(False)
        for _ in range(8):
            try:
                candidate, _peer = self._socket.accept()
            except BlockingIOError:
                break
            candidate.close()
            self._unexpected += 1
        return {"reachableBefore": before, "reachableAfter": after,
                "guestConnections": self._unexpected, "challenge": self._challenge,
                "endpoint": list(self.address)}


def _unique_fields(pairs):
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise ValueError("duplicate guest receipt field")
    return fields


def _read_guest(stream):
    line = stream.readline(_MAX_FRAME_BYTES)
    if len(line) > _MAX_FRAME_BYTES or not line.endswith(b"\n"):
        raise ValueError("incomplete or oversized guest receipt")
    try:
        return json.loads(line.decode("ascii"), object_pairs_hook=_unique_fields)
    except (ValueError, RecursionError) as error:
        raise ValueError("invalid guest receipt") from error


def _zero(value):
    return type(value) is int and value == 0


def verify_isolation(stream, *, challenge, expected_build, expected_argv, allowed_devices,
                     boot, teardown, canary, canary_endpoint):
    """Check evidence supplied by the controller that retains the live guest handle."""
    if not isinstance(challenge, str) or not _CHALLENGE.fullmatch(challenge):
        raise ValueError("invalid current boot challenge")
    if type(expected_build) is not int or expected_build <= 0:
        raise ValueError("invalid expected guest OS build")
    for phase, observation in (("boot", boot), ("teardown", teardown)):
        verify_inventory(observation, expected_argv, allowed_devices)
        if observation["challenge"] != challenge or observation["phase"] != phase:
            raise ValueError("QEMU inventory belongs to another boot or phase")
    if (not isinstance(canary_endpoint, list) or len(canary_endpoint) != 2
            or not isinstance(canary_endpoint[0], str) or type(canary_endpoint[1]) is not int
            or not 0 < canary_endpoint[1] <= 65535):
        raise ValueError("invalid expected canary endpoint")
    address = IPv4Address(canary_endpoint[0])
    if str(address) != canary_endpoint[0] or address.is_unspecified or address.is_loopback:
        raise ValueError("expected a non-loopback canary endpoint")
    if (not isinstance(canary, dict) or set(canary) != {
            "reachableBefore", "reachableAfter", "guestConnections", "challenge", "endpoint"}
            or canary["reachableBefore"] is not True or canary["reachableAfter"] is not True
            or canary["challenge"] != challenge or canary["endpoint"] != canary_endpoint
            or not _zero(canary["guestConnections"])):
        raise ValueError("live host canary observation is incomplete")
    guest = _read_guest(stream)
    fields = {"kind", "challenge", "build", "loopbackExchange", "activeAdapters", "externalRoutes",
              "canary", "canaryEndpoint"}
    if not isinstance(guest, dict) or set(guest) != fields:
        raise ValueError("unexpected guest receipt fields")
    if (guest["kind"] != "guest-isolation" or guest["challenge"] != challenge
            or type(guest["build"]) is not int or guest["build"] != expected_build
            or guest["loopbackExchange"] is not True or not _zero(guest["activeAdapters"])
            or not _zero(guest["externalRoutes"]) or guest["canary"] != "unreachable"
            or guest["canaryEndpoint"] != canary_endpoint):
        raise ValueError("guest isolation could not be verified")
    return {"kind": "guest-isolation-verified", "build": expected_build, "challenge": challenge}
