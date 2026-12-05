import unittest
from unittest.mock import patch

from codex_terminal_color_preflight import CASES, TRANSCRIPT, run_case


class TerminalColorPreflightTests(unittest.TestCase):
    def test_trial_cases_keep_display_hint_and_replies_independent(self):
        actual = {
            case.name: (case.colorfgbg, case.display_palette, case.reply_slots, case.syntax_theme)
            for case in CASES
        }
        self.assertEqual(actual, {
            "fallback": (None, "dark", (), None),
            "hint-light": ("0;15", "dark", (), None),
            "hint-dark": ("15;0", "dark", (), None),
            "replies-light": (None, "light", (10, 11), None),
            "replies-dark": (None, "dark", (10, 11), None),
            "conflict-light": ("15;0", "light", (10, 11), None),
            "conflict-dark": ("0;15", "dark", (10, 11), None),
            "partial-light": (None, "light", (11,), None),
            "fixed-light": (None, "light", (10, 11), "catppuccin-mocha"),
            "fixed-dark": (None, "dark", (10, 11), "catppuccin-mocha"),
            "manual-light": (None, "light", (), None),
        })

    def test_exact_replies_and_later_keystroke_reach_the_pty_child(self):
        expected = {
            "conflict-light": (b"\x1b]10;rgb:1f1f/2323/2828\x1b\\", b"\x1b]11;rgb:f7f7/f8f8/f9f9\x1b\\"),
            "conflict-dark": (b"\x1b]10;rgb:c9c9/cece/d6d6\x1b\\", b"\x1b]11;rgb:1111/1313/1919\x1b\\"),
            "partial-light": (b"\x1b]11;rgb:f7f7/f8f8/f9f9\x1b\\",),
        }
        for case in CASES:
            if case.name in expected:
                with self.subTest(case=case.name):
                    result = run_case(case)
                    query = b"\x1b[c\x1b[6n\x1b]10;?\x1b\\\x1b]11;?\x1b\\"
                    self.assertEqual(result["query_batch_hex"], query.hex())
                    self.assertEqual(result["child"]["probe_input_hex"], b"".join(expected[case.name]).hex())
                    self.assertEqual(result["child"]["colorfgbg"], case.colorfgbg)
                    self.assertEqual(result["child"]["keystroke"], "k")
                    self.assertEqual(tuple(reply["slot"] for reply in result["replies"]), case.reply_slots)
                    self.assertTrue(all(0 <= reply["elapsed_ms"] < 250 for reply in result["replies"]))

    def test_canonical_input_drops_the_replies(self):
        light = next(case for case in CASES if case.name == "replies-light")
        result = run_case(light, raw=False)
        self.assertEqual(result["child"]["probe_input_hex"], "")
        self.assertEqual(result["replies"], [])
        self.assertFalse(result["line_discipline"]["raw_no_echo"])
        self.assertEqual(result["child"]["keystroke"], "k")

    def test_expired_child_window_drops_the_replies(self):
        light = next(case for case in CASES if case.name == "replies-light")
        with patch("codex_terminal_color_preflight.time.clock_gettime_ns", return_value=2**62):
            result = run_case(light)
        self.assertTrue(result["line_discipline"]["raw_no_echo"])
        self.assertEqual(result["replies"], [])
        self.assertEqual(result["child"]["probe_input_hex"], "")
        self.assertEqual(result["child"]["keystroke"], "k")

    def test_late_write_completion_rejects_the_evidence(self):
        import time

        light = next(case for case in CASES if case.name == "replies-light")
        original_clock = time.clock_gettime_ns

        def timestamps():
            yield original_clock(time.CLOCK_MONOTONIC)
            yield 2**62

        with patch("codex_terminal_color_preflight.time.clock_gettime_ns", side_effect=timestamps()):
            with self.assertRaisesRegex(RuntimeError, "OSC 10 write completed after the probe deadline"):
                run_case(light)

    def test_transcript_and_diff_cover_the_same_synthetic_change(self):
        self.assertTrue(TRANSCRIPT["prompt"])
        self.assertIn("```python\n" + TRANSCRIPT["after"] + "```", TRANSCRIPT["assistant"])
        self.assertEqual(TRANSCRIPT["before"], 'status = "old"\n')
        self.assertEqual(TRANSCRIPT["after"], 'status = "ready"\n')


if __name__ == "__main__":
    unittest.main()
