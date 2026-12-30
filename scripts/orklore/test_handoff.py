"""Exercise an invented checkout with a replaceable snapshot and separate witness."""

import sqlite3
import unittest
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory

from handoff import Blocked, Context, Handoff


class HandoffTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.first = Handoff.create(self.root)
        self.other = Handoff(self.root)
        self.first.confirm()
        self.first.record()

    def ready(self):
        self.first.close_cleanly()
        self.assertEqual(self.other.status(), "ready")
        return self.first.snapshot.read_bytes()

    def test_one_consumer_preserves_generation_and_deadline(self):
        initial = self.first.inspect()
        self.ready()
        self.other.resume(Context(hour=10))
        self.assertEqual(self.other.inspect(), initial)
        with self.assertRaises(Blocked):
            self.first.resume()
        with self.assertRaises(Blocked):
            self.first.record()
        self.other.record()
        self.assertEqual(self.other.inspect().count, 2)
        self.other.close_cleanly()
        self.first.resume(Context(hour=23))
        self.assertEqual(self.first.inspect().generation, initial.generation)
        self.assertEqual(self.first.inspect().expires, initial.expires)

    def test_old_backup_after_withdrawal_cannot_revive_consent(self):
        old = self.ready()
        self.other.withdraw()
        self.assertFalse(self.first.snapshot.exists())
        self.first.snapshot.write_bytes(old)
        with self.assertRaises(Blocked):
            self.first.resume()
        self.assertEqual(self.other.status(), "empty")
        self.other.withdraw()
        self.assertFalse(self.first.snapshot.exists())

    def test_earlier_counts_in_same_generation_cannot_replace_latest(self):
        old = self.ready()
        self.other.resume()
        self.other.record()
        self.other.close_cleanly()
        fresh = self.first.snapshot.read_bytes()
        self.first.snapshot.write_bytes(old)
        with self.assertRaises(Blocked):
            self.first.resume()
        self.first.snapshot.write_bytes(fresh)
        with self.assertRaises(Blocked):
            self.first.resume()

    def test_missing_witness_never_bootstraps_from_snapshot(self):
        self.ready()
        self.first.witness.unlink()
        with self.assertRaises(Blocked):
            self.other.resume()
        self.assertFalse(self.first.witness.exists())
        with self.assertRaises(FileExistsError):
            Handoff.create(self.root)

    def test_changed_scope_checkout_gap_expiry_or_clock_rollback(self):
        for ctx in (Context(scope="different"), Context(checkout="copy"),
                    Context(covered=False), Context(eligible=False),
                    Context(hour=24), Context(hour=1)):
            with self.subTest(ctx=ctx):
                self.first.close_cleanly(Context(hour=2))
                with self.assertRaises(Blocked):
                    self.other.resume(ctx)
                with self.assertRaises(Blocked):
                    self.first.resume(Context(hour=3))
                self.other.withdraw()
                self.first.confirm()

    def test_unsettled_producer_never_publishes_ready(self):
        with self.assertRaises(Blocked):
            self.first.close_cleanly(Context(covered=False))
        with self.assertRaises(Blocked):
            self.other.resume()

    def test_stale_client_can_stop_but_cannot_write_after_rejoin(self):
        generation = self.first.inspect().generation
        self.other.withdraw()
        self.other.confirm()
        self.assertNotEqual(self.other.inspect().generation, generation)
        with self.assertRaises(Blocked):
            self.first.record()
        self.assertEqual(self.other.inspect().count, 0)
        self.first.withdraw()
        with self.assertRaises(Blocked):
            self.other.inspect()

    def test_stop_during_verification_blocks_release_and_recording(self):
        for action in (self.first.inspect, self.first.record):
            with self.subTest(action=action.__name__):
                def interrupt(stage):
                    if stage == "checked":
                        with self.assertRaises(Blocked):
                            self.other.withdraw()
                self.first.checkpoint = interrupt
                with self.assertRaises(Blocked):
                    action()
                self.assertTrue(self.first.stop.exists())
                self.other.withdraw()
                self.first.confirm()

    def test_locked_denial_blocks_owner_until_explicit_retry(self):
        with closing(sqlite3.connect(self.first.witness)) as lock:
            lock.execute("BEGIN IMMEDIATE")
            with self.assertRaises(Blocked):
                self.first.withdraw()
        with self.assertRaises(Blocked):
            self.first.close_cleanly()
        with self.assertRaises(Blocked):
            self.other.resume()
        self.first.withdraw()
        self.assertEqual(self.other.status(), "empty")

    def test_stop_interrupts_publication_or_consumption(self):
        for operation in ("close_cleanly", "resume"):
            for step in ("reserved", "replaced", "finalized"):
                with self.subTest(operation=operation, step=step):
                    def interrupt(stage):
                        if stage == step:
                            self.other.withdraw()
                    self.first.withdraw()
                    self.first.confirm()
                    if operation == "resume":
                        self.first.close_cleanly()
                    self.first.checkpoint = interrupt
                    with self.assertRaises(Blocked):
                        getattr(self.first, operation)()
                    self.first.checkpoint = lambda stage: None
                    self.assertEqual(self.other.status(), "empty")
                    with self.assertRaises(Blocked):
                        self.first.inspect()

    def test_missing_active_digest_cannot_bypass_snapshot_validation(self):
        with closing(sqlite3.connect(self.first.witness)) as db, db:
            db.execute("UPDATE current SET digest=''")
        with self.assertRaises(Blocked):
            self.first.close_cleanly()
        with self.assertRaises(Blocked):
            self.other.resume()

    def test_restoring_profile_while_running_must_not_publish_ready(self):
        old = self.ready()
        self.other.resume()
        self.other.snapshot.write_bytes(old)
        with self.assertRaises(Blocked):
            self.other.close_cleanly()
        with self.assertRaises(Blocked):
            self.first.resume()

    def test_stop_while_database_busy_fences_other_client_after_unlock(self):
        self.ready()
        with closing(sqlite3.connect(self.first.witness)) as lock:
            lock.execute("BEGIN IMMEDIATE")
            with self.assertRaises(Blocked):
                self.first.withdraw()
        with self.assertRaises(Blocked):
            self.other.resume()
        self.first.withdraw()
        self.assertFalse(self.first.snapshot.exists())

    def test_unconfirmed_cleanup_survives_a_second_stop(self):
        def fail_after_denial(stage):
            if stage == "denied":
                raise InterruptedError

        self.first.checkpoint = fail_after_denial
        with self.assertRaises(InterruptedError):
            self.first.withdraw()
        self.assertEqual(self.other.status(), "denied")
        with self.assertRaises(Blocked):
            self.other.confirm()
        self.other.withdraw()
        self.assertEqual(self.other.status(), "empty")

    def test_witness_missing_or_replaced_during_active_lease(self):
        old = self.ready()
        old_witness = self.first.witness.read_bytes()
        self.other.resume()
        self.first.witness.write_bytes(old_witness)
        with self.assertRaises(Blocked):
            self.other.inspect()
        with self.assertRaises(Blocked):
            self.first.resume()
        self.assertNotEqual(self.first.snapshot.read_bytes(), old)
