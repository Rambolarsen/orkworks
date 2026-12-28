"""Reconcile invented observations against a producer's ordered facts."""

import unittest
from dataclasses import dataclass

from stream import Delivery, Stream


@dataclass(frozen=True)
class Fact:
    at: int
    result: str


FAIL = Fact(1, "fail")
PASS = Fact(2, "pass")


class StreamTests(unittest.TestCase):
    def test_empty_requires_proof(self):
        self.assertIsNone(Stream(None, ()).reconcile(5))
        self.assertEqual(Stream((), ()).reconcile(5), ())

    def test_reordered_copies_keep_first_receipt_in_producer_order(self):
        first = Delivery(1, FAIL, 3)
        second = Delivery(2, PASS, 2)
        stream = Stream((FAIL, PASS), (second, Delivery(1, FAIL, 4), first, second))
        self.assertEqual(stream.reconcile(5), (first, second))

    def test_missing_first_or_last_fact_invalidates_coverage(self):
        for only in (Delivery(1, FAIL, 1), Delivery(2, PASS, 2)):
            with self.subTest(only=only):
                self.assertIsNone(Stream((FAIL, PASS), (only,)).reconcile(5))

    def test_freeze_excludes_late_receipts_and_later_facts(self):
        stream = Stream((FAIL, Fact(3, "pass")), (Delivery(1, FAIL, 2),))
        self.assertIsNone(stream.reconcile(2))
        self.assertEqual(stream.reconcile(3), (Delivery(1, FAIL, 2),))

    def test_invalid_copy_cannot_hide_behind_a_valid_delivery(self):
        valid = Delivery(1, FAIL, 1)
        for extra in (Delivery(1, FAIL, 0), Delivery(1, Fact(1, "pass"), 1),
                      Delivery(True, FAIL, 1), Delivery(0, FAIL, 1), Delivery(2, PASS, 2)):
            with self.subTest(extra=extra):
                self.assertIsNone(Stream((FAIL,), (valid, extra)).reconcile(5))

    def test_receipt_time_must_be_an_integer_hour(self):
        for invalid in (True, float("nan"), "late"):
            with self.subTest(received=invalid):
                self.assertIsNone(Stream((FAIL,), (Delivery(1, FAIL, invalid),)).reconcile(5))
