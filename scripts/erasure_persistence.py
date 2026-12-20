"""Disposable ADR 0145 experiment. Only use empty, test-owned temporary directories.

The caller retains a simulated OS authority across process-loss boundaries.
No native credentials, product storage, or real clock are involved.
"""
import hashlib
import hmac
import json
import os
from functools import wraps
from dataclasses import dataclass, field
from typing import Optional

from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives.ciphers.aead import AESGCM

from erasure_model import Hold, require

MAX_BYTES = 65536
EPOCH_TICKS = 100
SLOTS = ("slot0", "slot1")


def encode(value):
    data = json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()
    require(len(data) <= MAX_BYTES)
    return data


def decode(data):
    require(len(data) <= MAX_BYTES)
    try:
        value = json.loads(data)
        # Reject duplicates, noncanonical spelling, trailing bytes and NaN.
        require(encode(value) == data)
        return value
    except (ValueError, RecursionError) as error:
        raise Hold() from error


def digest(data):
    return hashlib.sha256(data).hexdigest()


def seal(key, purpose, data):
    nonce = os.urandom(12)
    return nonce + AESGCM(key).encrypt(nonce, data, purpose.encode())


def unseal(key, purpose, data):
    require(28 <= len(data) <= MAX_BYTES)
    try:
        return AESGCM(key).decrypt(data[:12], data[12:], purpose.encode())
    except (InvalidTag, ValueError) as error:
        raise Hold() from error


def unwrap(key, lineage, wrapped):
    return unseal(key, "epoch/" + lineage, bytes.fromhex(wrapped))


@dataclass(frozen=True)
class Head:
    serial: int
    selected: str
    key: bytes = field(repr=False)
    commitment: str


class Interrupted(Exception):
    pass


@dataclass
class Authority:
    """Simulated protected checkpoint, trusted time and independent test probes."""
    head: Optional[Head] = None
    locked: bool = False
    read_error: bool = False
    busy: bool = False
    capacity: int = 10 * MAX_BYTES
    now: int = 0
    high_water: int = 0
    stop: str = ""
    events: list = field(default_factory=list)
    peak: int = 0
    effects: int = 0
    # Positive evidence outside the replaceable files. Only the exact
    # committed intent can dispatch once under the simulated exclusive lock.
    undispatched: Optional[str] = None

    def check_dispatch(self, intent):
        require(self.head and not self.locked and not self.read_error)
        require(intent == self.head.commitment == self.undispatched)

    def event(self, name):
        self.events.append(name)
        if self.stop == name:
            self.stop = ""
            raise Interrupted(name)


def hold_on_io_error(operation):
    @wraps(operation)
    def guarded(*args, **kwargs):
        try:
            return operation(*args, **kwargs)
        except OSError as error:
            raise Hold() from error
    return guarded


