"""Boundary cases for the invented one-grant comparison."""

import unittest
from dataclasses import replace

from calculator import Check, Task, calculate

DAY = 24
ADOPTION = 35 * DAY
NOW = 70 * DAY


def task(key, start):
    return Task(key, start, start + 1, "r1", "coding", "tool", "v1", ("lint", "test"))


def passes(tasks):
    return [
        Check(t.key, t.revision, name, 1, "pass", t.start + 1)
        for t in tasks for name in t.suite
    ]


class CalculatorTests(unittest.TestCase):
    def setUp(self):
        self.before = [task(f"b{i}", 0) for i in range(20)]
        self.after = [task(f"a{i}", ADOPTION) for i in range(20)]
        self.tasks = self.before + self.after
        self.checks = passes(self.tasks)

    def report(self, tasks=(), checks=(), **options):
        return calculate(0, ADOPTION, NOW, self.tasks + list(tasks),
                         self.checks + list(checks), **options)

    def test_half_open_windows_and_duplicate_observers(self):
        extras = [task("old", -1), task("gap", 28 * DAY), task("late", 63 * DAY),
                  task("last", 28 * DAY - 1)]
        self.assertEqual(self.report(extras + self.tasks, passes(extras) + self.checks), {
            "study": "instruction-scoping-v1",
            "before": {"eligible": 21, "known": 21, "passed_first": 21},
            "after": {"eligible": 20, "known": 20, "passed_first": 20},
        })

    def test_no_submission_stays_eligible_and_unknown_even_with_unbound_checks(self):
        extra = replace(task("unsubmitted", 0), revision=None)
        for checks in ([], passes([extra]), [Check(extra.key, None, "test", 1, "fail", 1)]):
            with self.subTest(checks=checks):
                report = self.report([extra], checks)
                self.assertIsNotNone(report)
                self.assertEqual(report["before"],
                                 {"eligible": 21, "known": 20, "passed_first": 20})

    def test_failure_survives_retry_and_missing_or_interrupted_peer(self):
        extras = [task("retry", 0), task("partial", 0), task("unknown", 0)]
        checks = [
            Check("retry", "r1", "test", 1, "fail", 1),
            Check("retry", "r1", "test", 2, "pass", 2),
            Check("retry", "r1", "lint", 1, "pass", 1),
            Check("partial", "r1", "lint", 1, "fail", 1),
            Check("partial", "r1", "test", 1, "interrupted", 1),
            Check("unknown", "r1", "test", 1, "fail", 1),
        ]
        self.assertEqual(self.report(extras, checks)["before"],
                         {"eligible": 23, "known": 23, "passed_first": 20})

    def test_conflict_overrides_known_failure_in_either_order(self):
        checks = [Check("extra", "r1", "lint", 1, result, 1)
                  for result in ("pass", "fail")]
        checks.append(Check("extra", "r1", "test", 1, "fail", 1))
        for order in (checks, reversed(checks)):
            self.assertEqual(self.report([task("extra", 0)], order)["before"],
                             {"eligible": 21, "known": 20, "passed_first": 20})

    def test_only_linked_required_first_attempts_before_each_freeze(self):
        for key, start, freeze, window in (("b", 0, ADOPTION, "before"),
                                            ("a", ADOPTION, NOW, "after")):
            extra = task(key, start)
            checks = [
                Check(key, "r1", "test", 1, "pass", freeze - 1),
                Check(key, "r1", "lint", 2, "pass", freeze - 1),
                Check(key, "r1", "lint", 1, "pass", freeze),
                Check(key, "r2", "lint", 1, "fail", freeze - 1),
                Check(key, "r1", "optional", 1, "fail", freeze - 1),
            ]
            self.assertEqual(self.report([extra], checks)[window],
                             {"eligible": 21, "known": 20, "passed_first": 20})
            checks.append(Check(key, "r1", "lint", 1, "fail", freeze - 1))
            self.assertEqual(self.report([extra], checks)[window],
                             {"eligible": 21, "known": 21, "passed_first": 20})

    def test_active_task_from_gap_blocks_until_end_at_adoption(self):
        gap = task("gap", ADOPTION - 1)
        self.assertIsNotNone(self.report([gap]))
        for end in (None, ADOPTION + 1):
            self.assertIsNone(self.report([replace(gap, end=end)]))

    def test_each_window_requires_twenty_known(self):
        for missing in ("b0", "a0"):
            checks = [check for check in self.checks if check.task != missing]
            unknown = [task(f"u{i}", 0) for i in range(50)]
            self.assertIsNone(calculate(0, ADOPTION, NOW, self.tasks + unknown, checks))

    def test_unknown_or_changed_conditions_and_ambiguous_tasks_block_pair(self):
        for fields in (dict(model="v2"), dict(revision=""), dict(category=""), dict(harness="other"),
                       dict(suite=()), dict(suite=("lint",)), dict(end=-1),
                       dict(key="b0", revision="r2")):
            with self.subTest(fields=fields):
                self.assertIsNone(self.report([replace(task("x", 0), **fields)]))
        self.assertIsNone(self.report(coverage=False))
        self.assertIsNone(self.report(comparable=False))

    def test_early_adoption_and_unfrozen_follow_up_block_report(self):
        self.assertIsNone(calculate(0, 28 * DAY - 1, NOW, self.tasks, self.checks))
        self.assertIsNone(calculate(0, ADOPTION, NOW - 1, self.tasks, self.checks))

    def test_preexisting_task_still_active_at_adoption_suppresses_pair(self):
        self.assertIsNone(self.report([replace(task("earlier", -1), end=ADOPTION + 1)]))
