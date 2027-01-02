"""Real process exits against disposable state, not a power-loss test."""

import os
import subprocess
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))

from handoff import Blocked, Handoff


def child(root, operation, cut):
    def checkpoint(stage):
        if stage == cut:
            os._exit(73)

    owner = Handoff(root)
    if operation == "close_cleanly":
        owner.confirm()
        owner.record()
    owner.checkpoint = checkpoint
    if cut == "before":
        os._exit(73)
    try:
        actions = (owner.confirm, owner.close_cleanly, owner.resume, owner.withdraw)
        {action.__name__: action for action in actions}[operation]()
    except Blocked:
        sys.exit(42)


def launch(root, operation, cut):
    return subprocess.Popen(
        [sys.executable, "-I", "-B", "-S", str(Path(__file__).resolve()), str(root), operation, cut],
        stdin=subprocess.DEVNULL,
        env={k: os.environ[k] for k in ("TMPDIR", "TEMP", "TMP", "SYSTEMROOT", "WINDIR")
             if k in os.environ},
    )


class CrashTests(unittest.TestCase):
    def test_process_death_at_transition_boundaries(self):
        for operation in ("confirm", "close_cleanly", "resume", "withdraw"):
            stages = ("denied", "cleared") if operation == "withdraw" else (
                "reserved", "replaced", "finalized", "verified")
            for cut in ("before", *stages):
                with self.subTest(operation=operation, cut=cut), TemporaryDirectory() as folder:
                    root = Path(folder)
                    store = Handoff.create(root)
                    if operation in ("withdraw", "resume"):
                        store.confirm()
                        store.record()
                        store.close_cleanly()
                    with launch(root, operation, cut) as process:
                        self.assertEqual(process.wait(timeout=30), 73)
                    reopened = Handoff(root)
                    # Only an untouched ready predecessor or a completely
                    # published, independently matched handoff can resume.
                    ready = ((operation in ("withdraw", "resume") and cut == "before")
                             or (operation == "close_cleanly" and cut in ("finalized", "verified")))
                    if ready:
                        reopened.resume()
                        self.assertEqual(reopened.inspect().count, 1)
                    else:
                        with self.assertRaises(Blocked):
                            reopened.resume()
                    if cut == "denied":
                        self.assertEqual(reopened.status(), "denied")
                        self.assertTrue(reopened.snapshot.exists())
                    reopened.withdraw()
                    self.assertEqual(reopened.status(), "empty")
                    self.assertFalse(reopened.snapshot.exists())
                    self.assertFalse(reopened.staging.exists())

    def test_only_one_process_can_consume_a_clean_handoff(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            owner = Handoff.create(root)
            owner.confirm()
            owner.close_cleanly()
            with launch(root, "resume", "never") as one, launch(root, "resume", "never") as two:
                codes = sorted((one.wait(timeout=30), two.wait(timeout=30)))
            # The witness lock never waits, so on a busy host both racers can be refused.
            # What must never happen is two consumers.
            self.assertIn(codes, ([0, 42], [42, 42]))
            if codes == [0, 42]:
                # The winning process exited without closing cleanly.
                with self.assertRaises(Blocked):
                    Handoff(root).resume()


if __name__ == "__main__":
    child(Path(sys.argv[1]), sys.argv[2], sys.argv[3])
