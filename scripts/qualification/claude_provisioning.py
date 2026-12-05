"""Dormant provisioning evidence gate; no launch, release, or guest authority.

A future separately approved owner must collect live QMP, serial, stopped
image, file-identity and capacity observations. This module checks supplied
facts; it does not create a process, inspect an installed image or claim that
synthetic observations are live proof.
"""
from __future__ import annotations

from dataclasses import dataclass
from functools import wraps
from io import BytesIO
import math
from pathlib import PurePosixPath
import re
import time

from claude_guest_isolation import (
    _FIRMWARE, _profile_arguments, _read_guest, _verify_inventory_shape,
    _verify_storage_topology,
)


_GIB = 1024**3
_DISK_SIZE = 36 * _GIB
_ISO_SIZE = 5044094976
_VARS_SIZE = 540672
BLANK_DISK_SHA256 = "7af278781c0a4c4d5dc10ce1fcba2f55e5f11a3db31560f73c62d16c245772aa"
STOCK_VARS_SHA256 = "a9b2b13aba3d4629593913471af7545bd8eef1d414f33cab4c86fff7d5bc09b9"
_RESERVED = 8 * _GIB
_AUX = _GIB
_CAPACITY = {"derivation": 2 * _ISO_SIZE + _AUX,
             "provisioning": _DISK_SIZE + _ISO_SIZE + _AUX,
             "qualification": 2 * _DISK_SIZE + _AUX}
_QEMU = PurePosixPath("/usr/bin/qemu-system-x86_64")
_PHASES = ("installer-first", "disk-first")
_DEVICES = tuple(("ICH9-LPC ICH9-SMB VGA fw_cfg_io hpet i8042 ich9-ahci ide-hd isa-pcspk isa-serial "
                  "kvm-ioapic kvm-pit kvmclock kvmvapic mc146818rtc mch port92 ps2-kbd ps2-mouse "
                  "q35-pcihost vmmouse vmport ide-cd ide-cd").split()) + (
    "cfi.pflash01", "i8257", "kvm-i8259") * 2 + ("smbus-eeprom",) * 8
_DIGEST = re.compile("[0-9a-f]{64}")
_CHALLENGE = re.compile("[0-9a-f]{32}")
_INITIAL_STATE = "IMAGE_STATE_GENERALIZE_RESEAL_TO_OOBE"
_SPECIALIZED = "IMAGE_STATE_SPECIALIZE_RESEAL_TO_OOBE"
_COMPLETE = "IMAGE_STATE_COMPLETE"


def _scratch_path(scratch):
    try:
        scratch = PurePosixPath(scratch)
    except TypeError as error:
        raise ValueError("invalid private provisioning path") from error
    if (not scratch.is_absolute() or scratch == PurePosixPath("/") or ".." in scratch.parts
            or any(char in str(scratch) for char in ",\r\n\0")):
        raise ValueError("invalid private provisioning path")
    return scratch


def provisioning_arguments(executable, scratch, phase):
    """Construct only the two reviewed provisioning argv vectors, never run them."""
    scratch = _scratch_path(scratch)
    if not isinstance(executable, (str, PurePosixPath)) or PurePosixPath(executable) != _QEMU or phase not in _PHASES:
        raise ValueError("unknown provisioning executable or phase")
    first = phase == "installer-first"
    return _profile_arguments(_QEMU, scratch, (
        ("boot", scratch / "boot.raw", 2 if first else 1),
        ("installer", scratch / "installer.iso", 1 if first else 2),
        ("answer", scratch / "answer.iso", None),
    ))


def verify_provisioning_inventory(observation, expected_argv, phase):
    """Compare against the adopted 38-device provisioning shapes, including qdev roles."""
    try:
        socket_path = expected_argv[expected_argv.index("-qmp") + 1].split(",", 1)[0].removeprefix("unix:")
        scratch = PurePosixPath(socket_path).parent
        if expected_argv != provisioning_arguments(expected_argv[0], scratch, phase):
            raise ValueError("expected command is not an adopted provisioning profile")
        _verify_inventory_shape(observation, expected_argv, _DEVICES)
        expected = {"pflash0": (_FIRMWARE, "raw", True),
                    "pflash1": (str(scratch / "uefi.raw"), "raw", False),
                    "boot": (str(scratch / "boot.raw"), "raw", False),
                    "installer": (str(scratch / "installer.iso"), "raw", True),
                    "answer": (str(scratch / "answer.iso"), "raw", True)}
        qdevs = {"pflash0": "/machine/system.flash0", "pflash1": "/machine/system.flash1",
                  "boot": "boot-device", "installer": "installer-device", "answer": "answer-device"}
        _verify_storage_topology(observation, socket_path, expected, ("boot", "installer", "answer"), qdevs=qdevs)
    except (KeyError, IndexError, StopIteration, TypeError, AttributeError) as error:
        raise ValueError("malformed provisioning inventory") from error


