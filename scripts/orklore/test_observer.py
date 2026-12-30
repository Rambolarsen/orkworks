"""Invented Taskmaster evidence only."""

from contextlib import redirect_stdout
from io import StringIO
import unittest
from unittest.mock import patch

from observer import Report, compare, main, summarize


class ObserverTests(unittest.TestCase):
    def test_denominators_include_unreported_recommendations(self):
        group = ((), (Report(1, 1, "not_run"),), (Report(1, 2, "passed"),),
                 (Report(1, 3, "failed"),), (Report(1, 4, review="findings"),))
        self.assertEqual(summarize(group), dict(total=5, known=2, passed=1, not_run=1,
                                                missing=2, reviewed=1, findings=1, cleared=0))

    def test_superseding_reports_replace_pass_and_count_findings_once(self):
        first = Report(1, 1, "passed", "findings")
        second = Report(2, 2, "passed", "findings")
        last = Report(3, 3, "failed", "no_findings")
        result = summarize(((first, first, second, last, last),))
        self.assertEqual(result, dict(total=1, known=1, passed=0, not_run=0, missing=0,
                                      reviewed=1, findings=1, cleared=1))

    def test_new_findings_do_not_erase_an_earlier_clean_follow_up(self):
        history = (Report(1, 1, "passed", "findings"),
                   Report(2, 2, "passed", "no_findings"),
                   Report(3, 3, "passed", "findings"))
        result = summarize((history,))
        self.assertEqual(result["findings"], 1)
        self.assertEqual(result["cleared"], 1)

    def test_no_credit_for_revised_metadata_or_unusable_evidence(self):
        a = Report(1, 1, "passed", "findings")
        same = Report(2, 1, "passed", "no_findings")
        stale = Report(2, 2, "passed", "no_findings", usable=False)
        result = summarize(((a, same), (a, stale), (stale,)))
        self.assertEqual(result, dict(total=3, known=1, passed=1, not_run=0, missing=2,
                                      reviewed=1, findings=1, cleared=0))

    def test_reject_conflicts_regressions_and_unrecognized_fields(self):
        for history in ((Report(2, 1), Report(1, 2)), (Report(1, 1), Report(1, 2))):
            with self.assertRaises(ValueError):
                summarize((history,))
        for args in ((True, 1), (0, 1), (1, -1), (1, 1, "yes"), (1, 1, None, "clean"),
                     (1, 1, None, None, 1)):
            with self.assertRaises(ValueError):
                Report(*args)
        with self.assertRaises(TypeError):
            Report(1, 1, command="private command")

    def test_zero_coverage_has_no_rate(self):
        text = compare((), ((),))
        self.assertIn("0/0 (n/a)", text)
        self.assertIn("1/1 (100.0%)", text)
        self.assertNotIn("0/0 (0.0%)", text)

    def test_only_synthetic_flag_and_aggregate_output(self):
        with patch("observer.compare") as run:
            for args in ([], ["--live"], ["--synthetic", "file"]):
                with self.assertRaises(SystemExit):
                    main(args)
            run.assert_not_called()
        output = StringIO()
        with redirect_stdout(output):
            main(["--synthetic"])
        text = output.getvalue()
        self.assertIn("Synthetic", text)
        self.assertIn("Before", text)
        self.assertIn("After", text)
        self.assertIn("Reported passes", text)
        self.assertIn("Review coverage", text)
        self.assertNotIn("snapshot", text)
        self.assertNotIn("Report(", text)
