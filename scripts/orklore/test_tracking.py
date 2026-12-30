"""Synthetic ownership boundaries around accepted submissions and dispatch."""

import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from calculator import FREEZE
from fixture_store import Store
from qualification import Pilot


class TrackingTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.checkout = object()
        self.session = object()
        self.pilot = Pilot(Store(Path(directory.name)), self.checkout)
        self.pilot.join()
        self.first = self.pilot.start(self.checkout, "first", 1, session=self.session)
        self.assertIsNotNone(self.first)

    def test_resume_transfer_and_successor_reject_old_calls(self):
        pilot = self.pilot
        second = object()
        self.assertIsNone(pilot.start(self.checkout, "first", 1, session=second))
        self.assertIsNone(pilot.transfer(object(), self.first, second))
        resumed = pilot.transfer(self.checkout, self.first, self.session)
        current = pilot.transfer(self.checkout, resumed, second)
        self.assertEqual(current.key, self.first.key)
        self.assertIsNone(pilot.start(self.checkout, "first", 1, session=self.session))
        with patch("qualification.run_fixture") as run:
            for stale in (None, self.first, resumed):
                self.assertIsNone(pilot.transfer(self.checkout, stale, second))
                self.assertFalse(pilot.end(stale))
                self.assertIsNone(pilot.submit(stale, "pass"))
            self.assertTrue(pilot.end(current))
            successor = pilot.start(self.checkout, "next", 2, session=second)
            self.assertNotEqual(successor.key, current.key)
            self.assertFalse(pilot.end(current))
            self.assertIsNone(pilot.submit(current, "pass"))
            self.assertIsNone(pilot.start(self.checkout, "first", 2, session=self.session))
            run.assert_not_called()
        self.assertTrue(pilot.end(successor))
        self.assertEqual(len(pilot.admissions), 2)
        self.assertEqual(pilot.submissions, [])

    def test_equal_keys_from_other_workspace_cannot_dispatch(self):
        with TemporaryDirectory() as directory:
            other = Pilot(Store(Path(directory)), object())
            other.join()
            foreign = other.start(other.checkout, "first", 1, session=self.session)
            self.assertEqual(foreign.key, self.first.key)
            with patch("qualification.run_fixture") as run:
                self.assertIsNone(self.pilot.submit(foreign, "pass"))
                run.assert_not_called()
            self.assertFalse(self.pilot.end(foreign))

    def test_transfer_during_snapshot_preserves_unbound_first_submission(self):
        def snapshot(case, *, before_dispatch):
            self.pilot.transfer(self.checkout, self.first, object())
            self.assertFalse(before_dispatch())
            return "interrupted"

        with patch("qualification.run_fixture", side_effect=snapshot):
            self.pilot.submit(self.first, "pass")
        self.assertIsNone(self.pilot.submissions[0].revision)
        self.assertEqual(self.pilot.reservations, [])
        self.assertEqual(self.pilot.results, [])

    def test_dispatched_result_stays_with_original_reservation(self):
        def dispatch(case, *, before_dispatch):
            self.assertTrue(before_dispatch())
            self.assertTrue(self.pilot.end(self.first))
            self.pilot.start(self.checkout, "next", 2, session=self.session)
            return "fail"

        with patch("qualification.run_fixture", side_effect=dispatch):
            self.pilot.submit(self.first, "fail")
        result, = self.pilot.results
        reservation = self.pilot.reservations[result.reservation - 1]
        self.assertEqual(self.pilot.submissions[reservation.submission - 1].task, self.first.key)
        self.assertEqual(result.result, "fail")

    def test_result_received_at_freeze_cannot_improve_baseline(self):
        def dispatch(case, *, before_dispatch):
            self.assertTrue(before_dispatch())
            if case == "delayed":
                self.assertTrue(self.pilot.end(handle))
                self.pilot.adopt(FREEZE)
            return "pass"

        with patch("qualification.run_fixture", side_effect=dispatch):
            handle = self.first
            for opening in (0, FREEZE):
                for i in range(20):
                    if opening or i:
                        handle = self.pilot.start(self.checkout, (opening, i), opening + i + 1,
                                                  session=self.session)
                    self.pilot.submit(handle, "pass")
                    self.assertTrue(self.pilot.end(handle))
                if not opening:
                    handle = self.pilot.start(self.checkout, "last", 21, session=self.session)
                    self.pilot.submit(handle, "delayed")
        report = self.pilot.finish(2 * FREEZE)
        self.assertEqual(report["before"], {"eligible": 21, "known": 20, "passed_first": 20})

    def test_withdrawal_revokes_transfer_and_forgets_owner(self):
        self.pilot.store.withdraw()
        self.assertIsNone(self.pilot.transfer(self.checkout, self.first, object()))
        self.assertIsNone(self.pilot.active)
        self.assertEqual(self.pilot.requests, {})


class ExerciseTests(unittest.TestCase):
    def test_only_exact_synthetic_flag_runs(self):
        import track

        with patch("measure.Store") as store:
            for args in ([], ["workspace"], ["--synthetic", "workspace"]):
                with self.assertRaises(SystemExit):
                    track.main(args)
            store.assert_not_called()

    def test_handoffs_keep_first_failure_unknown_and_abandoned_starts(self):
        from measure import measure

        with patch.object(Pilot, "transfer", autospec=True, side_effect=Pilot.transfer) as transfer:
            report = measure(track=True)
        self.assertEqual(transfer.call_count, 26)
        for resume, handoff in zip(transfer.call_args_list[::2], transfer.call_args_list[1::2]):
            self.assertIs(resume.args[2].session, resume.args[3])
            self.assertIsNot(handoff.args[2].session, handoff.args[3])
        self.assertEqual(report["before"], {"eligible": 22, "known": 20, "passed_first": 12})
        self.assertEqual(report["after"], {"eligible": 24, "known": 20, "passed_first": 15})