class Experiment:
    def __init__(self, root, authority):
        self.root = root
        self.os = authority

    @property
    def slot(self):
        return self.root / self.os.head.selected

    @hold_on_io_error
    def _read(self, name):
        with (self.root / name).open("rb") as source:
            data = source.read(MAX_BYTES + 1)
        require(len(data) <= MAX_BYTES)
        return data

    def _sync_directory(self):
        fd = os.open(self.root, os.O_RDONLY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)

    @hold_on_io_error
    def _write(self, name, data, phase, *, intent=None):
        require(len(data) <= MAX_BYTES)
        event = self.os.event
        temp = self.root / "stage"
        event(phase + ".write.before")
        self._before_mutation()
        with temp.open("wb") as output:
            output.write(data)
            output.flush()
            used = sum(p.stat().st_size for p in self.root.iterdir())
            self.os.peak = max(self.os.peak, used)
            require(used <= self.os.capacity)
            event(phase + ".write.after")
            event(phase + ".flush.before")
            os.fsync(output.fileno())
            event(phase + ".flush.after")
        event(phase + ".publish.before")
        self._before_mutation()
        if phase == "effect":
            self.os.check_dispatch(intent)
            self.os.undispatched = None
            event("effect.dispatch.after")
            self._before_mutation()
        os.replace(temp, self.root / name)
        if phase == "effect":
            self.os.effects += 1
        event(phase + ".publish.after")
        event(phase + ".directory.before")
        self._sync_directory()
        event(phase + ".directory.after")
        require(self._read(name) == data)

    def _commit(self, state, key, phase):
        prior = self.os.head
        serial = prior.serial + 1 if prior else 1
        name = SLOTS[serial % 2]
        data = seal(key, f"slot/v1/{serial}/{name}", encode(state))
        self._write(name, data, phase)
        self.os.event(phase + ".anchor.before")
        self._publish_head(prior, Head(serial, name, key, digest(data)), phase)
        self.os.event(phase + ".anchor.after")
        require(self.state() == state)

    def _before_mutation(self):
        """Optional simulated exclusion check at the file mutation boundary."""

    def _publish_head(self, prior, successor, phase):
        require(self.os.head == prior and not self.os.locked)
        # Model one atomic protected update, never reconstructed from a slot.
        self.os.head = successor
        self.os.undispatched = successor.commitment if phase == "intent" else None

    def state(self):
        head = self.os.head
        require(head and not self.os.locked and not self.os.read_error)
        require(self.os.now >= self.os.high_water)
        self.os.high_water = self.os.now
        data = self._read(head.selected)
        require(digest(data) == head.commitment)
        return decode(unseal(head.key, f"slot/v1/{head.serial}/{head.selected}", data))

    @hold_on_io_error
    def enroll(self):
        require(not self.os.head and not self.os.locked and not self.os.read_error)
        require(not self.os.busy and not any(self.root.iterdir()))
        key = os.urandom(32)
        state = {}
        for lineage in ("a", "b"):
            owner = {"lineage": lineage, "epoch": 1, "records": [
                ["keeper", 1, "metadata"], ["keeper", 1, "replay"],
                ["target", 1, "metadata"], ["target", 1, "replay"],
                ["target", 1, "observation"], ["target", 1, "recommendation"]]}
            data = encode(owner)
            self._write(lineage, data, "enroll-" + lineage)
            state[lineage] = dict(epoch=1, deadline=self.os.now + EPOCH_TICKS, tokens=[],
                                  wrapped=seal(key, "epoch/" + lineage, os.urandom(32)).hex(),
                                  owner=digest(data))
        self._commit(state, key, "enroll")

    def _settled(self):
        state = self.state()
        require("job" not in state and not self.os.busy)
        for lineage in ("a", "b"):
            require(digest(self._read(lineage)) == state[lineage]["owner"])
        return state

    def backup(self, lineage):
        state = self._settled()
        require(self.os.now < state[lineage]["deadline"])
        return self._read(lineage)

    def admit(self, lineage, candidate):
        # Reject a mismatched copy before touching either installed owner.
        state = self.state()
        require("job" not in state and not self.os.busy and lineage in ("a", "b"))
        require(self.os.now < state[lineage]["deadline"])
        require(digest(candidate) == state[lineage]["owner"])
        # Matching evidence still requires a fresh complete-set check.
        require(self.backup(lineage) == candidate)

    def publish(self, captured):
        require(self.os.head is captured)
        self.backup("a")

    def read(self, lineage):
        return [record[2] for record in decode(self.backup(lineage))["records"]]

    def identities(self, lineage):
        return {record[0] for record in decode(self.backup(lineage))["records"]}

    def forget(self, transactional=True):
        state = self._settled()
        owner = decode(self.backup("a"))
        key = self.os.head.key
        secret = unwrap(key, "a", state["a"]["wrapped"])
        target = ["target", 1]
        require(target + ["metadata"] in owner["records"])
        owner["records"] = [r for r in owner["records"] if r[:2] != target]
        for match in (target[:1], target):
            state["a"]["tokens"].append(hmac.digest(secret, encode(match), "sha256").hex())
        self._begin(state, owner, key, transactional, False)

    def retire(self, lineage="a"):
        state = self._settled()
        require(lineage in ("a", "b"))
        other = "b" if lineage == "a" else "a"
        owner = decode(self._read(lineage))
        owner["epoch"] += 1
        # The protected owner swaps the wrapping key and selected digest together.
        key = os.urandom(32)
        survivor = unwrap(self.os.head.key, other, state[other]["wrapped"])
        state[other]["wrapped"] = seal(key, "epoch/" + other, survivor).hex()
        state[lineage].update(tokens=[], deadline=self.os.now + EPOCH_TICKS,
                              epoch=owner["epoch"],
                              wrapped=seal(key, "epoch/" + lineage, os.urandom(32)).hex())
        self._begin(state, owner, key, True, True)

    @hold_on_io_error
    def _begin(self, successor, owner, key, transactional, rotation):
        # An acknowledgment may have committed just before a crash. Never
        # overwrite its residual inventory until recovery finishes cleanup.
        require(not any((self.root / name).exists() for name in ("job", "stage", "preserved", "replacement")))
        # An earlier operation can leave a valid but unrelated receipt.
        owner.pop("receipt", None)
        if transactional:
            owner["receipt"] = os.urandom(16).hex()
        lineage = owner["lineage"]
        before = successor[lineage]["owner"]
        successor[lineage]["owner"] = digest(encode(owner))
        job = dict(before=before, after=owner, successor=successor, rotation=rotation)
        inventory = seal(key, "inventory/v1", encode(job))
        # Preflight a conservative reservation for all publication stages.
        require(self.os.capacity >= 8 * MAX_BYTES)
        self._write("job", inventory, "inventory")
        if rotation:
            self._write("preserved", self._read(lineage), "preserve")
            self._write("replacement", encode(owner), "replacement")
        self._commit({"job": digest(inventory)}, key, "intent")
        self._resume(job, interrupted=False)

    def _resume(self, job, interrupted):
        require(not self.os.busy)
        expected = job["successor"]
        lineage = job["after"]["lineage"]
        other = "b" if lineage == "a" else "a"
        require(digest(self._read(other)) == expected[other]["owner"])
        after = encode(job["after"])
        if job["rotation"]:
            require(digest(self._read("preserved")) == job["before"])
            require(self._read("replacement") == after)
        current = self._read(lineage)
        if digest(current) == job["before"]:
            # Restored bytes alone cannot distinguish a crash before dispatch
            # from rollback after the owner ran. Check before staging as well.
            intent = self.os.head.commitment
            self.os.check_dispatch(intent)
            self._write(lineage, after, "effect", intent=intent)
        else:
            # An interrupted loose-file removal cannot prove its own settlement.
            require(interrupted and current == after and "receipt" in job["after"])
        require(digest(self._read(lineage)) == expected[lineage]["owner"])
        self._commit(expected, self.os.head.key, "ack")
        self._cleanup()

    @hold_on_io_error
    def _cleanup(self):
        self.os.event("cleanup.before")
        for name in ("job", "preserved", "stage", "replacement"):
            self.os.event("cleanup." + name + ".before")
            self._before_mutation()
            (self.root / name).unlink(missing_ok=True)
            self.os.event("cleanup." + name + ".after")
        self._sync_directory()
        self.os.event("cleanup.after")

    def recover(self):
        state = self.state()
        if "job" in state:
            inventory = self._read("job")
            require(digest(inventory) == state["job"])
            job = decode(unseal(self.os.head.key, "inventory/v1", inventory))
            self._resume(job, interrupted=True)
        else:
            self._settled()
            self._cleanup()
