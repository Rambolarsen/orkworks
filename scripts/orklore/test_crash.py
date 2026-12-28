"""Terminate a fixture authority immediately after each committed write."""

import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from contextlib import closing
from pathlib import Path

from fixture_store import Store


_CHILD = """
import os
import sys
from pathlib import Path

sys.path.insert(0, sys.argv[1])
from fixture_store import Store

def checkpoint(stage, ticket):
    if stage == sys.argv[3]:
        os._exit(73)

store = Store(Path(sys.argv[2]), checkpoint=checkpoint)
ticket = store.enroll()
if not store.save(ticket, 42):
    sys.exit(1)
store.withdraw()
"""


class CrashTests(unittest.TestCase):
    def test_committed_prefix_never_reactivates_on_reopen(self):
        env = {key: os.environ[key] for key in ("SystemRoot", "TEMP", "TMP", "TMPDIR")
               if key in os.environ}
        for stage in ("pending", "decision", "complete", "denied"):
            with self.subTest(stage=stage), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                child = subprocess.run(
                    [sys.executable, "-I", "-S", "-B", "-c", _CHILD,
                     str(Path(__file__).resolve().parent), directory, stage],
                    cwd=root, env=env, timeout=15, stdin=subprocess.DEVNULL,
                )
                self.assertEqual(child.returncode, 73)
                with closing(sqlite3.connect(root / "fixture.sqlite")) as db:
                    ticket, decision, complete, denied = db.execute(
                        "SELECT pending, decision, complete, withdrawn FROM consent"
                    ).fetchone()
                    self.assertIsNotNone(ticket)
                    self.assertEqual(decision, None if stage == "pending" else ticket)
                    self.assertEqual(complete, ticket if stage in ("complete", "denied") else None)
                    self.assertEqual(denied, int(stage == "denied"))
                    self.assertEqual(db.execute("SELECT count FROM preview").fetchall(),
                                     [(42,)] if denied else [])

                reopened = Store(root)
                self.assertFalse(reopened.allowed(ticket))
                self.assertFalse(reopened.save(ticket, 1))
                self.assertIsNone(reopened.read(ticket))
                self.assertFalse(reopened.cleanup_pending())
                self.assertNotEqual(reopened.enroll(), ticket)
