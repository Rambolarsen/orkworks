"""Offline witness simulation for the disposable experiment, never product storage.

Object identity models authenticated channels and independent launch enforcement.
Each device call is atomic. Disconnect fences an old writer synchronously.
"""
from dataclasses import dataclass
from secrets import token_hex

from erasure_persistence import Experiment, Hold, decode, digest, encode, require, unseal


def commitment(head):
    return (head.serial, digest(encode(["v1", head.serial, head.selected,
                                       head.commitment, digest(head.key)])))


@dataclass(frozen=True)
class Reservation:
    prior: tuple
    successor: tuple
    operation: str
    phase: str
    inventory: str


@dataclass(frozen=True)
class Record:
    profile: str
    current: tuple
    pending: Reservation = None


class Witness:
    def __init__(self):
        self.record = None
        self.lease = None
        self.available = True
        self.limit = 2**64 - 1

    def disconnect(self):
        self.lease = None

    def check(self, lease):
        require(self.available and lease is not None and lease is self.lease)

    def answer(self, lease, challenge, operation):
        self.check(lease)
        return challenge, lease, operation, self.record

    def reserve(self, lease, request):
        self.check(lease)
        record = self.record
        require(record.current == request.prior and record.pending in (None, request))
        require(request.successor[0] == record.current[0] + 1 <= self.limit)
        if request.phase == "intent":
            require(request.successor[0] < self.limit)  # Leave room for acknowledgment.
        self.record = Record(record.profile, record.current, request)

    def finalize(self, lease, request):
        self.check(lease)
        record = self.record
        require(record.pending == request and record.current == request.prior)
        self.record = Record(record.profile, request.successor)


@dataclass(frozen=True)
class Policy:
    device: Witness
    profile: str
    installation: object  # Test root stands in for an independently attested installation.


class Protected(Experiment):
    def __init__(self, root, authority, policy, device, writer):
        super().__init__(root, authority)
        require(policy and device and policy.device is device and writer == "writer")
        require(root == policy.installation and device.lease is None)
        require(getattr(authority, "profile", None) == policy.profile)
        require(device.available and device.record and device.record.profile == policy.profile)
        self.policy = policy
        self.device = device
        self.lease = device.lease = object()

    def enroll(self):
        # Only the separate empty-profile fixture can provision the witness.
        raise Hold()

    def _fresh(self, operation=None):
        nonce = object()
        reply = self.device.answer(self.lease, nonce, operation)
        self.device.check(self.lease)
        require(reply == (nonce, self.lease, operation, self.device.record))
        record = reply[-1]
        require(record and record.profile == self.policy.profile == self.os.profile)
        return record

    def _stable(self):
        record = self._fresh()
        require(self.os.head and not record.pending and
                record.current == commitment(self.os.head))

    def state(self):
        self._stable()
        return super().state()

    def _before_mutation(self):
        self._stable()

    def _publish_head(self, prior, successor, phase):
        self._stable()
        request = Reservation(commitment(prior), commitment(successor), token_hex(16),
                              phase, digest(self._read("job")))
        event = self.os.event
        event(phase + ".reserve.before")
        self.device.reserve(self.lease, request)
        event(phase + ".reserve.after")
        event(phase + ".reservation.before")
        require(self._fresh(request.operation).pending == request)
        event(phase + ".reservation.after")
        event(phase + ".local.before")
        self.device.check(self.lease)
        super()._publish_head(prior, successor, phase)
        event(phase + ".local.after")
        self._finish(request)

    def _job(self, expected):
        inventory = self._read("job")
        require(digest(inventory) == expected)
        return decode(unseal(self.os.head.key, "inventory/v1", inventory))

    def _finish(self, request):
        require(self._fresh(request.operation).pending == request)
        require(self.os.head and commitment(self.os.head) == request.successor)
        state = super().state()
        job = self._job(request.inventory)
        owner = job["after"]["lineage"]
        for name in ("a", "b"):
            expected = job["successor"][name]["owner"]
            if request.phase == "intent" and name == owner:
                expected = job["before"]
            require(digest(self._read(name)) == expected)
        if request.phase == "intent":
            require(state == {"job": request.inventory})
            if job["rotation"]:
                require(digest(self._read("preserved")) == job["before"])
                require(self._read("replacement") == encode(job["after"]))
        else:
            require(request.phase == "ack" and state == job["successor"])
        event = self.os.event
        event(request.phase + ".finalize.before")
        self.device.finalize(self.lease, request)
        event(request.phase + ".finalize.after")
        event(request.phase + ".readback.before")
        require(self.state() == state)
        event(request.phase + ".readback.after")
        return job

    def recover(self):
        record = self._fresh()
        if record.pending:
            job = self._finish(record.pending)
            if record.pending.phase == "intent":
                # This lease saw the first finalization. No effect could precede it.
                self._resume(job, interrupted=False)
                return
        state = self.state()
        if "job" in state:
            # A restored preimage is indistinguishable from a crash before
            # the effect. Only the exact transactional postimage proves it ran.
            after = self._job(state["job"])["after"]
            require("receipt" in after and self._read(after["lineage"]) == encode(after))
        super().recover()