def required_free_bytes(stage, allocated_owned_bytes):
    """Worst-case remaining owned allocations, auxiliary cap and free reserve."""
    if (not isinstance(stage, str) or stage not in _CAPACITY or type(allocated_owned_bytes) is not int
            or not 0 <= allocated_owned_bytes <= _CAPACITY[stage]):
        raise ValueError("invalid measured capacity")
    return _CAPACITY[stage] - allocated_owned_bytes + _RESERVED


@dataclass(frozen=True)
class FileEvidence:
    device: int
    inode: int
    size: int
    sha256: str

    @property
    def identity(self):
        return self.device, self.inode, self.size


@dataclass(frozen=True)
class Inputs:
    disk: FileEvidence
    variables: FileEvidence
    installer: FileEvidence
    answer: FileEvidence


@dataclass(frozen=True)
class MonitorEvidence:
    generation: int
    ordinal: int
    inventory: dict
    status: dict


@dataclass(frozen=True)
class SerialEvidence:
    generation: int
    ordinal: int
    frame: bytes


@dataclass(frozen=True)
class TerminalEvidence:
    generation: int
    ordinal: int
    events: list
    streams_settled: bool


@dataclass(frozen=True)
class StoppedEvidence:
    generation: int
    inputs: Inputs
    image_state: str
    gpt: bool
    boot_files: bool
    installed_image: bool
    # Ordered fingerprints: PK, KEK, db, dbx, collected by the future inspector.
    key_policy: tuple
    task_sha256: str | None = None
    probe_sha256: str | None = None


def _check_digest(value):
    return isinstance(value, str) and _DIGEST.fullmatch(value) is not None


def _check_inputs(inputs):
    if type(inputs) is not Inputs:
        raise ValueError("missing independently observed staged inputs")
    files = (inputs.disk, inputs.variables, inputs.installer, inputs.answer)
    for file in files:
        if (type(file) is not FileEvidence or type(file.device) is not int or file.device < 0
                or type(file.inode) is not int or file.inode <= 0 or type(file.size) is not int
                or file.size <= 0 or not _check_digest(file.sha256)):
            raise ValueError("invalid staged file identity")
    if (len({(f.device, f.inode) for f in files}) != len(files)
            or inputs.disk.size != _DISK_SIZE or inputs.variables.size != _VARS_SIZE
            or inputs.installer.size != _ISO_SIZE or not 0 < inputs.answer.size <= _AUX):
        raise ValueError("unexpected or aliased staged media")


def _fail_closed(method):
    @wraps(method)
    def call(self, *args, **kwargs):
        if self.phase == "unavailable":
            raise ValueError("provisioning evidence is unavailable")
        try:
            return method(self, *args, **kwargs)
        except Exception as error:
            self.abort()
            if isinstance(error, ValueError):
                raise
            raise ValueError("malformed provisioning evidence") from error
    return call


