"""End-to-end measurement uses only disposable, fixed Python examples."""

import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from fixture_store import Store
from measure import measure
from qualification import Pilot
from simulation import describe, example


class MeasureTests(unittest.TestCase):
    def test_real_fixture_runs_count_first_submissions_and_keep_unknowns(self):
        report = measure()
        self.assertEqual(report, {
            "study": "instruction-scoping-v1",
            "before": {"eligible": 22, "known": 20, "passed_first": 12},
            "after": {"eligible": 24, "known": 20, "passed_first": 15},
        })
        # The offline desktop demo ships no runner. Verify its embedded snapshot
        # against these executed checks without reading any desktop settings.
        preview = Path(__file__).resolve().parents[2] / "apps/desktop/tests/fixtures/orklorePreview.html"
        page = preview.read_text(encoding="utf-8")
        snapshot = page.split('<script id="measured-example" type="application/json">', 1)[1].split("</script>", 1)[0]
        self.assertEqual(json.loads(snapshot), report)
        summary = describe(report)
        self.assertIn("12/20", summary)
        self.assertIn("20/22", summary)
        self.assertIn("20/24", summary)
        self.assertIn("54.5% to 63.6%", summary)
        self.assertIn("62.5% to 79.2%", summary)
        self.assertIn("+15.0 percentage points", summary)
        self.assertIn("-1.1 to +24.6 percentage points", summary)
        self.assertIn("could reverse", summary)

    def test_measures_runner_evidence_instead_of_expected_case_names(self):
        with patch("fixture_runner._dispatch", return_value="fail"):
            report = measure()
        for name in ("before", "after"):
            self.assertEqual(report[name]["passed_first"], 0)
        self.assertEqual(report["before"]["known"], 20)
        self.assertEqual(report["after"]["known"], 22)

    def test_interruption_suppresses_comparison_and_purges(self):
        pilots = []

        def capture(store, checkout):
            pilots.append(Pilot(store, checkout))
            return pilots[-1]

        with patch("measure.Pilot", side_effect=capture), patch(
            "fixture_runner._dispatch", return_value="interrupted"
        ) as run:
            self.assertIsNone(measure())
            self.assertEqual(run.call_count, 55)
        pilot, = pilots
        self.assertFalse(pilot.store.path.exists())
        self.assertIsNone(pilot.study.consent.grant("invented"))
        self.assertFalse(any((pilot.admissions, pilot.submissions, pilot.reservations, pilot.results)))

    def test_withdrawal_during_a_check_suppresses_all_output(self):
        with TemporaryDirectory() as directory:
            store = Store(Path(directory))

            def withdraw(case, output):
                store.withdraw()
                return "pass"

            with patch("measure.Store", return_value=store), patch("fixture_runner._dispatch", side_effect=withdraw) as run:
                self.assertIsNone(measure())
                run.assert_called_once()
            self.assertFalse(store.cleanup_pending())

    def test_sensitivity_uses_all_starts_and_does_not_extend_the_report(self):
        report = example()
        text = describe(report)
        self.assertEqual(report, example())
        self.assertIn("57.1% to 61.9%", text)
        self.assertIn("68.2% to 77.3%", text)
        self.assertIn("40/42", text)
        self.assertIn("40/44", text)
        self.assertIn("+6.3 to +20.1 percentage points", text)
        self.assertNotIn("could reverse", text)
