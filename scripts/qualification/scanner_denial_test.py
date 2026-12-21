"""Synthetic actors only. Never touch the OS credential store."""
import unittest
from dataclasses import replace
from unittest.mock import Mock

from scanner_denial import MISSING, Observation, exercise


class Store:
    def __init__(self):
        self.items = {}
        self.events = []

    def create(self, query, value):
        self.events.append("create")
        if query in self.items:
            raise FileExistsError
        self.items[query] = value

    def read(self, query):
        self.events.append("read")
        return self.items.get(query, MISSING)

    def delete(self, query):
        self.events.append("delete")
        del self.items[query]

    def scan(self, query):
        self.events.append("query")
        self.last_query = query
        return Observation(query, "access-denied", 0)

    def upgrade(self):
        self.events.append("upgrade")


class DenialTest(unittest.TestCase):
    def setUp(self):
        self.store = Store()

    def drill(self, scan=None):
        return exercise(self.store, scan or self.store.scan, self.store.upgrade)

    def test_same_item_across_upgrade_and_fresh_fixture_each_run(self):
        queries = []

        def scan(query):
            self.assertIn(query, self.store.items)
            self.assertEqual(query.group, "TEST.orkworks.disposable.sidecar")
            self.assertTrue(query.data_protection)
            self.assertFalse(query.allow_ui)
            self.assertFalse(query.synchronizable)
            self.assertFalse(hasattr(query, "value"))
            queries.append(query)
            return self.store.scan(query)

        for _ in range(2):
            self.assertEqual(self.drill(scan), "simulation-only")
            self.assertEqual(self.store.events, [
                "create", "read", "query", "read", "upgrade", "read", "query", "read",
                "read", "delete", "read"])
            self.store.events.clear()
            self.assertFalse(self.store.items)
        self.assertEqual(queries[0], queries[1])
        self.assertEqual(queries[2], queries[3])
        self.assertNotEqual(queries[0].account, queries[2].account)

    def test_wrong_target_or_query_options(self):
        for key, value in dict(service="other", account="other", group="",
                               allow_ui=True, data_protection=False, synchronizable=True).items():
            with self.subTest(field=key), self.assertRaises(RuntimeError):
                self.drill(lambda q: Observation(replace(q, **{key: value}), "access-denied", 0))
            self.assertFalse(self.store.items)

    def test_numeric_flags_are_not_boolean_observations(self):
        for key, value in dict(allow_ui=0, data_protection=1, synchronizable=0).items():
            with self.subTest(field=key), self.assertRaises(RuntimeError):
                self.drill(lambda q: Observation(replace(q, **{key: value}), "access-denied", 0))
            self.assertFalse(self.store.items)

    def test_only_explicit_denial_with_zero_bytes(self):
        for status, size in [("success", 0), ("missing", 0), ("locked", 0),
                             ("not-run", 0), ("missing-entitlement", 0),
                             ("access-denied", 1), ("access-denied", False),
                             ("access-denied", None)]:
            with self.subTest(status=status, size=size), self.assertRaises(RuntimeError):
                self.drill(lambda q: Observation(q, status, size))
            self.assertFalse(self.store.items)

    def test_timeout_or_crash_is_inconclusive_and_cleans_up(self):
        for error in (TimeoutError, ChildProcessError):
            with self.assertRaises(error):
                self.drill(Mock(side_effect=error))
            self.assertFalse(self.store.items)

    def test_failed_control_at_each_read_blocks_progress(self):
        for position in range(4):
            store = self.store = Store()
            read = store.read
            store.read = Mock(side_effect=lambda q: b"wrong" if store.read.call_count == position + 1
                              else read(q))
            with self.assertRaises(RuntimeError):
                self.drill()
            self.assertEqual(store.events.count("query"), (position + 1) // 2)
            self.assertFalse(store.items)

    def test_upgrade_cannot_replace_the_original_item(self):
        def replace_item():
            for query in self.store.items:
                self.store.items[query] = b"unrelated"
        self.store.upgrade = replace_item
        with self.assertRaises(RuntimeError):
            self.drill()
        self.assertEqual(list(self.store.items.values()), [b"unrelated"])

    def test_ambiguous_create_cleans_up_only_the_committed_value(self):
        create = self.store.create

        def timeout(query, value):
            create(query, value)
            raise TimeoutError

        self.store.create = timeout
        with self.assertRaises(TimeoutError):
            self.drill()
        self.assertFalse(self.store.items)

    def test_collision_preserved(self):
        self.store.create = Mock(side_effect=FileExistsError)
        with self.assertRaises(FileExistsError):
            self.drill()
        self.assertNotIn("delete", self.store.events)

    def test_upgrade_needs_its_own_denial(self):
        def scan(query):
            if "upgrade" in self.store.events:
                return Observation(query, "success", 32)
            return self.store.scan(query)
        with self.assertRaises(RuntimeError):
            self.drill(scan)
        self.assertFalse(self.store.items)

    def test_unrelated_lookup_error_does_not_prove_deletion(self):
        read = self.store.read

        def broken(query):
            if "delete" in self.store.events:
                raise KeyError("unexpected lookup failure")
            return read(query)

        self.store.read = broken
        with self.assertRaises(KeyError):
            self.drill()

    def test_unconfirmed_deletion_cannot_pass(self):
        self.store.delete = Mock()
        with self.assertRaises(RuntimeError):
            self.drill()


if __name__ == "__main__":
    unittest.main()
