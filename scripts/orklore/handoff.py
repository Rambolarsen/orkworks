"""Disposable ADR 0169 exercise. Never open a real study or an application profile."""

import hashlib
import json
import os
import re
import sqlite3
from contextlib import closing, contextmanager
from dataclasses import asdict, dataclass, replace
from pathlib import Path
from tempfile import TemporaryDirectory, gettempdir
from uuid import uuid4


class Blocked(RuntimeError):
    """No authorization. The caller may retry withdrawal, never assume success."""


@dataclass(frozen=True)
class Context:
    # Invented evidence from a trusted test driver, not discovered from the host.
    hour: int = 0
    checkout: str = "atlas"
    scope: str = "local-v1"
    eligible: bool = True
    covered: bool = True


@dataclass(frozen=True)
class Study:
    generation: str
    expires: int
    count: int = 0
    checkout: str = "atlas"
    scope: str = "local-v1"


class Handoff:
    """One synthetic profile and checkout. Only the current object holds a lease."""

    def __init__(self, root: Path, checkpoint=lambda stage: None):
        if root.resolve().parent != Path(gettempdir()).resolve():
            raise ValueError("Expected a disposable fixture directory")
        self.directory = root / "handoff"
        self.gate = self.directory / "gate.sqlite"
        self.witness = self.directory / "witness.sqlite"
        self.snapshot = self.directory / "profile.json"
        self.staging = self.directory / "pending.json"
        self.stop = self.directory / "stop"
        self.checkpoint = checkpoint
        self._lease = None

    @classmethod
    def create(cls, root):
        owner = cls(root)
        owner.directory.mkdir(mode=0o700)
        with closing(sqlite3.connect(owner.gate)) as gate:
            gate.execute("CREATE TABLE mutex (unused INTEGER)")
        with closing(sqlite3.connect(owner.witness)) as db, db:
            db.execute("CREATE TABLE current (phase TEXT, revision TEXT, digest TEXT)")
            db.execute("INSERT INTO current VALUES ('empty', ?, '')", (uuid4().hex,))
        return owner

    @contextmanager
    def _locked(self, *, gate=False):
        # Never create an absent witness. Serialize reads and writes across processes.
        try:
            # A separate, short lock lets stop register while the witness is busy.
            # Never wait for the witness while holding this lock.
            path = self.gate if gate else self.witness
            uri = path.absolute().as_uri() + "?mode=rw"
            with closing(sqlite3.connect(uri, uri=True, timeout=5 if gate else 0)) as db, db:
                db.execute("BEGIN IMMEDIATE")
                yield db
        except (sqlite3.Error, OSError) as error:
            self._lease = None
            raise Blocked("Storage unavailable") from error

    @staticmethod
    def _current(db):
        rows = db.execute("SELECT phase, revision, digest FROM current LIMIT 2").fetchall()
        if len(rows) != 1:
            raise Blocked("Invalid witness")
        phase, revision, digest = rows[0]
        if (phase not in ("empty", "reserved", "ready", "active", "denied")
                or not isinstance(revision, str) or not re.fullmatch("[0-9a-f]{32}", revision)
                or not isinstance(digest, str)
                or (digest and not re.fullmatch("[0-9a-f]{64}", digest))
                or (phase in ("ready", "active") and not digest)
                or (phase in ("empty", "denied") and digest)):
            raise Blocked("Malformed witness")
        return rows[0]

    def status(self):
        with self._locked() as db:
            return self._current(db)[0]

    def _expect(self, db, phase, revision):
        current = self._current(db)
        if self.stop.exists() or current[:2] != (phase, revision):
            self._lease = None
            raise Blocked("Stopped or stale owner")
        return current[2]

    @staticmethod
    def _validate(context, last_hour, expires):
        if (context.checkout != "atlas" or context.scope != "local-v1"
                or context.eligible is not True or context.covered is not True
                or type(context.hour) is not int or not last_hour <= context.hour < expires):
            raise Blocked("Scope, coverage or time check failed")

    def _reserve(self, phase, revision=None):
        with self._locked() as db:
            old_phase, old_revision, digest = self._current(db)
            if old_phase != phase or self.stop.exists() or (
                    revision is not None and old_revision != revision):
                raise Blocked("No matching predecessor")
            successor = uuid4().hex
            db.execute("UPDATE current SET phase='reserved', revision=?", (successor,))
        self.checkpoint("reserved")
        return successor, digest

    def _verified_bytes(self, digest):
        with self.snapshot.open("rb") as source:
            data = source.read(1025)
        if len(data) > 1024 or hashlib.sha256(data).hexdigest() != digest:
            raise Blocked("Stale or damaged snapshot")
        return data

    def _publish(self, revision, study, hour, phase):
        data = json.dumps(dict(asdict(study), revision=revision, hour=hour)).encode()
        digest = hashlib.sha256(data).hexdigest()
        with self._locked() as db:
            predecessor = self._expect(db, "reserved", revision)
            if predecessor:
                self._verified_bytes(predecessor)
            with self.staging.open("xb") as target:
                target.write(data)
                target.flush()
                os.fsync(target.fileno())
            self.staging.replace(self.snapshot)
        self.checkpoint("replaced")
        with self._locked(gate=True), self._locked() as db:
            self._expect(db, "reserved", revision)
            self._verified_bytes(digest)
            db.execute("UPDATE current SET phase=?, digest=?", (phase, digest))
        self.checkpoint("finalized")
        with self._locked() as db:
            if self._expect(db, phase, revision) != digest:
                raise Blocked("Witness changed")
            self._verified_bytes(digest)
        self.checkpoint("verified")
        if phase == "active":
            with self._locked(gate=True), self._locked() as db:
                self._expect(db, phase, revision)
                self._lease = (revision, study, hour)

    def confirm(self, context=Context()):
        """Stand in for an explicit, reviewed decision, never a startup path."""
        self._validate(context, 0, context.hour + 24)
        revision, _ = self._reserve("empty")
        self._publish(revision, Study(uuid4().hex, context.hour + 24), context.hour, "active")

    def resume(self, context=Context()):
        # Consuming ready first makes a failed validation non-replayable.
        revision, digest = self._reserve("ready")
        with self._locked() as db:
            self._expect(db, "reserved", revision)
            saved = json.loads(self._verified_bytes(digest))
            if (saved.get("checkout"), saved.get("scope")) != (context.checkout, context.scope):
                raise Blocked("Changed workspace or study")
            self._validate(context, saved["hour"], saved["expires"])
            study = Study(saved["generation"], saved["expires"], saved["count"])
        self._publish(revision, study, context.hour, "active")

    def _live(self, context):
        if self._lease is None:
            raise Blocked("No live authority")
        revision, study, hour = self._lease
        self._lease = None
        if context is not None:
            self._validate(context, hour, study.expires)
            hour = context.hour
        return revision, study, hour

    def _access(self, context, increment):
        revision, study, hour = self._live(context)
        with self._locked() as db:
            self._verified_bytes(self._expect(db, "active", revision))
            self.checkpoint("checked")
            with self._locked(gate=True):
                self._expect(db, "active", revision)
                if increment:
                    study = replace(study, count=study.count + 1)
                self._lease = (revision, study, hour)
                return study

    def inspect(self, context=None):
        return self._access(context, False)

    def record(self, context=None):
        self._access(context, True)

    def close_cleanly(self, context=None):
        previous, study, hour = self._live(context)
        revision, _ = self._reserve("active", previous)
        self._publish(revision, study, hour, "ready")

    def withdraw(self):
        """Register a stop outside the restorable file even if SQLite is busy."""
        self._lease = None
        with self._locked(gate=True):
            self.stop.touch()
        with self._locked() as db:
            self._current(db)
            db.execute("UPDATE current SET phase='denied', revision=?, digest=''", (uuid4().hex,))
        self.checkpoint("denied")
        with self._locked(gate=True), self._locked() as db:
            if self._current(db)[0] != "denied":
                raise Blocked("Cleanup superseded")
            self.snapshot.unlink(missing_ok=True)
            self.staging.unlink(missing_ok=True)
            self.stop.unlink(missing_ok=True)
            db.execute("UPDATE current SET phase='empty'")
        self.checkpoint("cleared")


if __name__ == "__main__":
    with TemporaryDirectory() as directory:
        root = Path(directory)
        first = Handoff.create(root)
        first.confirm()
        first.record()
        first.close_cleanly()
        backup = first.snapshot.read_bytes()
        second = Handoff(root)
        second.resume()
        print("Clean restart recovered synthetic count", second.inspect().count)
        second.withdraw()
        first.snapshot.write_bytes(backup)
        try:
            Handoff(root).resume()
        except Blocked:
            print("Restored pre-withdrawal backup blocked")
        else:
            raise AssertionError("Withdrawal was reversed")
