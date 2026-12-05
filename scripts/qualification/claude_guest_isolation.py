"""Offline command and evidence checks for the no-NIC Claude trial guest.

The caller owns the running QEMU process and QMP stream. This module does
not create, boot, or shut down a guest.
"""
from collections import Counter
from ipaddress import IPv4Address
import json
from pathlib import PurePosixPath
import re
import socket


_MAX_FRAME_BYTES = 4096
_MAX_MONITOR_CHARS = 64 * 1024
_CHALLENGE = re.compile(r"[0-9a-f]{32}")
_DEVICE_LINE = re.compile(r'^dev:\s+([A-Za-z0-9_.-]+),\s+id\s+"[^"]*"(?:\s.*)?$')
_DEVICE_TYPE = re.compile(r"[A-Za-z0-9_.-]+")
_FIRMWARE = "/usr/share/OVMF/OVMF_CODE_4M.secboot.fd"


def qemu_arguments(executable, scratch, boot_disk, input_image):
    """Build the only allowed preflight boot command from staged paths."""
    try:
        paths = [PurePosixPath(value) for value in (executable, scratch, boot_disk, input_image)]
    except TypeError as error:
        raise ValueError("invalid QEMU fixture path") from error
    if any(not path.is_absolute() or ".." in path.parts or
           any(char in str(path) for char in ",\r\n\0") for path in paths):
        raise ValueError("invalid QEMU fixture path")
    executable, scratch, boot_disk, input_image = paths
    if (executable.name != "qemu-system-x86_64" or boot_disk != scratch / "boot.raw"
            or input_image.suffix != ".iso" or len(set(paths)) != len(paths)):
        raise ValueError("unexpected staged QEMU inputs")

    return _profile_arguments(executable, scratch, (("boot", boot_disk, 1), ("probe", input_image, None)))


def _profile_arguments(executable, scratch, media):
    """Shared fixed QEMU machine and deterministic block-device construction."""
    args = [
        str(executable), "-machine", "pc-q35-8.2,smm=on",
        "-global", "driver=cfi.pflash01,property=secure,value=on",
        "-accel", "kvm", "-cpu", "host",
        "-m", "8192", "-smp", "4", "-S", "-nodefaults", "-nic", "none",
        "-display", "none", "-monitor", "none", "-no-reboot",
        "-qmp", f"unix:{scratch / 'qmp.sock'},server=on,wait=off",
        "-serial", f"file:{scratch / 'com1.log'}",
        "-device", "VGA",
        "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={_FIRMWARE}",
        "-drive", f"if=pflash,format=raw,unit=1,file={scratch / 'uefi.raw'}",
    ]

    for index, (role, path, priority) in enumerate(media):
        cdrom = role != "boot"
        backend = {"driver": "file", "filename": str(path), "node-name": role + "-file"}
        image = {"driver": "raw", "file": role + "-file", "node-name": role}
        if cdrom:
            backend["read-only"] = image["read-only"] = True
        device = f"{'ide-cd' if cdrom else 'ide-hd'},bus=ide.{index},drive={role},id={role}-device"
        if priority is not None:
            device += f",bootindex={priority}"
        args.extend(("-blockdev", json.dumps(backend), "-blockdev", json.dumps(image),
                     "-device", device))
    return args


def monitor_inventory(observed_argv, qmp, *, challenge, phase):
    """Read the pinned observational QMP commands through the owner."""
    if not isinstance(challenge, str) or not _CHALLENGE.fullmatch(challenge) or phase not in ("boot", "teardown"):
        raise ValueError("invalid monitor observation context")
    tree = qmp("human-monitor-command", **{"command-line": "info qtree"})
    network = qmp("human-monitor-command", **{"command-line": "info network"})
    if any(not isinstance(output, str) or len(output) > _MAX_MONITOR_CHARS
           for output in (tree, network)):
        raise ValueError("invalid QEMU monitor response")
    devices = []
    secure_flash = []
    for row in tree.splitlines():
        row = row.strip()
        if row.startswith("dev:"):
            matched = _DEVICE_LINE.fullmatch(row)
            if not matched:
                raise ValueError("unsupported QEMU device row")
            devices.append(matched[1])
            if devices[-1] == "cfi.pflash01":
                secure_flash.append(None)
        elif devices and devices[-1] == "cfi.pflash01" and row.startswith("secure = "):
            if secure_flash[-1] is not None:
                raise ValueError("duplicate flash security property")
            secure_flash[-1] = row == "secure = true"
    if not devices:
        raise ValueError("QEMU reported no device inventory")
    return {"argv": list(observed_argv), "devices": devices, "challenge": challenge,
            "phase": phase, "networkClients": network.strip().splitlines(),
            "secureFlash": secure_flash, "blocks": qmp("query-block"),
            "nodes": qmp("query-named-block-nodes"), "chardev": qmp("query-chardev")}


