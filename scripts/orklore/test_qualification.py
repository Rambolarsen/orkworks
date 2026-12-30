"""End-to-end qualification with invented tasks and disposable consent only."""

import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from calculator import DAY, FREEZE
import fixture_runner
from fixture_store import Store
from qualification import Pilot


class QualificationTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.store = Store(self.root)
        self.checkout = object()
        self.session = object()
        self.pilot = Pilot(self.store, self.checkout)

    def start(self, checkout, request, now):
        return self.pilot.start(checkout, request, now, session=self.session)

    def test_off_and_decline_never_dispatch(self):
        with patch("qualification.run_fixture", side_effect=AssertionError("dispatch")):
            for _ in range(2):
                self.assertIsNone(self.start(self.checkout, "request", 1))
                self.assertIsNone(self.pilot.submit(None, "pass"))
                self.pilot.decline()
            self.assertIsNone(self.pilot.preview(2 * FREEZE))

    def test_retry_same_session_and_replaced_checkout(self):
        self.pilot.join()
        self.assertIsNone(self.start(object(), "start", 1))
        first = self.start(self.checkout, "start", 1)
        self.assertIsNotNone(first)
        self.assertEqual(self.start(self.checkout, "start", 2), first)
        self.assertIsNone(self.start(self.checkout, "overlap", 2))
        self.pilot.end(first)
        second = self.start(self.checkout, "next", 10)
        self.assertNotEqual(first, second)
        self.assertEqual(self.start(self.checkout, "next", 11), second)
        self.pilot.end(second)
        self.assertEqual(len(self.pilot.admissions), 2)
        self.assertEqual(self.pilot.submissions, [])

    def test_acceptance_precedes_snapshot_and_reservation_precedes_execution(self):
        self.pilot.join()
        handle = self.start(self.checkout, "start", 1)

        def inspect(case, *, before_dispatch):
            self.assertIsNone(self.pilot.submissions[0].revision)
            self.assertEqual(self.pilot.reservations, [])
            before_dispatch()
            self.assertIsNotNone(self.pilot.submissions[0].revision)
            self.assertEqual(self.pilot.reservations[0].submission, 1)
            return "pass"

        with patch("qualification.run_fixture", side_effect=inspect):
            self.pilot.submit(handle, "pass")

    def test_second_client_withdraws_after_dispatch(self):
        self.pilot.join()
        handle = self.start(self.checkout, "start", 1)
        old = self.pilot.ticket

        client = self.store.client()
        dispatch = fixture_runner._dispatch

        def interleave(case, output):
            outcome = dispatch(case, output)
            self.store.withdraw()
            return outcome

        with patch("fixture_runner._dispatch", side_effect=interleave):
            self.assertEqual(self.pilot.submit(handle, "pass"), "pass")
        self.assertFalse(client.save(old, 1))
        self.assertIsNone(client.read(old))
        self.assertEqual(self.pilot.results, [])
        self.assertEqual(self.pilot.admissions, [])

    def test_refused_reservation_does_not_launch(self):
        self.pilot.join()
        handle = self.start(self.checkout, "start", 1)
        prepare = fixture_runner._prepare_snapshot

        def cancel(root, case):
            snapshot = prepare(root, case)
            self.store.withdraw()
            return snapshot

        with patch("fixture_runner._prepare_snapshot", side_effect=cancel), patch("subprocess.run") as run:
            self.pilot.submit(handle, "pass")
            run.assert_not_called()

    def test_decline_after_join_stops_queued_writes(self):
        self.pilot.join()
        self.start(self.checkout, "start", 1)
        client = self.store.client()
        self.pilot.decline()
        self.assertFalse(client.save(self.pilot.ticket, 1))
        self.assertEqual(self.pilot.admissions, [])

    def test_failed_commit_cannot_expose_cached_preview(self):
        self.pilot.join()
        with patch("qualification.run_fixture", side_effect=self.fixed_pass):
            for window in (0, FREEZE):
                if window:
                    self.pilot.adopt(window)
                for i in range(20):
                    handle = self.start(self.checkout, (window, i), window + i * 10)
                    self.pilot.submit(handle, "pass")
                    self.pilot.end(handle)
        with patch.object(self.store, "save", side_effect=sqlite3.OperationalError("locked")):
            with self.assertRaises(sqlite3.OperationalError):
                self.pilot.finish(2 * FREEZE)
        self.assertIsNone(self.pilot.preview(2 * FREEZE))

    def test_known_failure_and_failed_snapshot_survive_new_candidates(self):
        self.pilot.join()
        for window in (0, FREEZE):
            if window:
                self.pilot.adopt(window)
            for index in range(21):
                handle = self.start(self.checkout, (window, index), window + 1 + index * 12)
                if index == 0:
                    self.pilot.submit(handle, "snapshot_failed")
                if index == 1 and not window:
                    self.pilot.submit(handle, "forged")
                self.pilot.submit(handle, "pass")
                self.pilot.end(handle)
        now = 2 * FREEZE
        report = self.pilot.finish(now)
        self.assertEqual(report["before"], {"eligible": 21, "known": 20, "passed_first": 19})
        self.assertEqual(report["after"], {"eligible": 21, "known": 20, "passed_first": 20})
        self.assertEqual(self.pilot.admissions, [])
        self.assertIsNone(self.pilot.preview(now + DAY))
        self.assertIsNone(self.store.read(self.pilot.ticket))

    def test_nineteen_known_purges_incomplete_pair(self):
        self.pilot.join()
        with patch("qualification.run_fixture", side_effect=self.fixed_pass):
            for window, size in ((0, 19), (FREEZE, 20)):
                if window:
                    self.pilot.adopt(window)
                for i in range(size):
                    handle = self.start(self.checkout, (window, i), window + i * 10)
                    self.pilot.submit(handle, "pass")
                    self.pilot.end(handle)
        self.assertEqual(len(self.pilot.results), 39)
        self.assertIsNone(self.pilot.finish(2 * FREEZE))
        self.assertEqual(self.pilot.results, [])
        self.assertEqual(self.pilot.admissions, [])
        self.assertIsNone(self.store.read(self.pilot.ticket))

    @staticmethod
    def fixed_pass(case, *, before_dispatch):
        before_dispatch()
        return "pass"

    def test_late_retry_cannot_revive_expired_baseline(self):
        self.pilot.join()
        handle = self.start(self.checkout, "request", 0)
        self.pilot.end(handle)
        self.assertIsNone(self.start(self.checkout, "request", FREEZE + 1))
        self.assertFalse(self.store.allowed(self.pilot.ticket))
        self.assertEqual(self.pilot.admissions, [])
