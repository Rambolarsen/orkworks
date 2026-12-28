import unittest
from dataclasses import replace

from consent import Consent, Disclosure


class ConsentTests(unittest.TestCase):
    def setUp(self):
        self.purged = []
        self.c = Consent(self.purged.append)
        self.c.declare("A", personal=True, binding="one")
        self.c.declare("B", personal=True, binding="two")

    def test_off_until_confirmed_even_after_upgrade(self):
        for decision in ("dismiss", "decline"):
            c = Consent(self.purged.append)
            self.assertTrue(c.should_prompt)
            getattr(c, decision)()
            c.revise(Disclosure(notice="v2"))
            self.assertFalse(c.should_prompt)
            self.assertIsNone(c.grant("A"))
            c.declare("A", personal=True, binding="one")
            c.confirm(c.review(("A",)), 3)
            self.assertEqual(c.grant("A").start, 3)

    def test_selection_must_be_nonempty_unique_and_all_eligible(self):
        for selection in ((), ("A", "A"), ("A", "unknown")):
            with self.assertRaises(ValueError):
                self.c.review(selection)
        for use in ("shared", "employer", "client", "unknown"):
            self.c.declare("A", personal=True, binding="one", use=use)
            with self.assertRaises(ValueError):
                self.c.review(("A",))
        self.c.declare("A", personal=False, binding="one")
        with self.assertRaises(ValueError):
            self.c.review(("A",))

    def test_changed_scope_or_different_session_cannot_confirm(self):
        review = self.c.review(("A",))
        with self.assertRaises(ValueError):
            self.c.confirm(replace(review, repos=("B",)), 0)
        with self.assertRaises(ValueError):
            self.c.confirm(replace(review, repos=("B",), bindings=("two",)), 0)
        other = Consent(self.purged.append)
        other.declare("A", personal=True, binding="one")
        other.declare("B", personal=True, binding="two")
        with self.assertRaises(ValueError):
            other.confirm(review, 0)
        self.assertIsNone(self.c.grant("B"))

    def test_addition_preserves_baseline_and_rejoin_starts_fresh(self):
        review = self.c.review(("A",))
        self.c.confirm(review, 1)
        self.assertFalse(self.c.should_prompt)
        first = self.c.grant("A")
        self.c.confirm(self.c.review(("B",)), 2)
        self.assertEqual(self.c.grant("A"), first)
        self.assertEqual(self.c.grant("B").start, 2)
        self.c.exclude("A")
        self.assertIsNone(self.c.grant("A"))
        self.assertEqual(self.purged, ["A"])
        self.assertEqual(self.c.grant("B").start, 2)
        with self.assertRaises(ValueError):
            self.c.confirm(review, 3)
        self.c.confirm(self.c.review(("A",)), 4)
        self.assertGreater(self.c.grant("A").generation, first.generation)
        self.assertEqual(self.c.grant("A").start, 4)
        self.c.withdraw()
        self.assertCountEqual(self.purged, ["A", "B", "A"])

    def test_withdrawal_invalidates_both_open_views_even_with_no_grants(self):
        views = [self.c.review(("A",)), self.c.review(("B",))]
        self.c.withdraw()
        for view in views:
            with self.assertRaises(ValueError):
                self.c.confirm(view, 10)

    def test_lost_or_replaced_binding_blocks_grant_and_pending_confirmation(self):
        self.c.confirm(self.c.review(("A",)), 0)
        review = self.c.review(("B",))
        self.c.declare("A", personal=True, binding=None)
        self.c.declare("B", personal=True, binding="replacement")
        self.assertIsNone(self.c.grant("A"))
        self.assertEqual(self.purged, ["A"])
        with self.assertRaises(ValueError):
            self.c.confirm(review, 2)

    def test_disclosure_change_closes_all_grants_before_first_purge(self):
        observed = []
        c = Consent(lambda repo: observed.append((c.grant("A"), c.grant("B"))))
        for repo in ("A", "B", "C"):
            c.declare(repo, personal=True, binding=repo)
        c.confirm(c.review(("A", "B")), 0)
        pending = c.review(("C",))
        c.revise(Disclosure(recipient="second"))
        self.assertEqual(observed, [(None, None), (None, None)])
        with self.assertRaises(ValueError):
            c.confirm(pending, 1)

    def test_unknown_study_cannot_create_a_grant_for_the_v1_calculator(self):
        self.c.revise(Disclosure(study="unsupported"))
        with self.assertRaises(ValueError):
            self.c.review(("A",))