def _verify_inventory_shape(observation, expected_argv, allowed_devices):
    """Compare effective arguments and the full device count with approved inputs."""
    if isinstance(allowed_devices, (str, bytes)):
        raise ValueError("malformed approved QEMU device inventory")
    try:
        allowed = list(allowed_devices)
    except TypeError as error:
        raise ValueError("malformed approved QEMU device inventory") from error
    if not allowed or any(not isinstance(item, str) or not _DEVICE_TYPE.fullmatch(item) for item in allowed):
        raise ValueError("missing or malformed approved QEMU device inventory")
    if not isinstance(observation, dict) or set(observation) != {
        "argv", "devices", "networkClients", "challenge", "phase",
        "secureFlash", "blocks", "nodes", "chardev",
    }:
        raise ValueError("invalid QEMU inventory")
    if observation["argv"] != expected_argv or observation["networkClients"] != []:
        raise ValueError("unexpected QEMU configuration or active network backend")
    devices = observation["devices"]
    if not isinstance(devices, list) or any(not isinstance(item, str) for item in devices):
        raise ValueError("invalid QEMU device list")
    if sorted(devices) != sorted(allowed):
        raise ValueError("unexpected QEMU device inventory")


def verify_inventory(observation, expected_argv, allowed_devices):
    """Verify only the adopted qualification profile, not provisioning."""
    _verify_inventory_shape(observation, expected_argv, allowed_devices)
    try:
        _verify_backends(observation, expected_argv)
    except (KeyError, IndexError, StopIteration, TypeError, AttributeError) as error:
        raise ValueError("malformed QEMU backend inventory") from error


def _verify_backends(observation, argv):
    """Check the measured qualification storage and private channel topology."""
    socket_path = argv[argv.index("-qmp") + 1].split(",", 1)[0].removeprefix("unix:")
    scratch = PurePosixPath(socket_path).parent
    configured_nodes = (
        json.loads(argv[i + 1]) for i, flag in enumerate(argv) if flag == "-blockdev"
    )
    probe = next(node["filename"] for node in configured_nodes if node["node-name"] == "probe-file")
    if argv != qemu_arguments(argv[0], scratch, scratch / "boot.raw", probe):
        raise ValueError("expected command does not match the pinned qualification profile")
    expected = {
        "pflash0": (_FIRMWARE, "raw", True),
        "pflash1": (str(scratch / "uefi.raw"), "raw", False),
        "boot": (str(scratch / "boot.raw"), "raw", False),
        "probe": (probe, "raw", True),
    }

    _verify_storage_topology(observation, socket_path, expected, ("boot", "probe"))


def _verify_storage_topology(observation, socket_path, expected, named_roles, *, qdevs=None):
    """Check exact named/raw/file roles and the two private character backends."""
    def storage(row):
        if (type(row["ro"]) is not bool or not _zero(row["backing_file_depth"])
                or row.get("backing_file") is not None):
            raise ValueError("unexpected QEMU backing or access mode")
        return row["file"], row["drv"], row["ro"]

    flashes = observation["secureFlash"]
    if not isinstance(flashes, list) or len(flashes) != 2 or not all(value is True for value in flashes):
        raise ValueError("QEMU secure flash is unavailable")

    blocks = observation["blocks"]
    if not isinstance(blocks, list) or len(blocks) != len(expected):
        raise ValueError("unexpected attached QEMU blocks")
    attached, raw_names = {}, {}
    for block in blocks:
        inserted = block["inserted"]
        device = block["device"]
        if device in ("pflash0", "pflash1"):
            name = device
        elif device == "" and inserted["node-name"] in named_roles:
            name = inserted["node-name"]
        else:
            raise ValueError("unexpected attached QEMU block identity")
        if name in attached or (qdevs is not None and block["qdev"] != qdevs[name]):
            raise ValueError("unexpected attached QEMU device identity")
        attached[name] = storage(inserted)
        raw_names[name] = inserted["node-name"]
    if attached != expected or any(not isinstance(name, str) or not name
                                   for name in raw_names.values()):
        raise ValueError("unexpected attached QEMU media")
    if any(raw_names[role] != role for role in named_roles):
        raise ValueError("unexpected named fixture media")

    nodes = observation["nodes"]
    expected_nodes = Counter(
        (filename, driver, read_only)
        for filename, _, read_only in expected.values() for driver in ("raw", "file")
    )
    if not isinstance(nodes, list) or len(nodes) != sum(expected_nodes.values()):
        raise ValueError("unexpected QEMU block node count")
    if any(not isinstance(node["node-name"], str) or not node["node-name"] for node in nodes):
        raise ValueError("invalid QEMU block node identity")
    observed_nodes = {node["node-name"]: storage(node) for node in nodes}
    if len(observed_nodes) != len(nodes) or Counter(observed_nodes.values()) != expected_nodes:
        raise ValueError("unexpected QEMU block nodes")
    for role, raw_name in raw_names.items():
        if observed_nodes.get(raw_name) != expected[role]:
            raise ValueError("attached QEMU block and named node disagree")
    for role in named_roles:
        filename, _, read_only = expected[role]
        if observed_nodes.get(role + "-file") != (filename, "file", read_only):
            raise ValueError("unexpected named fixture file node")

    chars = observation["chardev"]
    if not isinstance(chars, list) or len(chars) != 2 or any(
            char["frontend-open"] is not True for char in chars):
        raise ValueError("unexpected QEMU character backend")
    if {char["label"]: char["filename"] for char in chars} != {
        "compat_monitor0": f"unix:{socket_path},server=on", "serial0": "file",
    }:
        raise ValueError("unexpected QEMU character backend")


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
