"""Exercise the list measurements without opening a profile or starting a sidecar."""
from pathlib import Path
import json
import runpy
import sys
import unittest
from unittest.mock import patch

# Windows needs pywinpty only when actually starting a maintenance terminal.
with patch.dict(sys.modules, {"winpty": object()}):
    benchmark = runpy.run_path(str(Path(__file__).with_name("measure-session-storage.py")))


class ListMeasurementTests(unittest.TestCase):
    def sample(self, *bodies, storage="sqlite"):
        class Backend:
            calls = 0

            def expect(self, method, path):
                self.calls += 1
                raw = bodies[self.calls - 1]
                if self.calls == len(bodies):
                    refresh.stopped.set()
                return json.loads(raw), raw, 1

        refresh = benchmark["Refresh"](Backend(), storage, ["a", "b"])
        with patch.object(refresh.stopped, "wait"):
            refresh.start()
            refresh.join()
            return refresh.finish()

    def test_first_and_peak_track_wire_bytes_and_accept_reordering(self):
        first = '[{"id":"a","title":"\\u2603"},{"id":"b"}]'.encode()
        peak = b'[{"id":"b"},{"id":"a","title":"longer title"}]'
        result = self.sample(first, peak, first)
        self.assertEqual(result["firstResponseBytes"], len(first))
        self.assertEqual(result["responseBytes"], len(peak))
        self.assertEqual(result["count"], 3)

    def test_every_sqlite_refresh_must_match_the_running_sessions(self):
        first = b'[{"id":"a"},{"id":"b"}]'
        for ids in (["a"], ["a", "b", "old"], ["a", "a"], ["a", "b", "b"], ["old", "b"]):
            with self.subTest(ids=ids), self.assertRaisesRegex(RuntimeError, "running sessions"):
                self.sample(first, json.dumps([{"id": i} for i in ids]).encode())

    def test_sqlite_size_guard_includes_later_refreshes(self):
        body = b'[{"id":"a"},{"id":"b"}]'
        exact = body.ljust(32 * 1024)
        self.assertEqual(self.sample(exact)["responseBytes"], len(exact))
        with self.assertRaisesRegex(RuntimeError, "32769 bytes"):
            self.sample(body, exact + b" ")

    def test_report_distinguishes_first_and_peak_in_both_phases(self):
        row = {"storage": "sqlite", "records": 724, "sidecarRssMiB": 9,
               "refresh": {"p95Ms": 2, "firstResponseBytes": 50, "responseBytes": 70},
               "refreshDuringSearch": {"responseBytes": 80}}
        table = benchmark["show"]({"system": "test", "processors": 1, "source": "test",
                                   "results": [row], "failures": []})
        self.assertIn("| first list bytes | peak list bytes | peak list bytes during search |", table)
        self.assertIn("| 50 | 70 | 80 |", table)

    def test_json_baseline_keeps_history(self):
        body = b'[{"id":"a"},{"id":"b"},{"id":"old"}]'.ljust(50000)
        self.assertEqual(self.sample(body, storage="json")["responseBytes"], len(body))


if __name__ == "__main__":
    unittest.main()