class ProvisioningGate:
    """One bounded evidence-only attempt, with immutable accepted input handoffs."""

    def __init__(self, challenge, scratch, initial_inputs, *, installer_sha256, answer_sha256,
                 task_sha256, probe_sha256, key_policy, clock=time.monotonic):
        if (not isinstance(challenge, str) or not _CHALLENGE.fullmatch(challenge)
                or not all(_check_digest(value) for value in (installer_sha256, answer_sha256, task_sha256, probe_sha256))
                or type(key_policy) is not tuple or len(key_policy) != 4
                or not all(_check_digest(item) for item in key_policy)):
            raise ValueError("invalid provisioning challenge or fixed artifact pin")
        _check_inputs(initial_inputs)
        if initial_inputs.disk.sha256 != BLANK_DISK_SHA256 or initial_inputs.variables.sha256 != STOCK_VARS_SHA256:
            raise ValueError("initial disk or variables do not match blank/stock pins")
        if initial_inputs.installer.sha256 != installer_sha256 or initial_inputs.answer.sha256 != answer_sha256:
            raise ValueError("staged media does not match independent approved digest pins")
        self._challenge = challenge
        self._scratch = _scratch_path(scratch)
        self._inputs = initial_inputs
        self._task_sha256 = task_sha256
        self._probe_sha256 = probe_sha256
        self._key_policy = key_policy
        self._clock = clock
        self._last_time = -math.inf
        self._deadline = self._now() + 45 * 60
        self._phase = "installer-first"
        self._launch_count = 0
        self._active = None
        self._owners = []
        self._markers = []
        self._base = None

    @property
    def phase(self):
        return self._phase

    @property
    def launch_count(self):
        return self._launch_count

    @property
    def expected_inputs(self):
        return self._inputs

    @property
    def base_inputs(self):
        return self._base

    def _now(self):
        now = self._clock()
        if type(now) not in (int, float) or not math.isfinite(now) or now < self._last_time:
            raise ValueError("invalid provisioning clock")
        self._last_time = now
        return now

    def _check_deadline(self):
        if self._now() >= self._launch_deadline:
            raise ValueError("provisioning deadline exceeded")

    @staticmethod
    def _generation(witness, expected_type, generation, ordinal):
        if (type(witness) is not expected_type or type(witness.generation) is not int
                or witness.generation != generation or type(witness.ordinal) is not int
                or witness.ordinal != ordinal):
            raise ValueError("stale provisioning observation generation or ordinal")

    def _monitor(self, witness, generation, ordinal, milestone, status_name, running):
        self._generation(witness, MonitorEvidence, generation, ordinal)
        status, observation = witness.status, witness.inventory
        if (not isinstance(status, dict) or status.get("status") != status_name
                or status.get("running") is not running or status.get("singlestep") is not False):
            raise ValueError("unexpected provisioning process status")
        if (not isinstance(observation, dict) or observation.get("challenge") != self._challenge
                or observation.get("phase") != milestone):
            raise ValueError("stale provisioning inventory")
        verify_provisioning_inventory(observation,
                                      provisioning_arguments(_QEMU, self._scratch, self.phase), self.phase)

    def abort(self):
        """Invalidate evidence; the future process owner remains responsible for cleanup."""
        self._phase = "unavailable"
        self._base = None

    @_fail_closed
    def begin(self, process, inputs, monitor, *, available_bytes, allocated_owned_bytes):
        """Admit supplied prelaunch evidence only; never release a process."""
        if (self.phase not in _PHASES or self._active is not None or self.launch_count >= 3
                or any(process is prior for prior in self._owners) or process.poll() is not None):
            raise ValueError("unexpected or reused provisioning process")
        now = self._now()
        if now >= self._deadline:
            raise ValueError("provisioning attempt budget exhausted")
        _check_inputs(inputs)
        if inputs != self.expected_inputs:
            raise ValueError("writable input handoff or staged media changed")
        if (type(available_bytes) is not int
                or available_bytes < required_free_bytes("provisioning", allocated_owned_bytes)):
            raise ValueError("insufficient measured capacity")
        self._monitor(monitor, self.launch_count + 1, 0, "boot", "prelaunch", False)
        self._launch_count += 1
        self._active = process
        self._owners.append(process)
        self._markers = []
        phase_budget = 25 * 60 if self.phase == "installer-first" else 10 * 60
        self._launch_deadline = min(self._deadline, now + phase_budget)
        return {"kind": "provisioning-phase-evidence-ready", "phase": self.phase,
                "launch": self.launch_count}

    @_fail_closed
    def observe(self, process, serial, monitor):
        """Accept a fresh owner-collected marker and live inventory, not a host command."""
        if (self._active is None or process is not self._active or process.poll() is not None):
            raise ValueError("milestone is not from the retained live process")
        self._check_deadline()
        ordinal = len(self._markers) + 1
        self._generation(serial, SerialEvidence, self.launch_count, ordinal)
        self._monitor(monitor, self.launch_count, ordinal, "teardown", "running", True)
        frame = serial.frame
        if type(frame) is not bytes or not 0 < len(frame) <= 4096 or frame.count(b"\n") != 1 or not frame.endswith(b"\n"):
            raise ValueError("unexpected serial frame boundary")
        marker = _read_guest(BytesIO(frame))
        if not isinstance(marker, dict) or marker.get("challenge") != self._challenge:
            raise ValueError("stale or malformed provisioning marker")
        kind = marker.get("kind")
        expected_sequence = ("winpe-start",) if self.phase == "installer-first" else (
            ("specialize-ready", "provision-complete") if self.launch_count == 2 else ("provision-complete",))
        if len(self._markers) >= len(expected_sequence) or kind != expected_sequence[len(self._markers)]:
            raise ValueError("unexpected or repeated provisioning milestone")
        expected = {"kind": kind, "challenge": self._challenge}
        if kind == "provision-complete":
            expected.update(build=20348, revision=587, edition="ServerStandardEval", imageState=_COMPLETE,
                            secureBoot=True, probeTaskReady=True)
            if (type(marker.get("build")) is not int or type(marker.get("revision")) is not int
                    or marker.get("secureBoot") is not True or marker.get("probeTaskReady") is not True):
                raise ValueError("incomplete provisioning completion witness")
        if marker != expected:
            raise ValueError("unexpected provisioning marker fields")
        self._markers.append(kind)

    @_fail_closed
    def settle(self, process, terminal, stopped):
        """Accept a successor or private base only after original exit and offline evidence."""
        if self._active is None or process is not self._active:
            raise ValueError("missing retained process")
        self._generation(terminal, TerminalEvidence, self.launch_count, len(self._markers) + 1)
        if terminal.streams_settled is not True:
            raise ValueError("missing stream settlement")
        terminal_events = terminal.events
        self._check_deadline()
        code = process.poll()
        if type(code) is not int or code != 0:
            raise ValueError("original process did not exit cleanly")
        if type(terminal_events) is not list or len(terminal_events) != 1:
            raise ValueError("ambiguous or missing terminal event inventory")
        event = terminal_events[0]
        if (not isinstance(event, dict) or event.get("event") != "SHUTDOWN"
                or not isinstance(event.get("data"), dict) or event["data"].get("guest") is not True):
            raise ValueError("missing matched guest-originated shutdown event")
        reason = event["data"].get("reason")
        if (type(stopped) is not StoppedEvidence or type(stopped.generation) is not int
                or stopped.generation != self.launch_count or not all(
                value is True for value in (stopped.gpt, stopped.boot_files, stopped.installed_image))
                or stopped.key_policy != self._key_policy):
            raise ValueError("incomplete independent stopped-disk or key-policy evidence")
        _check_inputs(stopped.inputs)
        previous = self.expected_inputs
        if (stopped.inputs.disk.identity != previous.disk.identity
                or stopped.inputs.variables.identity != previous.variables.identity
                or stopped.inputs.installer != previous.installer or stopped.inputs.answer != previous.answer
                or stopped.inputs.disk.sha256 == previous.disk.sha256):
            raise ValueError("stopped media identity or progress mismatch")
        markers = tuple(self._markers)
        if (self.phase == "installer-first" and markers == ("winpe-start",)
                and reason == "guest-reset" and stopped.image_state == _INITIAL_STATE):
            self._phase = "disk-first"
        elif (self.phase == "disk-first" and self.launch_count == 2 and markers == ("specialize-ready",)
              and reason == "guest-reset" and stopped.image_state == _SPECIALIZED):
            pass  # Exactly one further disk-first launch is admitted by the sequence budget.
        elif (self.phase == "disk-first"
              and markers == (("specialize-ready", "provision-complete") if self.launch_count == 2 else ("provision-complete",))
              and reason == "guest-shutdown" and stopped.image_state == _COMPLETE
              and stopped.task_sha256 == self._task_sha256 and stopped.probe_sha256 == self._probe_sha256):
            self._phase = "complete"
            self._base = stopped.inputs
        else:
            raise ValueError("unmatched Setup transition or completion")
        self._inputs = stopped.inputs
        self._active = None
        return self.phase
