"""Qualification cases for the invented workflow in specs/orklore-evidence.md."""

import unittest
from dataclasses import replace
from unittest.mock import patch

from calculator import FREEZE, Task, calculate
from evidence import Admission, Evidence, Reservation, Result, Submission, adapt
from simulation import Study, Timeline, invented_pair
from stream import Delivery, Stream


def recorded(*facts):
    return Stream(facts, tuple(Delivery(i, f, f.at) for i, f in enumerate(facts, 1)))


class EvidenceTests(unittest.TestCase):
    def setUp(self):
        self.study = Study()
        self.grant = g = self.study.enroll_example("A")
        self.study.adopt(g, FREEZE)
        self.task = Task("task", 1, 12, None, "fix", "tool", "v1", ("lint", "unit"))
        self.evidence = Evidence(
            recorded(Admission(g, 1, self.task)),
            recorded(Submission(g, 2, "task", "a"), Submission(g, 5, "task", "b")),
            recorded(Reservation(g, 3, 1, "lint"), Reservation(g, 6, 2, "lint")),
            recorded(Result(g, 4, 1, "fail"), Result(g, 7, 2, "pass")),
            clear_at_adoption=True,
        )

    def read(self, **changes):
        return adapt(replace(self.evidence, **changes), self.grant, FREEZE)

    def test_retry_in_another_run_cannot_replace_first_failure(self):
        tasks, checks = self.read()
        self.assertEqual(tasks, [replace(self.task, revision="a")])
        self.assertEqual([(c.name, c.result) for c in checks], [("lint", "fail")])

    def test_session_handoff_does_not_multiply_starts_or_omit_abandonment(self):
        first = self.evidence.admissions.expected[0]
        second = Admission(self.grant, 2, replace(self.task, key="other", start=2))
        tasks, _ = self.read(admissions=recorded(first, first, second))
        self.assertEqual([(t.key, t.revision) for t in tasks], [("task", "a"), ("other", None)])

    def test_never_combine_passes_across_candidates(self):
        g = self.grant
        _, checks = self.read(
            reservations=recorded(Reservation(g, 3, 1, "unit"), Reservation(g, 6, 2, "lint")),
            results=recorded(Result(g, 4, 1, "pass"), Result(g, 7, 2, "pass")))
        self.assertEqual([c.name for c in checks], ["unit"])

    def test_reserved_without_outcome_cannot_be_replaced_by_retry(self):
        g = self.grant
        _, checks = self.read(
            reservations=recorded(Reservation(g, 3, 1, "unit"), Reservation(g, 6, 1, "unit")),
            results=recorded(Result(g, 7, 2, "pass")))
        self.assertEqual(checks, [])

    def test_delayed_reservation_and_duplicate_result(self):
        r = self.evidence.reservations
        first, second = r.deliveries
        delayed = replace(r, deliveries=(second, replace(first, received=9)))
        results = self.evidence.results
        _, checks = self.read(reservations=delayed,
                              results=replace(results, deliveries=results.deliveries * 2))
        self.assertEqual([(c.result, c.received) for c in checks], [("fail", 9)])

    def test_lost_admission_submission_reservation_or_recorded_result_blocks_pair(self):
        for name in ("admissions", "submissions", "reservations", "results"):
            with self.subTest(stream=name):
                stream = getattr(self.evidence, name)
                self.assertIsNone(self.read(**{name: replace(stream, deliveries=stream.deliveries[1:])}))

    def test_baseline_gap_cannot_be_repaired_by_follow_up(self):
        results = self.evidence.results
        first, second = results.deliveries
        late = replace(first, received=FREEZE)
        self.assertIsNone(self.read(results=replace(results, deliveries=(late, second))))

    def test_unknown_adoption_order_and_impossible_execution_order(self):
        self.assertIsNone(self.read(clear_at_adoption=None))
        self.assertIsNone(self.read(results=recorded(Result(self.grant, 2, 1, "pass"))))

    def test_result_without_reservation_or_from_another_grant(self):
        self.assertIsNone(self.read(results=recorded(Result(self.grant, 7, 99, "pass"))))
        foreign = Study().enroll_example("A")
        self.assertIsNone(self.read(results=recorded(Result(foreign, 4, 1, "pass"))))

    def test_rewrapped_evidence_after_rejoin_is_rejected(self):
        self.study.consent.withdraw()
        fresh = self.study.enroll_example("A")
        self.study.adopt(fresh, 2 * FREEZE)
        valid = invented_pair(fresh)
        first, *rest = valid.results.expected
        mixed = replace(valid, results=recorded(replace(first, grant=self.grant), *rest))
        with patch("simulation.calculate", side_effect=AssertionError("stale grant")):
            self.study.finish(fresh, 3 * FREEZE, Timeline(fresh, lambda: mixed))
        self.assertIsNone(self.study.preview(fresh, 3 * FREEZE))

    def test_no_preview_when_a_recorded_failure_is_lost(self):
        evidence = invented_pair(self.grant)
        results = evidence.results
        gap = tuple(d for d in results.deliveries if d.fact.result != "fail")
        incomplete = replace(evidence, results=replace(results, deliveries=gap))
        self.study.finish(self.grant, 2 * FREEZE, Timeline(self.grant, lambda: incomplete))
        self.assertIsNone(self.study.preview(self.grant, 2 * FREEZE))

    def test_skipped_check_is_unknown_unless_a_peer_failed(self):
        evidence = invented_pair(self.grant)
        # Skip the first pass, then separately the peer of the first failure.
        peer = next(i for i, f in enumerate(evidence.results.expected) if f.result == "fail") + 1
        for index, expected in ((0, (39, 23)), (peer, (40, 24))):
            with self.subTest(index=index):
                facts = list(evidence.results.expected)
                facts[index] = replace(facts[index], result="skipped")
                inputs = adapt(replace(evidence, results=recorded(*facts)), self.grant, FREEZE)
                self.assertIsNotNone(inputs)
                before = calculate(0, FREEZE, 2 * FREEZE, *inputs)["before"]
                self.assertEqual((before["known"], before["passed_first"]), expected)

    def test_invalid_producer_reference_is_not_an_integer_position(self):
        stream = self.evidence.results
        first, second = stream.expected
        invalid = replace(stream, expected=(replace(first, reservation=True), second))
        self.assertIsNone(self.read(results=invalid))

    def test_same_revision_resubmitted_is_still_a_different_candidate(self):
        first, second = self.evidence.submissions.expected
        submissions = recorded(first, replace(second, revision=first.revision))
        _, checks = self.read(submissions=submissions)
        self.assertEqual([c.result for c in checks], ["fail"])

    def test_result_recorded_at_baseline_freeze_cannot_overwrite_baseline(self):
        g = self.grant
        evidence = invented_pair(g)
        first = evidence.results.expected[0]
        late = replace(first, at=FREEZE, result="fail")
        facts = sorted((*evidence.results.expected, late), key=lambda f: f.at)
        inputs = adapt(replace(evidence, results=recorded(*facts)), g, FREEZE)
        report = calculate(0, FREEZE, 2 * FREEZE, *inputs)
        self.assertEqual(report["before"]["passed_first"], 24)

    def test_rejoined_demo_uses_only_current_enrollment_times(self):
        self.study.consent.withdraw()
        fresh = self.study.enroll_example("A")
        self.study.adopt(fresh, 2 * FREEZE)
        self.study.finish(fresh, 3 * FREEZE, Timeline(fresh, lambda: invented_pair(fresh)))
        report = self.study.preview(fresh, 3 * FREEZE)
        self.assertIsNotNone(report)
        self.assertEqual(report["after"]["known"], 40)

    def test_accepted_but_unbound_submission_pins_unknown_before_a_later_pass(self):
        first, later = self.evidence.submissions.expected
        g = self.grant
        tasks, checks = self.read(
            submissions=recorded(replace(first, revision=None), later),
            reservations=recorded(Reservation(g, 6, 2, "lint")),
            results=recorded(Result(g, 7, 1, "pass")))
        self.assertEqual(tasks, [self.task])
        self.assertEqual(checks, [])

    def test_unbound_submission_cannot_have_dispatch_evidence(self):
        first, later = self.evidence.submissions.expected
        self.assertIsNone(self.read(submissions=recorded(replace(first, revision=None), later)))
        self.assertIsNone(self.read(submissions=recorded(replace(first, revision=""), later)))
