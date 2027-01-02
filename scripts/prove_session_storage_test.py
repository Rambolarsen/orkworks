"""Check the typing-latency rule of the storage proof without starting a sidecar."""
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import patch

# Windows needs pywinpty only when actually starting a terminal.
with patch.dict(sys.modules, {"winpty": object()}):
    proof = runpy.run_path(str(Path(__file__).with_name("prove-session-storage.py")))

slow_key_problem = proof["slow_key_problem"]


def keys(*slow, fast=21, count=30):
    return list(slow) + [fast] * (count - len(slow))


class SlowKeyRuleTests(unittest.TestCase):
    def test_all_keys_within_the_limit_pass(self):
        self.assertIsNone(slow_key_problem(keys()))
        self.assertIsNone(slow_key_problem(keys(100)))

    def test_one_outlier_among_thirty_keys_passes(self):
        self.assertIsNone(slow_key_problem(keys(139)))
        self.assertIsNone(slow_key_problem(keys(119)))
        self.assertIsNone(slow_key_problem(keys(250)))

    def test_outlier_position_does_not_matter(self):
        times = keys(fast=21)
        times[17] = 139
        self.assertIsNone(slow_key_problem(times))

    def test_two_keys_over_the_limit_fail(self):
        self.assertIn("2 keys took more than 100 ms", slow_key_problem(keys(120, 120)))

    def test_one_stall_over_the_ceiling_fails(self):
        self.assertIn("250 ms", slow_key_problem(keys(292)))
        self.assertIn("250 ms", slow_key_problem(keys(727)))
        self.assertIsNotNone(slow_key_problem(keys(251)))

    def test_a_single_key_run_has_no_outlier_to_forgive(self):
        self.assertIsNone(slow_key_problem([90]))
        self.assertIsNotNone(slow_key_problem([139]))
        self.assertIsNotNone(slow_key_problem([]))


class FakeTerminal:
    def __init__(self, times):
        self.times = iter(times)

    def type(self, text):
        return next(self.times)


class TypingWorksTests(unittest.TestCase):
    def setUp(self):
        self.typing_works = proof["typing_works"]
        # The proof pauses between keys; the rule does not depend on the pause.
        patcher = patch.dict(self.typing_works.__globals__, {"time": type("T", (), {"sleep": staticmethod(lambda _: None)})})
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_one_slow_key_among_thirty_is_accepted(self):
        self.typing_works(FakeTerminal(keys(139)), "again")

    def test_a_stall_names_the_tool_marker_and_every_key_time(self):
        times = keys(292)
        with self.assertRaises(AssertionError) as raised:
            self.typing_works(FakeTerminal(times), "life", tool="codex")
        self.assertIn("codex, life", str(raised.exception))
        self.assertIn(str(times), str(raised.exception))

    def test_a_lost_key_still_fails(self):
        with self.assertRaisesRegex(AssertionError, "a typed key was lost"):
            self.typing_works(FakeTerminal([21, None]), "busy")


if __name__ == "__main__":
    unittest.main()
