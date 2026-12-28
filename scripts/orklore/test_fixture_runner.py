import os
import subprocess
import unittest
from unittest.mock import Mock, patch

import fixture_runner


class FixtureRunnerTests(unittest.TestCase):
    def test_only_fixed_cases_are_accepted(self):
        reserve = Mock()
        for value in ("../repo", "python -c pass", "print(42)", None, []):
            with self.subTest(value=value), self.assertRaises(ValueError):
                fixture_runner.run_fixture(value, before_dispatch=reserve)
        reserve.assert_not_called()

    def test_only_a_completed_assertion_counts_as_failure(self):
        for case, expected in (
            ("pass", "pass"),
            ("fail", "fail"),
            ("forged", "fail"),
            ("setup", "interrupted"),
            ("empty", "interrupted"),
            ("changed", "interrupted"),
        ):
            with self.subTest(case=case):
                self.assertEqual(fixture_runner.run_fixture(case), expected)

    def test_snapshot_failure_precedes_reservation_and_launch(self):
        reserve = Mock()
        with patch("subprocess.run") as launch:
            self.assertEqual(fixture_runner.run_fixture(
                "snapshot_failed", before_dispatch=reserve
            ), "interrupted")
        reserve.assert_not_called()
        launch.assert_not_called()

    def test_reservation_error_prevents_launch(self):
        def reject():
            raise ValueError("reservation refused")

        with patch("subprocess.run") as launch, self.assertRaisesRegex(ValueError, "refused"):
            fixture_runner.run_fixture("pass", before_dispatch=reject)
        launch.assert_not_called()

    def test_worker_does_not_inherit_consent(self):
        with patch.dict(os.environ, ORKLORE_CONSENT="invented"):
            self.assertEqual(fixture_runner.run_fixture("pass"), "pass")

    def test_dispatch_errors_leave_outcome_unknown(self):
        for error in (OSError(), subprocess.TimeoutExpired("fixture", 10)):
            with patch("subprocess.run", side_effect=error):
                self.assertEqual(fixture_runner.run_fixture("pass"), "interrupted")

    def test_worker_exiting_zero_without_proof_gets_no_credit(self):
        with patch("subprocess.run", return_value=subprocess.CompletedProcess([], 0)):
            self.assertEqual(fixture_runner.run_fixture("pass"), "interrupted")

    def test_unavailable_snapshot_cannot_reserve_a_run(self):
        reserve = Mock()
        with patch("pathlib.Path.read_bytes", side_effect=OSError()):
            outcome = fixture_runner.run_fixture("pass", before_dispatch=reserve)
        self.assertEqual(outcome, "interrupted")
        reserve.assert_not_called()
