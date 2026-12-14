import copy
from datetime import date
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from privacy_review import quarterly_report, load_register, review, validate, unique_keys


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

    def test_quarterly_review_deadlines_and_scope(self):
        for row in self.data["reviews"].values():
            row.update(reviewed="2026-12-14", next="2027-03-14")
        original = copy.deepcopy(self.data)
        for day, label in [(13, "Upcoming"), (14, "Due today"), (15, "Overdue")]:
            report, due = quarterly_report(self.data, date(2027, 3, day))
            self.assertEqual(bool(due), day >= 14)
            self.assertIn(label, report)
            for key in self.ids:
                self.assertIn(f"`{key}`", report)
        self.assertEqual(self.data, original)

    def test_due_cli_publishes_summary_before_failing(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "scripts").mkdir()
            (root / "privacy").mkdir()
            script = root / "scripts/privacy_review.py"
            shutil.copyfile(Path(__file__).with_name(script.name), script)
            (root / "source.md").write_text("Synthetic evidence")
            for activity in self.ids.values():
                activity["evidence"] = "source.md"
            for row in self.data["reviews"].values():
                row.update(reviewed="2000-01-01", next="2000-04-01")
            register = root / "privacy/processing-register.json"
            register.write_text(json.dumps(self.data))
            summary = root / "summary.md"
            result = subprocess.run(
                [sys.executable, "-B", script, "--quarterly"],
                env=dict(os.environ, GITHUB_STEP_SUMMARY=str(summary)),
                capture_output=True, text=True, encoding="utf-8",
            )
            self.assertEqual(result.returncode, 1)
            self.assertIn("Privacy review due for", result.stderr)
            self.assertIn("Overdue", summary.read_text(encoding="utf-8"))
            self.assertEqual(summary.read_text(encoding="utf-8"), result.stdout)
            self.assertEqual(json.loads(register.read_text()), self.data)

    def test_mixed_deadlines_and_future_review(self):
        for row in self.data["reviews"].values():
            row.update(reviewed="2026-12-14", next="2027-06-14")
        self.data["reviews"]["handoff"]["next"] = "2027-03-14"
        report, due = quarterly_report(self.data, date(2027, 3, 14))
        self.assertEqual(due, ["handoff"])
        self.assertIn("subprocessors", report)
        self.data["reviews"]["handoff"]["reviewed"] = "2027-03-13"
        with self.assertRaises(ValueError):
            quarterly_report(self.data, date(2027, 3, 12))

    def test_duplicate_ids(self):
        with self.assertRaises(ValueError):
            unique_keys([("replay", {}), ("replay", {})])


if __name__ == "__main__":
    unittest.main()
