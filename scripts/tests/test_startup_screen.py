import runpy
from pathlib import Path
import unittest

Screen = runpy.run_path(str(Path(__file__).resolve().parents[1] / "qualify-codex-startup-screen.py"))["Screen"]
CHOICES = (
    b"\x1b[10;1H> 1. Sign in with ChatGPT"
    b"\x1b[12;1H  2. Sign in with Device Code"
    b"\x1b[14;1H  3. Provide your own API key"
)

class ScreenTests(unittest.TestCase):
    def test_choices_are_current_rendered_rows(self):
        screen = Screen()
        for byte in CHOICES:
            screen.feed(bytes([byte]))
        self.assertTrue(screen.login_choices)
        screen.feed(b"\x1b[12;1H\x1b[2K")
        self.assertFalse(screen.login_choices)

    def test_early_banner_does_not_qualify(self):
        screen = Screen()
        screen.feed(b"Sign in with ChatGPT to use Codex as part of your paid plan\r\n"
                    b"or connect an API key for usage-based billing")
        self.assertFalse(screen.login_choices)

    def test_alternate_screen_or_clear_invalidates_old_choices(self):
        screen = Screen()
        screen.feed(CHOICES)
        self.assertTrue(screen.login_choices)
        screen.feed(b"\x1b[?1049h\x1b[2J")
        self.assertFalse(screen.login_choices)

    def test_split_synchronized_frame(self):
        screen = Screen()
        screen.feed(b"\x1b[?2026h" + CHOICES)
        self.assertFalse(screen.login_choices)
        screen.feed(b"\x1b[?2026l")
        self.assertTrue(screen.login_choices)
        screen.feed(b"\x1b[")
        self.assertFalse(screen.login_choices)

    def test_cursor_query_reply_and_unsupported_structural_command(self):
        screen = Screen()
        self.assertEqual(screen.feed(b"\x1b[3;8H\x1b[6n"), b"\x1b[3;8R")
        with self.assertRaises(ValueError):
            screen.feed(b"\x1b[10;20r")

    def test_reverse_index_discards_last_row(self):
        screen = Screen(height=3)
        screen.feed(b"\x1b[1;1H> 1. Sign in with ChatGPT"
                    b"\x1b[2;1H  2. Sign in with Device Code"
                    b"\x1b[3;1H  3. Provide your own API key")
        self.assertTrue(screen.login_choices)
        screen.feed(b"\x1b[H\x1bM")
        self.assertFalse(screen.login_choices)

    def test_bounded_input(self):
        screen = Screen()
        with self.assertRaises(ValueError):
            screen.feed(b"x" * (512 * 1024 + 1))

if __name__ == "__main__":
    unittest.main()
