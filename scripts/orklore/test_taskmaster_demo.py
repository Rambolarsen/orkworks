"""Guard the fixed development exercise and embedded aggregate example."""

import json
from pathlib import Path
import unittest
from unittest.mock import patch

import taskmaster_demo
from observer import summarize


class DesktopDemoTests(unittest.TestCase):
    def test_refuse_any_other_input_before_launch(self):
        with patch("taskmaster_demo.subprocess.run") as run:
            for args in ([], ["--synthetic", "workspace"], ["--live"]):
                with self.assertRaises(SystemExit):
                    taskmaster_demo.main(args)
            run.assert_not_called()

    def test_desktop_preview_matches_observed_packet_counts(self):
        path = Path(__file__).resolve().parents[2] / "apps/desktop/tests/fixtures/orklorePreview.html"
        data = path.read_text(encoding="utf-8").split('<script id="workflow-counts" type="application/json">', 1)[1]
        expected = json.loads(data.split("</script>", 1)[0])
        before, after = taskmaster_demo.groups()
        self.assertEqual(expected, [summarize(group) for group in (before, after)])
