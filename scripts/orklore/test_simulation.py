import unittest
from unittest.mock import Mock, patch

from simulation import DAY, Study, Timeline, describe, example, example_timeline, invented_pair


class SimulationTests(unittest.TestCase):
    def setUp(self):
        self.study = Study()
        self.grant = self.study.enroll_example("A")
        self.study.adopt(self.grant, 35 * DAY)

    def test_worked_example(self):
        with patch("socket.socket", side_effect=AssertionError("network access")):
            self.assertEqual(example(), {
                "study": "instruction-scoping-v1",
                "before": {"eligible": 42, "known": 40, "passed_first": 24},
                "after": {"eligible": 44, "known": 40, "passed_first": 30},
            })

    def test_no_fixture_read_before_freeze_or_after_exclusion(self):
        source = Mock(side_effect=AssertionError("unauthorized read"))
        self.study.finish(self.grant, 70 * DAY - 1, source)
        self.study.consent.exclude("A")
        self.study.finish(self.grant, 70 * DAY, source)
        source.assert_not_called()

    def test_withdrawal_during_calculation_cannot_commit(self):
        def interrupt(*args):
            self.study.consent.withdraw()
            return {"stale": True}

        with patch("simulation.calculate", side_effect=interrupt) as calculate:
            self.study.finish(self.grant, 70 * DAY, example_timeline(self.grant))
            calculate.assert_called_once()
        self.assertIsNone(self.study.preview(self.grant, 70 * DAY))
        self.assertIsNone(Study().consent.grant("A"))

    def test_preview_is_a_copy_and_freezes_once(self):
        now = 70 * DAY
        self.study.finish(self.grant, now, example_timeline(self.grant))
        self.study.preview(self.grant, now)["after"].clear()
        self.study.finish(self.grant, now + 1, Mock(side_effect=AssertionError))
        self.assertEqual(self.study.preview(self.grant, now + 1), example())
        with patch("socket.socket", side_effect=AssertionError("network access")):
            self.assertIsNone(self.study.preview(self.grant, now + DAY))
        self.assertIsNone(self.study.preview(self.grant, now))

    def test_withdrawal_purges_preview(self):
        self.study.finish(self.grant, 70 * DAY, example_timeline(self.grant))
        self.study.consent.withdraw()
        self.assertIsNone(self.study.preview(self.grant, 70 * DAY))

    def test_clock_rollback_blocks_future_results(self):
        self.study.preview(self.grant, 34 * DAY)
        self.study.finish(self.grant, 70 * DAY, Mock(side_effect=AssertionError))
        self.assertIsNone(self.study.preview(self.grant, 70 * DAY))

    def test_rejoining_does_not_restore_old_preview_or_allow_stale_work(self):
        now = 70 * DAY
        self.study.finish(self.grant, now, example_timeline(self.grant))
        self.study.consent.exclude("A")
        replacement = self.study.enroll_example("A")
        self.assertEqual(replacement.start, now)
        self.assertIsNone(self.study.preview(replacement, now))
        self.study.finish(self.grant, now, Mock(side_effect=AssertionError))
        self.assertIsNone(self.study.preview(self.grant, now))

    def test_early_or_unrecorded_adoption_invalidates_comparison(self):
        for day, earlier in [(27, False), (35, True)]:
            study = Study()
            grant = study.enroll_example("A")
            study.adopt(grant, day * DAY, earlier_change=earlier)
            study.adopt(grant, 35 * DAY)
            study.finish(grant, 70 * DAY, Mock(side_effect=AssertionError))
            self.assertIsNone(study.preview(grant, 70 * DAY))

    def test_excluding_one_repository_preserves_the_other(self):
        study = Study()
        a, b = study.enroll_example("A"), study.enroll_example("B")
        study.adopt(a, 35 * DAY)
        study.adopt(b, 35 * DAY)
        study.consent.exclude("B")
        study.finish(b, 70 * DAY, Mock(side_effect=AssertionError))
        study.finish(a, 70 * DAY, example_timeline(a))
        self.assertEqual(study.preview(a, 70 * DAY), example())
        self.assertIsNone(study.preview(b, 70 * DAY))

    def test_cannot_backdate_rejoin(self):
        c = self.study.consent
        c.exclude("A")
        with self.assertRaises(ValueError):
            c.confirm(c.review(("A",)), 0)
        self.assertIsNone(c.grant("A"))

    def test_discard_does_not_revoke_consent(self):
        study = Study()
        grant = study.enroll_example("A")
        study.adopt(grant, 5)
        self.assertIs(study.consent.grant("A"), grant)

    def test_wrong_generation_or_repository_cannot_supply_evidence(self):
        other = Study().enroll_example("A")
        self.study.finish(self.grant, 70 * DAY, Timeline(other, Mock(side_effect=AssertionError)))
        self.assertIsNone(self.study.preview(self.grant, 70 * DAY))

    def test_local_rates(self):
        self.assertIn("60.0%", describe(example()))
        self.assertIn("75.0%", describe(example()))
        self.assertIn("40/44", describe(example()))

    def test_withdrawal_during_read_blocks_further_processing(self):
        def interrupt():
            self.study.consent.withdraw()
            return invented_pair(self.grant)

        with patch("simulation.calculate", side_effect=AssertionError("revoked")):
            self.study.finish(self.grant, 70 * DAY, Timeline(self.grant, interrupt))

    def test_gaps_or_competing_changes_block_preview(self):
        for flag in ("coverage", "comparable"):
            with self.subTest(flag=flag):
                study = Study()
                grant = study.enroll_example("A")
                study.adopt(grant, 35 * DAY)
                source = Timeline(grant, lambda: invented_pair(grant), **{flag: False})
                study.finish(grant, 70 * DAY, source)
                self.assertIsNone(study.preview(grant, 70 * DAY))
