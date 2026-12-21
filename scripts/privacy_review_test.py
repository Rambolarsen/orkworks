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
                            review, unique_keys, validate, source_signals, source_report,
                            report_source_changes)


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

    def test_added_handlers_and_connections(self):
        for kind, examples in {
            "Handler": ["ipcMain.handle('read', fn)", "deps.ipc.on('write', fn)",
                        ".route(", "router.route_service(path, svc)", "deps.handle('save', fn)"],
            "Outbound": ["await fetcher(sidecarUrl(port, path), options)", "backendFetch(path)",
                         "fetchImpl(url, opts)", "await deps.fetch(input)", "new WebSocket(url)", "net.request(opts)",
                         "client.post(&url).json(&body).send()", "reqwest::Client::builder()",
                         "TcpStream::connect(addr)", "connect_async(request)", "requests.post(url)",
                         "urllib.request.urlopen(url)", "https://example.invalid/api"],
        }.items():
            for line in examples:
                with self.subTest(line=line):
                    self.assertIn(kind, source_signals(line))
        for line in ("// fetch(url)", "  # requests.post(url)", "queue.send(value)",
                     "cache.get(key)", "self.request(Command::History)", "handle.resolve()"):
            self.assertFalse(source_signals(line))

    def test_persistent_writes_and_sql(self):
        for line in (
                "std::fs::write(path, data)?", "File::create(path)", "file.write_all(&bytes)", "staged.write_all(contents)",
                "atomic_write::stage(path, bytes)", "atomic_write::stage_private(path, bytes)",
                "atomic_write::publish(staged, target)",
                "store.write_session(meta)", "try_write_session_if_owned_when(id, record)",
                "open(path, 'r+b')", "writeFileSync(path, json)",
                "fs.promises.appendFile(file, msg)", "localStorage.setItem(key, value)",
                "window.sessionStorage.setItem(key, text)", "indexedDB.open(name)",
                "document.cookie = value", "path.write_text(data)", "path.write_bytes(blob)",
                "with open(path, 'ab') as f:", 'open(path, mode="w", encoding="utf-8")',
                "INSERT OR REPLACE INTO sessions", "insert into events values (?)",
                'UPDATE "sessions" SET body = ?', "CREATE TABLE IF NOT EXISTS prompts (",
                "ALTER TABLE sessions ADD COLUMN notes TEXT"):
            with self.subTest(line=line):
                self.assertIn("Storage", source_signals(line))

    def test_logging_and_telemetry(self):
        for line in ("warn!(%error, path)", "debug!(?session)", "tracing::warn!(?payload)", "log::error!(msg)", "eprintln!(msg)",
                     "console.debug(value)", "logger.warn(error)", "logging.exception(error)"):
            with self.subTest(line=line):
                self.assertIn("Logging", source_signals(line))
        for line in ("navigator.sendBeacon(url, data)", "analytics.track(event)",
                     "posthog.capture(name, properties)", "Sentry.captureException(err)",
                     "crashReporter.start(options)", "telemetry.trackEvent(event)",
                     "gtag('event', name)", "metrics::counter!(name)"):
            with self.subTest(line=line):
                self.assertIn("Telemetry", source_signals(line))

    def test_reads_in_memory_work_and_comments_stay_quiet(self):
        for line in ("localStorage.getItem(key)", "map.set(key, value)", "stdin.write_all(&prompt)",
                     "stream.write_all(payload)", "fs.readFile(path)",
                     "open(path, 'r')", "open(path, encoding='utf-8')", "console.timeEnd(label)",
                     "Math.log(value)", "queue.push(record)", "state.update(value)",
                     "SELECT * FROM prompts", "-- INSERT INTO test", "// logger.info(msg)",
                     "let copy = document.cookie === value", "client.track_changes()"):
            with self.subTest(line=line):
                self.assertFalse(source_signals(line))

    def test_private_sources_with_multiple_categories_and_split_calls(self):
        report = source_report([
            "diff --git a/x b/x", "+++ b/service.ts", "@@ -1 +1,3 @@",
            " window.localStorage", "+    .setItem(key, 'private sentinel')",
            "+logger.warn(analytics.track('private sentinel'))",
        ])
        self.assertIn("Storage (1): `service.ts:2`", report)
        self.assertIn("Logging (1): `service.ts:3`", report)
        self.assertIn("Telemetry (1): `service.ts:3`", report)
        self.assertNotIn("sentinel", report)

    def test_diff_only_reports_added_lines_and_safe_locations(self):
        patch_lines = [
            "diff --git a/x b/x", "+++ b/apps/desktop/src/service.ts",
            "@@ -5,2 +5,0 @@", "-fetch('old')", "-ipc.handle('old')",
            "@@ -20 +18,3 @@", "-old", "+const other = true;", "+fetch('private sentinel')",
            "+ipcMain.handle('private sentinel', fn)",
            "diff --git a/y b/y", "+++ b/scripts/unsafe::warning::private.py",
            "@@ -0,0 +1 @@", "+requests.post('private sentinel')",
        ]
        report = source_report(patch_lines)
        self.assertIn("apps/desktop/src/service.ts:19", report)
        self.assertIn("apps/desktop/src/service.ts:20", report)
        self.assertIn("Outbound (2)", report)
        self.assertIn("Handler (1)", report)
        self.assertNotIn("private", report)
        self.assertNotIn("::", report)
        self.assertFalse(source_report(patch_lines[:5]))

    def test_multiline_calls_use_context_without_reporting_unchanged_calls(self):
        report = source_report([
            "diff --git a/file.rs b/file.rs", "+++ b/file.rs",
            "@@ -5,2 +5,3 @@", " let response = client", "+    .get(&url)", "     .send();",
            "@@ -18,2 +19,3 @@", " fetch(old)", "+let value = true;", " other()",
            "@@ -34 +36,2 @@", " ipcMain", "+    .handle('name', fn)",
        ])
        self.assertIn("Outbound (1)", report)
        self.assertIn("file.rs:6", report)
        self.assertIn("Handler (1)", report)
        self.assertIn("file.rs:37", report)

    def test_bounded_samples_keep_total_counts(self):
        lines = ["diff --git a/x b/x", "+++ b/x", "@@ -0,0 +1,15 @@"]
        report = source_report(lines + ["+fetch(url)"] * 15)
        self.assertIn("Outbound (15)", report)
        self.assertIn("x:10", report)
        self.assertNotIn("x:11", report)

    def test_source_review_survives_diff_failure(self):
        with patch.object(subprocess, "Popen", side_effect=OSError("private sentinel")), \
                patch("builtins.print") as output:
            report_source_changes()
        output.assert_called_once_with("::warning::Source comparison unavailable. Review potential data flows manually.")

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

            # New handler and outbound call, unchanged register. Check both declaration modes.
            source = root / "apps/desktop/electron/new.ts"
            source.parent.mkdir(parents=True)
            source.write_text("ipcMain.handle('private sentinel', fn)\nfetch('https://private.invalid')\n")
            (source.parent / "schema.sql").write_text("CREATE TABLE private_data(value TEXT);\n")
            with source.open("a") as f:
                f.write("console.warn('private sentinel')\nanalytics.track('private sentinel')\n")
            (root / "notes.md").write_text("fetch('example')\n")
            git("add", "apps", "notes.md")
            git("commit", "-qm", "add source only")
            for declaration in ("unchanged", "changed [replay]"):
                summary.write_text("")
                event.write_text(json.dumps({"pull_request": {"body": f"Privacy: {declaration} - Reason"}}))
                result = subprocess.run(
                    [sys.executable, "-B", script, "--pr"],
                    env=dict(os.environ, GITHUB_EVENT_PATH=str(event), GITHUB_STEP_SUMMARY=str(summary)),
                    capture_output=True, text=True, check=True)
                report = summary.read_text()
                self.assertIn("Handler (1)", report)
                self.assertIn("Outbound (1)", report)
                self.assertIn("apps/desktop/electron/new.ts:2", report)
                self.assertIn("Storage (1)", report)
                self.assertIn("Logging (1)", report)
                self.assertIn("Telemetry (1)", report)
                self.assertIn("apps/desktop/electron/schema.sql:1", report)
                self.assertIn("::warning::", result.stdout)
                self.assertNotIn("private", report + result.stdout + result.stderr)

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
