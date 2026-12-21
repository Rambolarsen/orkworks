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
from unittest.mock import patch

from privacy_review import (load_register, quarterly_report, register_impact, report_impact,
                            review, unique_keys, validate)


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
                    env=dict(os.environ, GITHUB_EVENT_PATH=str(event), GITHUB_STEP_SUMMARY=""),
                    capture_output=True, text=True,
                )
                self.assertEqual(result.returncode, expected, result.stderr)
                if body is None:
                    self.assertIn("exactly one", result.stderr)

    def test_summary_write_failure_remains_advisory(self):
        with tempfile.TemporaryDirectory() as directory, \
                patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": directory}), \
                patch("builtins.print") as output:
            report_impact(self.data, {"replay"}, [])
        self.assertIn("Declared without a register edit", output.call_args_list[0].args[0])
        self.assertEqual(output.call_args.args[0], "::warning::Could not write privacy job summary.")

    def test_dedicated_record_does_not_flag_unrelated_activities(self):
        before = copy.deepcopy(self.data)
        before["recipients"]["dedicated-test"] = {"destination": "one", "region": "one"}
        before["activities"]["replay"]["recipient"] = "dedicated-test"
        after = copy.deepcopy(before)
        after["recipients"]["dedicated-test"]["region"] = "two"
        report, warn = register_impact(before, after, {"replay"})
        self.assertFalse(warn)
        self.assertNotIn("not declared", report)

    def test_shared_changes_show_all_affected_activities_and_omissions(self):
        before = copy.deepcopy(self.data)
        before["activities"] = {name: self.ids["replay"].copy() for name in ("first", "second")}
        for section, key, field in (("recipients", "recipient", "destination"),
                                    ("policies", "retention", "duration"),
                                    ("reviews", "review", "owner")):
            after = copy.deepcopy(before)
            shared = before["activities"]["first"][key]
            after[section][shared][field] = "private sentinel"
            report, warn = register_impact(before, after, {"first"})
            with self.subTest(section=section):
                self.assertTrue(warn)
                self.assertIn(f"`{shared}`", report)
                self.assertNotIn("sentinel", report)
                missing = next(line for line in report.splitlines() if "not declared" in line)
                self.assertIn("`second`", missing)
                self.assertNotIn("`first`", missing)

    def test_added_edited_and_removed_ids_are_visible(self):
        after = copy.deepcopy(self.data)
        after["activities"]["new-handler"] = after["activities"].pop("sessions")
        after["activities"]["replay"]["route"] = "private sentinel"
        report, warn = register_impact(self.data, after, {"new-handler", "replay"})
        self.assertTrue(warn)
        self.assertIn("Added activities: `new-handler`", report)
        self.assertIn("Edited activities: `replay`", report)
        self.assertIn("Removed activities: `sessions`", report)
        self.assertNotIn("sentinel", report)

    def test_declared_edit_and_already_covered_processing(self):
        after = copy.deepcopy(self.data)
        after["activities"]["replay"]["purpose"] = "different"
        report, warn = register_impact(self.data, after, {"replay", "peon"})
        self.assertFalse(warn)
        self.assertIn("Declared without a register edit: `peon`", report)
        self.assertEqual(register_impact(self.data, self.data, set()), ("", False))

    def test_invalid_base_warns_without_printing_untrusted_metadata(self):
        with patch.object(subprocess, "check_output", return_value=b'{"private sentinel":1}'), \
                patch("builtins.print") as output:
            report_impact(self.data, set(), ["privacy/processing-register.json"])
        output.assert_called_once_with(
            "::warning::Base register unavailable or invalid. Compare processing manually.")

    def test_unchanged_register_needs_no_git_lookup_for_declared_ids(self):
        with patch.object(subprocess, "check_output") as git, \
                patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}), patch("builtins.print") as out:
            report_impact(self.data, {"replay"}, ["scripts/example.py"])
        git.assert_not_called()
        self.assertIn("Declared without a register edit: `replay`", out.call_args.args[0])

    def test_pr_compares_first_parent_without_leaking_free_text(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            script = root / "scripts/privacy_review.py"
            script.parent.mkdir()
            shutil.copyfile(Path(__file__).with_name(script.name), script)
            register = root / "privacy/processing-register.json"
            register.parent.mkdir()
            (root / "source.md").touch()
            for row in self.ids.values():
                row["evidence"] = "source.md"

            def git(*args):
                subprocess.run(["git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                                *args], cwd=root, capture_output=True, check=True)

            git("init", "-q")
            for value in ("base", "private sentinel"):
                self.ids["replay"]["fields"] = value
                register.write_text(json.dumps(self.data))
                git("add", ".")
                git("commit", "-qm", "fixture")
            summary = root / "summary"
            event = root / "event"
            event.write_text(json.dumps({"pull_request": {"body": "Privacy: unchanged - private sentinel"}}))
            result = subprocess.run(
                [sys.executable, "-B", script, "--pr"],
                env=dict(os.environ, GITHUB_EVENT_PATH=str(event), GITHUB_STEP_SUMMARY=str(summary)),
                capture_output=True, text=True, check=True)
            self.assertIn("::warning::", result.stdout)
            self.assertTrue(summary.exists())
            self.assertIn("Edited activities: `replay`", summary.read_text())
            self.assertNotIn("sentinel", summary.read_text() + result.stdout + result.stderr)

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
