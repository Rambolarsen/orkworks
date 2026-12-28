"""Disposable SQLite model for serialized, synthetic client actions only.

One Store represents a single running authority. Clients share it. A new
Store simulates a restart without independent freshness proof. The caller
supplies an isolated TemporaryDirectory and discards it after the exercise.
"""

import sqlite3
from contextlib import closing, contextmanager
from pathlib import Path
from tempfile import gettempdir
from typing import Optional
from uuid import uuid4


class Client:
    """A client may queue a ticket but must ask the authority again at commit."""

    def __init__(self, authority):
        self.allowed = authority.allowed
        self.save = authority.save
        self.read = authority.read


class Store:
    def __init__(self, root: Path, *, checkpoint=lambda stage, generation: None):
        if Path(gettempdir()).resolve() not in root.resolve().parents:
            raise ValueError("Use a disposable fixture directory")
        self.path = root / "fixture.sqlite"
        self._checkpoint = checkpoint
        self._active = self._publishing = None
        self._unconfirmed = False
        with self._transaction() as db:
            db.execute("""CREATE TABLE IF NOT EXISTS consent (
                          id INTEGER PRIMARY KEY CHECK(id = 1),
                          pending TEXT, decision TEXT, complete TEXT,
                          withdrawn INTEGER DEFAULT 0)""")
            db.execute("""CREATE TABLE IF NOT EXISTS preview (
                          generation TEXT PRIMARY KEY, count INTEGER)""")
            # The fixture always ends the previous pair, even after a clean exit.
            db.execute("DELETE FROM preview")

    @contextmanager
    def _transaction(self):
        with closing(sqlite3.connect(self.path, timeout=0)) as db, db:
            db.execute("BEGIN IMMEDIATE")
            yield db

    def client(self):
        return Client(self)

    def _published(self, stage, ticket):
        self._checkpoint(stage, ticket)
        if self._publishing != ticket:
            raise RuntimeError("Enrollment cancelled")

    def enroll(self) -> str:
        if self._unconfirmed:
            raise RuntimeError("Retry withdrawal first")
        self._active = None
        ticket = self._publishing = uuid4().hex
        with self._transaction() as db:
            db.execute("DELETE FROM preview")
            db.execute("INSERT OR REPLACE INTO consent(id, pending) VALUES (1, ?)", (ticket,))
        self._published("pending", ticket)
        with self._transaction() as db:
            db.execute("UPDATE consent SET decision = ? WHERE pending = ?", (ticket, ticket))
        self._published("decision", ticket)
        with self._transaction() as db:
            db.execute("UPDATE consent SET complete = ? WHERE decision = ?", (ticket, ticket))
        self._published("complete", ticket)
        self._publishing = None
        self._active = ticket
        return ticket

    def withdraw(self):
        ticket = self._active
        self._active = self._publishing = None
        self._unconfirmed = True
        with self._transaction() as db:
            db.execute("UPDATE consent SET withdrawn = 1")
        self._unconfirmed = False
        self._checkpoint("denied", ticket)
        with self._transaction() as db:
            db.execute("DELETE FROM preview")

    def cleanup_pending(self) -> bool:
        with self._transaction() as db:
            return self._active is None and bool(db.execute("SELECT 1 FROM preview").fetchone())

    def rights(self, *, owner: bool) -> Optional[str]:
        """A synthetic owner check permits inspection of decision evidence only."""
        if owner is not True:
            return None
        with self._transaction() as db:
            row = db.execute(
                "SELECT withdrawn FROM consent WHERE decision IS NOT NULL"
            ).fetchone()
            if row:
                return "withdrawn" if row[0] else "granted"
            return None

    def _current(self, db, ticket):
        if self._active is None or self._active != ticket:
            return False
        if db.execute("SELECT 1 FROM consent WHERE pending = ? AND decision = ? "
                      "AND complete = ? AND withdrawn = 0", (ticket, ticket, ticket)).fetchone():
            return True
        self._active = None
        return False

    def allowed(self, ticket) -> bool:
        with self._transaction() as db:
            return self._current(db, ticket)

    def save(self, ticket, count: int) -> bool:
        if type(count) is not int or not 0 <= count < 2**63:
            raise ValueError("Expected a synthetic count")
        with self._transaction() as db:
            if not self._current(db, ticket):
                return False
            db.execute("INSERT OR REPLACE INTO preview VALUES (?, ?)", (ticket, count))
            return True

    def read(self, ticket) -> Optional[int]:
        with self._transaction() as db:
            if self._current(db, ticket):
                row = db.execute(
                    "SELECT count FROM preview WHERE generation = ?", (ticket,)
                ).fetchone()
                if row:
                    return row[0]
            return None
