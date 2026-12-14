import copy
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from privacy_review import load_register, review, validate, unique_keys


class PrivacyReviewTest(unittest.TestCase):
    def setUp(self):
        self.data = load_register()
        self.ids = self.data["activities"]

    def test_live_register_and_declarations(self):
        validate(self.data)
        self.assertFalse(review("Privacy: unchanged - Adjust spacing", self.ids, ["README.md"]))
        self.assertFalse(review("Privacy: changed [replay, peon] - Narrow inputs", self.ids, []))

    def test_no_implicit_pass(self):
        for body in ("", "Privacy: unchanged - ", "Privacy: changed - New field",
                     "Privacy: changed [unknown] - New field",
                     "Privacy: unchanged - ok\nPrivacy: unchanged - again"):
            with self.subTest(body=body), self.assertRaises(ValueError):
                review(body, self.ids, [])

    def test_unchanged_still_flags_runtime_code(self):
        self.assertTrue(review("Privacy: unchanged - Refactor", self.ids,
                               ["crates/orkworksd/src/new.rs"]))

    def test_examples_do_not_count(self):
        line = "Privacy: unchanged - Layout only"
        for example in (f"<!--\n{line}\n-->", f"```text\n{line}\n```",
                        f"~~~\n{line}\n~~~", "    " + line):
            with self.subTest(example=example):
                with self.assertRaises(ValueError):
                    review(example, self.ids, [])
                self.assertFalse(review(example + "\n\n" + line, self.ids, []))

    def test_integration_and_site_warnings(self):
        for path in ("opencode.json", ".mcp.json", "docs/package.json"):
            with self.subTest(path=path):
                self.assertTrue(review("Privacy: unchanged - Version bump", self.ids, [path]))

    def test_invalid_register(self):
        for key, value in [("recipient", "missing"), ("retention", "missing"),
                           ("purpose", " "), ("evidence", "../outside"),
                           ("evidence", "not-a-file"), ("review", "missing")]:
            data = copy.deepcopy(self.data)
            data["activities"]["replay"][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                validate(data)

    def test_event_file_with_missing_and_valid_body(self):
        with tempfile.TemporaryDirectory() as directory:
            event = Path(directory) / "event.json"
            for body, expected in [(None, 1), ("Privacy: unchanged - Only copy edits", 0)]:
                event.write_text(json.dumps({"pull_request": {"body": body}}))
                result = subprocess.run(
                    [sys.executable, "-B", Path(__file__).with_name("privacy_review.py"), "--pr"],
                    env=dict(os.environ, GITHUB_EVENT_PATH=str(event)),
                    capture_output=True, text=True,
                )
                self.assertEqual(result.returncode, expected, result.stderr)
                if body is None:
                    self.assertIn("exactly one", result.stderr)

    def test_duplicate_ids(self):
        with self.assertRaises(ValueError):
            unique_keys([("replay", {}), ("replay", {})])


if __name__ == "__main__":
    unittest.main()
