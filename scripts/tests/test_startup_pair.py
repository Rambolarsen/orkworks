import runpy
from pathlib import Path
import unittest
from types import SimpleNamespace
from unittest.mock import Mock

scope = runpy.run_path(str(Path(__file__).resolve().parents[1] / "qualify-protected-codex-hosted-startup.py"))
qualify_pair = scope["qualify_pair"]

class PairTests(unittest.TestCase):
    def test_paired_evidence(self):
        qualify_pair(SimpleNamespace(choices=True, account=True, accepts=3, clean=True),
                     SimpleNamespace(choices=True, account=False, accepts=0, clean=True),
                     healthy=True)

    def test_late_accept_during_final_drain_denies_isolation(self):
        relay = SimpleNamespace(records=[], active=[])
        def drain():
            relay.records.append(object())
        with self.assertRaises(ValueError):
            scope["drain_arm"](relay, 0, False, drain)

    def test_recorder_identity_loss_stops_pump(self):
        peer = SimpleNamespace(poll=lambda: None)
        relay = SimpleNamespace(tick=Mock())
        check = Mock(side_effect=ValueError("fixture path identity"))
        with self.assertRaisesRegex(ValueError, "fixture path identity"):
            scope["pump_peer"](peer, Mock(), relay, check)
        relay.tick.assert_not_called()

    def test_false_passes_denied(self):
        for field, value in [("choices", False), ("account", False), ("clean", False), ("accepts", 0)]:
            good = dict(choices=True, account=True, accepts=3, clean=True)
            good[field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                qualify_pair(SimpleNamespace(**good),
                             SimpleNamespace(choices=True, account=False, accepts=0, clean=True), healthy=True)
        for field, value in [("choices", False), ("clean", False), ("accepts", 1)]:
            isolated = dict(choices=True, account=False, accepts=0, clean=True)
            isolated[field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                qualify_pair(SimpleNamespace(choices=True, account=True, accepts=3, clean=True),
                             SimpleNamespace(**isolated), healthy=True)
        with self.assertRaises(ValueError):
            qualify_pair(SimpleNamespace(choices=True, account=True, accepts=3, clean=True),
                         SimpleNamespace(choices=True, account=False, accepts=0, clean=True), healthy=False)

if __name__ == "__main__":
    unittest.main()
