"""Disposable OrkLore examples only. The worker assumes trusted, invented code."""

import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory


_CORRECT = b"def add(a, b): return a + b\n"
_SOURCES = {
    "pass": _CORRECT,
    "fail": b"def add(a, b): return a - b\n",
    "forged": b"print('pass')\ndef add(a, b): return 0\n",
    "setup": b"raise AssertionError('setup failed')\n",
    "empty": _CORRECT,
    "changed": _CORRECT,
    "snapshot_failed": _CORRECT,
}

# Keep the one-test manifest outside the invented repository. Distinct exit
# codes let the parent ignore both candidate output and ordinary process exits.
_CHECK = """
import os
import runpy
import sys
import unittest

if "ORKLORE_CONSENT" in os.environ:
    sys.exit(1)
add = runpy.run_path("../snapshot/add.py")["add"]

class Addition(unittest.TestCase):
    def test_add(self):
        self.assertEqual(add(2, 3), 5)

suite = unittest.TestSuite()
if sys.argv[1] != "empty":
    suite.addTest(Addition("test_add"))
result = suite.run(unittest.TestResult())
if result.testsRun != 1 or result.errors or result.skipped:
    sys.exit(1)
if result.wasSuccessful():
    sys.exit(31)
if len(result.failures) == 1:
    sys.exit(32)
"""


def _prepare_snapshot(root, case):
    repo = root / "repository"
    repo.mkdir()
    candidate = repo / "add.py"
    if case != "snapshot_failed":
        candidate.write_bytes(_SOURCES[case])
    frozen = candidate.read_bytes()
    snapshot = root / "snapshot"
    snapshot.mkdir()
    source = snapshot / "add.py"
    source.write_bytes(frozen)
    source.chmod(0o444)
    return source, frozen


def _dispatch(case, output):
    env = {"SystemRoot": os.environ["SystemRoot"]} if os.name == "nt" else {}
    worker = subprocess.run(
        [sys.executable, "-I", "-S", "-B", "-c", _CHECK, case],
        cwd=output,
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        timeout=10,
    )
    return {31: "pass", 32: "fail"}.get(worker.returncode, "interrupted")


def run_fixture(case: str, *, before_dispatch=None) -> str:
    """Reserve after snapshot preparation. A refused reservation aborts launch."""
    if type(case) is not str or case not in _SOURCES:
        raise ValueError("unknown synthetic fixture")

    with TemporaryDirectory() as directory:
        root = Path(directory)
        output = root / "output"
        try:
            output.mkdir()
            source, frozen = _prepare_snapshot(root, case)
        except OSError:
            return "interrupted"

        try:
            if before_dispatch is not None and before_dispatch() is not True:
                return "interrupted"
            try:
                outcome = _dispatch(case, output)
                if case == "changed":
                    # Simulate an external edit after a successful check.
                    source.chmod(0o600)
                    source.write_bytes(frozen + b"# changed\n")
                if source.read_bytes() != frozen:
                    return "interrupted"
                return outcome
            except (OSError, subprocess.TimeoutExpired):
                return "interrupted"
        finally:
            # Windows requires clearing read-only before temporary file cleanup.
            if source.exists():
                source.chmod(0o600)
