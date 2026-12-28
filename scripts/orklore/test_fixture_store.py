"""Exercise disposable disk state at transaction boundaries."""

import sqlite3
import unittest
from contextlib import closing
from pathlib import Path
from shutil import copyfile
from tempfile import TemporaryDirectory

from fixture_store import Store


class Interrupted(Exception):
    pass


class RecoveryTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.store = Store(self.root)

    def assert_closed(self, store, ticket):
        self.assertFalse(store.allowed(ticket))
        self.assertIsNone(store.read(ticket))
        self.assertFalse(store.save(ticket, 100))

    def test_restart_discards_complete_pair_until_fresh_enrollment(self):
        ticket = self.store.enroll()
        self.assertTrue(self.store.save(ticket, 42))
        self.assertEqual(self.store.read(ticket), 42)
        reopened = Store(self.root)
        self.assert_closed(reopened, ticket)
        self.assertFalse(reopened.cleanup_pending())
        new = reopened.enroll()
        self.assertNotEqual(new, ticket)
        self.assert_closed(reopened, ticket)
        self.assertIsNone(reopened.read(new))
        self.assertTrue(reopened.allowed(new))

    def test_interruption_after_each_publication_commit(self):
        for step, decision in (("pending", None), ("decision", "granted"),
                               ("complete", "granted")):
            with self.subTest(step=step), TemporaryDirectory() as root:
                def interrupt(stage, generation):
                    if stage == step:
                        raise Interrupted(generation)

                store = Store(Path(root), checkpoint=interrupt)
                with self.assertRaises(Interrupted) as stop:
                    store.enroll()
                ticket, = stop.exception.args
                self.assert_closed(store, ticket)
                self.assertEqual(store.rights(owner=True), decision)
                reopened = Store(Path(root))
                self.assert_closed(reopened, ticket)
                self.assertTrue(reopened.allowed(reopened.enroll()))

    def test_second_client_cannot_commit_queued_count_after_withdrawal(self):
        ticket = self.store.enroll()
        second = self.store.client()
        self.assertTrue(second.allowed(ticket))
        self.store.withdraw()
        self.assert_closed(second, ticket)
        fresh = self.store.enroll()
        self.assert_closed(second, ticket)
        self.assertIsNone(self.store.read(fresh))

    def test_denial_survives_interrupted_cleanup_and_rights_stay_available(self):
        def interrupt(stage, generation):
            if stage == "denied":
                raise Interrupted

        store = Store(self.root, checkpoint=interrupt)
        ticket = store.enroll()
        self.assertTrue(store.save(ticket, 40))
        with self.assertRaises(Interrupted):
            store.withdraw()
        self.assert_closed(store, ticket)
        self.assertTrue(store.cleanup_pending())
        reopened = Store(self.root)
        self.assertFalse(reopened.cleanup_pending())
        self.assertIsNone(reopened.rights(owner=False))
        self.assertEqual(reopened.rights(owner=True), "withdrawn")
        self.assert_closed(reopened, ticket)

    def test_locked_denial_blocks_both_clients_until_retry(self):
        ticket = self.store.enroll()
        second = self.store.client()
        with closing(sqlite3.connect(self.store.path)) as lock:
            lock.execute("BEGIN IMMEDIATE")
            with self.assertRaises(sqlite3.OperationalError):
                self.store.withdraw()
        self.assertEqual(self.store.rights(owner=True), "granted")
        self.assert_closed(second, ticket)
        with self.assertRaises(RuntimeError):
            self.store.enroll()
        self.store.withdraw()
        self.assertEqual(self.store.rights(owner=True), "withdrawn")
        self.assert_closed(Store(self.root), ticket)

    def test_restart_without_retry_of_locked_denial(self):
        ticket = self.store.enroll()
        self.assertTrue(self.store.save(ticket, 7))
        with closing(sqlite3.connect(self.store.path)) as lock:
            lock.execute("BEGIN IMMEDIATE")
            with self.assertRaises(sqlite3.OperationalError):
                self.store.withdraw()
        reopened = Store(self.root)
        self.assertEqual(reopened.rights(owner=True), "granted")
        self.assert_closed(reopened, ticket)
        self.assertFalse(reopened.cleanup_pending())

    def test_only_synthetic_counts_can_be_stored(self):
        ticket = self.store.enroll()
        for invalid in ("unexpected text", True, -3, 2**63):
            with self.assertRaises(ValueError):
                self.store.save(ticket, invalid)
        self.assertIsNone(self.store.read(ticket))

    def test_restoring_complete_backup_cannot_authorize_after_withdrawal(self):
        ticket = self.store.enroll()
        self.assertTrue(self.store.save(ticket, 24))
        backup = self.root / "backup"
        copyfile(self.store.path, backup)
        self.store.withdraw()
        copyfile(backup, self.store.path)
        self.assert_closed(self.store, ticket)
        reopened = Store(self.root)
        self.assert_closed(reopened, ticket)
        self.assertFalse(reopened.cleanup_pending())

    def test_conflicting_completion_latches_closed_even_if_repaired(self):
        ticket = self.store.enroll()
        with closing(sqlite3.connect(self.store.path)) as db:
            db.execute("UPDATE consent SET complete = 'another generation'")
            db.commit()
            self.assert_closed(self.store, ticket)
            db.execute("UPDATE consent SET complete = ?", (ticket,))
            db.commit()
        self.assert_closed(self.store, ticket)

    def test_locked_withdrawal_cancels_pending_publication(self):
        def cancel(stage, ticket):
            if stage == "pending":
                with closing(sqlite3.connect(store.path)) as db:
                    db.execute("BEGIN IMMEDIATE")
                    with self.assertRaises(sqlite3.OperationalError):
                        store.withdraw()

        store = Store(self.root, checkpoint=cancel)
        with self.assertRaises(RuntimeError):
            store.enroll()
        self.assertIsNone(store.rights(owner=True))
