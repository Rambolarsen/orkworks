import copy
from datetime import date
from difflib import unified_diff
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from privacy_review_dependencies import compare, dependency_report
from privacy_review import (load_register, priority_changes, quarterly_report, register_impact, report_impact,
                            review, unique_keys, validate, source_signals, source_report,
                            report_source_changes)


class DependencyReviewTest(unittest.TestCase):
    def test_node_additions_aliases_and_updated_specs(self):
        before = {"dependencies": {"existing": "1", "stable": "1", "gone": "1"}}
        after = {"dependencies": {"existing": "https://private.invalid/secret", "stable": "1",
                                  "alias": "npm:@example/sdk@2"},
                 "devDependencies": {"tool": "1"}, "optionalDependencies": {"optional": "1"},
                 "peerDependencies": {"peer": "1"}}
        report = compare("package.json", json.dumps(before), json.dumps(after))
        for name in ("existing", "@example/sdk", "tool", "optional", "peer"):
            self.assertIn(name, report)
        for name in ("stable", "gone", "secret", "private.invalid"):
            self.assertNotIn(name, report)

    def test_pnpm_multiple_documents_scopes_and_version_only_churn(self):
        before = "lockfileVersion: '9.0'\npackages:\n  old@1.0.0:\n"
        after = before.replace("old@1", "old@2") + (
            "  '@scope/pkg@1.0.0':\n    resolution: {integrity: private}\n"
            "---\nlockfileVersion: '9.0'\npackages:\n  indirect@2.0.0: {}\n"
            "snapshots:\n  ignored@1.0.0: {}\n")
        report = compare("pnpm-lock.yaml", before, after)
        self.assertIn("@scope/pkg", report)
        self.assertIn("indirect", report)
        for name in ("private", "ignored", "old"):
            self.assertNotIn(name, report)
        self.assertFalse(compare("pnpm-lock.yaml", before, before.replace("old@1", "old@2")))

    @unittest.skipUnless(sys.version_info >= (3, 11), "stdlib TOML reader")
    def test_cargo_targets_renames_features_and_lockfile(self):
        before = '[dependencies]\nclient = { version = "1", features = ["read"] }\n'
        after = before.replace("read", "write") + (
            '[target.\'cfg(windows)\'.dependencies]\nlocal = { package = "real-sdk", version = "1" }\n'
            '[build-dependencies]\nbuilder = "1"\n[workspace.dependencies]\nshared = "1"\n'
            '[dev-dependencies]\ntester = "1"\n')
        report = compare("Cargo.toml", before, after)
        for name in ("client", "real-sdk", "builder", "shared", "tester"):
            self.assertIn(name, report)
        self.assertNotIn("write", report)
        lock = 'version = 4\n[[package]]\nname = "indirect"\nversion = "1"\nsource = "private"\n'
        report = compare("Cargo.lock", None, lock)
        self.assertIn("indirect", report)
        self.assertNotIn("private", report)

    def test_invalid_or_unavailable_files_do_not_leak_or_hide_other_changes(self):
        def read(rev, path):
            if path == "broken/package.json":
                return b"private invalid"
            if path == "other/Cargo.toml":
                raise OSError("private")
            return b'{"dependencies":{"good":"1","unsafe::private":"1"}}'
        changes = [("A", "broken/package.json"), ("M", "other/Cargo.toml"),
                   ("A", "unsafe::private/package.json"), ("D", "removed/package.json")]
        report = dependency_report(changes, read)
        self.assertIn("good", report)
        self.assertIn("manual", report)
        self.assertNotIn("private", report)
        self.assertNotIn("removed", report)

    def test_new_sdk_visible_among_version_updates(self):
        versions = {f"lib-{i}": "1" for i in range(12)}
        old = json.dumps({"dependencies": versions})
        updated = dict.fromkeys(versions, "2")
        updated["new-sdk"] = "1"
        report = compare("package.json", old, json.dumps({"dependencies": updated}))
        self.assertIn("new-sdk", report)
        self.assertIn("Matches (13)", report)
        self.assertNotIn("lib-9`", report)

    def test_missing_toml_reader_still_checks_node(self):
        with patch.dict(sys.modules, {"tomllib": None}):
            report = dependency_report([("A", "Cargo.toml"), ("A", "package.json")],
                                       lambda *_: b'{"dependencies":{"new-sdk":"1"}}')
        self.assertIn("review manually", report)
        self.assertIn("new-sdk", report)

    def test_unsupported_lockfile_needs_manual_review(self):
        report = dependency_report([("A", "pnpm-lock.yaml")],
                                   lambda *_: b"lockfileVersion: '10.0'\npackages:\n  example@1: {}")
        self.assertIn("review manually", report)

    def test_each_pnpm_document_needs_its_own_supported_format(self):
        first = "---\nlockfileVersion: '9.0'\npackages: {}\n---\n"
        for second in ("packages:\n  extra@1: {}\n",
                       "lockfileVersion: '9.0'\npackages: {extra@1: {}}\n",
                       "lockfileVersion: '9.0'\npackages:\n    extra@1: {}\n"):
            with self.subTest(second=second):
                report = dependency_report([("A", "pnpm-lock.yaml")],
                                           lambda *_: (first + second).encode())
                self.assertIn("review manually", report)

    def test_no_hint_for_reformat_or_script_only(self):
        self.assertFalse(compare("package.json", '{"dependencies":{"lib":"1"}}',
                                 '{"scripts":{"dev":"tool"}, "dependencies": {"lib":"1"}}'))


class VendorReviewTest(unittest.TestCase):
    def setUp(self):
        self.activity = {"updates": {"recipient": "distribution"}}
        self.sub = {"storage": ["NO"], "access": ["SE"], "contract": "DPA-2",
                    "transfer": "TRA-2", "authorization": "AUTH-2"}
        self.row = {"recipient": "distribution", "activities": ["updates"],
                    "status": "reviewed", "role": "processor",
                    "storage": ["NO"], "access": ["SE"], "contract": "DPA-1",
                    "transfer": "TRA-1", "subprocessors": {"delivery": self.sub},
                    "reviewed": "2026-10-01", "next": "2027-01-01"}

    def check(self, day=date(2026, 12, 27)):
        from privacy_vendors import vendor_report
        with patch("privacy_vendors.REQUIRED_VENDOR_LINKS", {"hosting": ("updates",)}):
            return vendor_report({"hosting": self.row}, self.activity, day)

    def test_catalog_routes_have_required_links(self):
        from privacy_vendors import REQUIRED_VENDOR_LINKS
        catalog = Path(__file__).resolve().parents[1] / "crates/orkworksd/resources/harnesses-v2.json"
        for tool in load_register(catalog)["builtins"]:
            if tool.get("retired") or tool["id"] == "generic-shell":
                continue
            provider = "copilot-cli" if tool["id"] == "copilot" else tool["id"]
            with self.subTest(provider=provider):
                self.assertIn("native-tools", REQUIRED_VENDOR_LINKS[f"native-{provider}"])
                self.assertIn("tool-discovery", REQUIRED_VENDOR_LINKS[f"native-{provider}"])
                if (tool.get("models") or {}).get("kind") in ("command", "codex-app-server"):
                    self.assertIn("session-catalog", REQUIRED_VENDOR_LINKS[f"native-{provider}"])
                if tool.get("peon") is not None:
                    self.assertIn("provider-check", REQUIRED_VENDOR_LINKS[f"inference-{provider}"])
                    self.assertIn("peon", REQUIRED_VENDOR_LINKS[f"inference-{provider}"])

    def test_skill_scan_is_local_and_separate_from_apm_execution(self):
        activities = load_register()["activities"]
        self.assertEqual(activities["skill-scan"]["recipient"], "local")
        for name in ("apm-check", "apm-preview", "apm-install"):
            with self.subTest(activity=name):
                self.assertEqual(activities[name]["recipient"], "apm")

    def test_each_supported_vendor_link_is_required(self):
        from privacy_vendors import vendor_report
        activities = load_register()["activities"]
        vendors = load_register(Path(__file__).resolve().parents[1] / "privacy/vendor-reviews.json")
        today = date.today()
        vendor_report(vendors, activities, today)
        for scope, row in vendors.items():
            for activity in row["activities"]:
                with self.subTest(scope=scope, activity=activity):
                    changed = copy.deepcopy(vendors)
                    links = changed[scope]["activities"]
                    links.remove(activity)
                    if not links:
                        del changed[scope]
                    with self.assertRaisesRegex(ValueError, f"Missing vendor link: {scope} / {activity}"):
                        vendor_report(changed, activities, today)

    def test_processor_chain_and_deadlines(self):
        summary, due = self.check()
        self.assertEqual(due, [])
        for value in ("hosting", "updates", "delivery", "2027-01-01"):
            self.assertIn(value, summary)
        for value in ("TRA-", "DPA-", "AUTH-"):
            self.assertNotIn(value, summary)
        for day in (date(2027, 1, 1), date(2027, 1, 2)):
            self.assertEqual(self.check(day)[1], ["hosting"])
        self.row["notice_due"] = "2026-12-27"
        self.assertEqual(self.check()[1], ["hosting"])

    def test_incomplete_and_invalid_reviews_fail_without_echoing_evidence(self):
        for row, key in [(self.row, "storage"), (self.row, "contract"),
                         (self.row, "transfer"), (self.row, "subprocessors"),
                         (self.sub, "contract"), (self.sub, "authorization"),
                         (self.sub, "access"), (self.sub, "transfer")]:
            with self.subTest(key=key):
                value = row[key]
                row[key] = None
                with self.assertRaises(ValueError):
                    self.check()
                row[key] = value
        for key, value in (("activities", ["unknown"]), ("recipient", "wrong"),
                           ("role", "unresolved"), ("reviewed", "2026-12-30"),
                           ("notice_due", "bad"), ("contract", "https://private.invalid"),
                           ("access", ["private"]), ("status", "approved")):
            old = self.row.get(key)
            self.row[key] = value
            with self.subTest(key=key), self.assertRaises(ValueError) as error:
                self.check()
            self.assertNotIn("private", str(error.exception))
            if old is None:
                del self.row[key]
            else:
                self.row[key] = old

    def test_locations_require_assigned_country_codes(self):
        for record in (self.row, self.sub):
            with self.subTest(record=record), self.assertRaisesRegex(ValueError, "locations"):
                record["access"] = ["SE", "ZZ"]
                self.check()
            record["access"] = ["SE"]

    def test_pending_scope_cannot_list_an_incomplete_subprocessor(self):
        self.row["status"] = "pending"
        del self.row["reviewed"], self.row["next"]
        self.sub["authorization"] = None
        with self.assertRaisesRegex(ValueError, "authorization"):
            self.check()
        self.row["subprocessors"] = None
        self.assertIn("unknown", self.check()[0])

    def test_renewal_requires_a_new_review_date(self):
        from privacy_vendors import vendor_changes
        after = dict(self.row, next="2027-03-01")
        with self.assertRaisesRegex(ValueError, "newer"):
            vendor_changes({"hosting": self.row}, {"hosting": after})
        after["reviewed"] = "2026-12-24"
        self.assertIn("next, reviewed", vendor_changes({"hosting": self.row}, {"hosting": after}))

    def test_pending_is_visible_without_inventing_evidence(self):
        self.row = dict.fromkeys(("storage", "access", "contract", "transfer", "subprocessors"))
        self.row.update(recipient="distribution", activities=["updates"], role="unresolved", status="pending")
        summary, due = self.check()
        self.assertIn("pending", summary)
        self.assertFalse(due)
        self.row["notice_due"] = "2026-12-26"
        self.assertEqual(self.check()[1], ["hosting"])


class ReadinessDashboardTest(unittest.TestCase):
    def setUp(self):
        from privacy_dashboard import CHECKS
        self.evidence = dict.fromkeys(CHECKS)
        self.data = {"reviews": {"service": {"next": "2027-03-14"}}, "activities": {
            "updates": {"review": "service"}, "site": {"review": "service"}}}
        self.vendors = {"host": {"status": "pending", "activities": ["updates"]},
                        "backup": {"status": "blocked", "activities": ["site"]},
                        "cdn": {"status": "reviewed", "activities": ["updates"],
                                "next": "2027-03-20", "contract": "SECRET-123"}}

    def render(self):
        from privacy_dashboard import dashboard
        return dashboard(self.data, self.vendors, self.evidence, date(2027, 3, 1))

    def test_clear_dates_leave_missing_evidence_visible(self):
        page = self.render()
        for text in ("No deadlines due", "Operator identity", "Operator country",
                     "Monitored private intake", "Open", "1 pending", "1 blocked",
                     "1 reviewed", "2027-03-14", "Release decision"):
            self.assertIn(text, page)
        self.assertNotIn("SECRET-123", page)

    def test_due_reviews_and_notices_are_ordered_and_counted_separately(self):
        self.vendors["cdn"]["next"] = "2027-02-27"
        self.vendors["cdn"]["notice_due"] = "2027-02-28"
        self.data["reviews"]["service"]["next"] = "2027-03-01"
        page = self.render()
        self.assertIn("2 overdue", page)
        self.assertIn("1 due today", page)
        self.assertLess(page.index("2027-02-27"), page.index("2027-02-28"))
        self.assertIn("Vendor notice", page)
        self.assertIn("Processing review", page)
        self.assertNotIn("No deadlines due", page)

    def test_record_references_never_become_approval_or_public_output(self):
        self.evidence = dict.fromkeys(self.evidence, "RESTRICTED-42")
        page = self.render()
        self.assertNotIn("RESTRICTED", page)
        self.assertIn("Reference recorded", page)
        self.assertIn("does not authorize release", page)
        self.assertNotIn("Ready to release", page)

    def test_missing_invalid_and_extra_evidence_do_not_disappear(self):
        for bad in ({}, None, dict(self.evidence, unknown="TEST-42"),
                    dict(self.evidence, operator="<private>")):
            self.evidence = bad
            with self.assertRaises(ValueError) as error:
                self.render()
            self.assertNotIn("private", str(error.exception))


class EnvironmentSourceRegressionTest(unittest.TestCase):
    """Edit one real environment safeguard at a time in memory, without executing the source."""

    def test_allowlist_edits(self):
        desktop = "apps/desktop/electron/skillInstall.ts"
        discovery = "crates/orkworksd/src/harness/detect.rs"
        for path, anchor in [
            (desktop, "const probeKeys = new Set(["),
            (desktop, "const windowsProbeKeys = new Set(["),
            (desktop, "const installKeys = new Set(["),
            (discovery, "const COMMON: &[&str] = &["),
            (discovery, "const WINDOWS: &[&str] = &["),
            ("crates/orkworksd/src/runtime/terminal_status_launch.rs", "for key in ["),
            ("crates/orkworksd/src/opencode_session_store.rs", "for key in ["),
            ("scripts/claude-hook-diagnostics.py", "SAFE_ENV_KEYS = ("),
        ]:
            with self.subTest(path=path, anchor=anchor):
                self.check_allowlist(path, anchor)

    def check_allowlist(self, path, anchor):
        lines = (Path(__file__).resolve().parents[1] / path).read_text(encoding="utf-8").splitlines()
        matches = [i for i, line in enumerate(lines) if line.lstrip().startswith(anchor)]
        self.assertEqual(len(matches), 1, "Review missing or ambiguous allowlist")
        index = matches[0]
        edited = lines.copy()
        key = "SYNTHETIC_TEST_CREDENTIAL"
        self.assertFalse(any(key in line for line in lines), "Choose a fresh synthetic key")
        if path.endswith(".py"):
            # The diagnostics tuple shares one line with the existing keys.
            edited[index] = lines[index].replace(anchor, f'{anchor}"{key}", ', 1)
        else:
            self.assertEqual(lines[index].strip(), anchor, "Review allowlist layout")
            index += 1
            edited.insert(index, f'    "{key}",')

        names = re.findall(r"\b[A-Z][A-Z0-9_]+\b", edited[index])
        for change, before, after in [("additions", lines, edited), ("removals", edited, lines)]:
            with self.subTest(change=change):
                report = source_report(unified_diff(before, after, "a/" + path, "b/" + path,
                                                    n=80, lineterm=""))
                location = f"Environment allowlist {change} (1): `{path}:{index + 1}`"
                self.assertTrue(location in report, f"Expected {location}")
                self.assertFalse(any(name in report for name in names),
                                 "Environment name leaked into summary")

    def check_removals(self, path, guards, function=None):
        lines = (Path(__file__).resolve().parents[1] / path).read_text(encoding="utf-8").splitlines()
        start, end = 0, len(lines)
        if function:
            header = re.compile(rf"^(?:pub(?:\(\w+\))? )?(?:async )?fn {function}\b")
            definitions = [i for i, line in enumerate(lines) if header.match(line)]
            self.assertEqual(len(definitions), 1, f"Review guard scope in {path}")
            start = definitions[0]
            end = lines.index("}", start)

        # Use fixed expectations so deleting a guard cannot shrink the test inventory.
        seen = set()
        for case, guard in enumerate(guards, 1):
            with self.subTest(path=path, case=case):
                comment = "//" if function else "#"
                matches = [i for i in range(start, end)
                           if guard in lines[i].partition(comment)[0]]
                self.assertEqual(len(matches), 1, "Review missing or ambiguous guard")
                index = matches[0]
                self.assertNotIn(index, seen, "Guards must be exercised independently")
                seen.add(index)
                patch_lines = unified_diff(lines, lines[:index] + lines[index + 1:],
                                           "a/" + path, "b/" + path, n=80, lineterm="")
                report = source_report(patch_lines)
                location = f"Environment filter removals (1): `{path}:{index + 1}`"
                # Do not include source or the report in CI assertion failures.
                self.assertTrue(location in report, f"Expected {location}")
                identifiers = re.findall(r"\b[A-Z][A-Z0-9_]+\b", lines[index])
                self.assertTrue(identifiers, "Expected an environment name or prefix")
                self.assertFalse(any(name in report for name in identifiers),
                                 "Environment name leaked into summary")

    def test_terminal_exclusions(self):
        self.check_removals("crates/orkworksd/src/runtime/terminal_runtime.rs", [
            '!key.eq_ignore_ascii_case("ORKWORKS_WORKTREE_INSTRUCTION_PROTOCOL")',
            '!key.eq_ignore_ascii_case("ORKWORKS_WORKTREE_INSTRUCTION_ROOT_ID")',
            '!key.eq_ignore_ascii_case("ORKWORKS_WORKTREE_INSTRUCTION_HELPER")',
            'key != "NODE_OPTIONS"',
            'key != "VSCODE_INSPECTOR_OPTIONS"',
            '!key.starts_with("VSCODE_")',
            '!key.starts_with("ELECTRON_")',
            'key != "ORKWORKS_OPEN_PLAN_TOKEN"',
            'key != crate::http::api_auth::RENDERER_TOKEN_ENV',
            'key != "ORKWORKS_CODEX_SESSION_REPORT_DIR"',
            '!key.eq_ignore_ascii_case("ORKWORKS_CODEX_DIAGNOSTIC_PROTOCOL")',
            '!key.eq_ignore_ascii_case("ORKWORKS_CODEX_NATIVE_APPROVAL")',
            '!key.eq_ignore_ascii_case("ORKWORKS_SESSION_METADATA_API_VERSION")',
            '!key.eq_ignore_ascii_case("ORKWORKS_SESSION_STORAGE_PROTOCOL")',
            '!key.eq_ignore_ascii_case("ORKWORKS_MANAGED_WORKTREE")',
            '!key.eq_ignore_ascii_case("ORKWORKS_MANAGED_WORKTREE_ROOT")',
            'key != "ORKWORKS_PROMPT_HOOK_GENERATION"',
        ], function="should_forward_terminal_env")

    def test_codex_exclusion(self):
        self.check_removals("crates/orkworksd/src/runtime/codex_native/launch.rs", [
            '!key.eq_ignore_ascii_case(TOKEN_ENV)',
        ], function="start_with_port_hook")

    def test_provider_exclusion(self):
        self.check_removals("crates/orkworksd/src/providers.rs", [
            '!matches!(normalized.as_str(), "BASH_ENV" | "ENV")',
        ], function="set_inference_environment")

    def test_offline_guest_blocklist(self):
        self.check_removals("scripts/freehand-offline/guest.py", [
            'BLOCKED_ENV = {"OPENAI_API_KEY"',
        ])


class PrivacyReviewTest(unittest.TestCase):
    def setUp(self):
        self.data = load_register()
        self.ids = self.data["activities"]

    def test_live_register_and_declarations(self):
        validate(self.data)
        self.assertFalse(review("Privacy: unchanged - Adjust spacing", self.ids, ["README.md"]))
        self.assertFalse(review("Privacy: changed [replay, peon] - Narrow inputs", self.ids, []))

    def test_unregistered_removal_needs_a_reason_and_changed_evidence(self):
        fixture = tempfile.TemporaryDirectory()
        self.addCleanup(fixture.cleanup)
        root = Path(fixture.name).resolve()
        root_patch = patch("privacy_review.ROOT", root)
        root_patch.start()
        self.addCleanup(root_patch.stop)
        path = "tests/removal report.md"
        (root / "tests").mkdir()
        (root / path).write_text("No dictionary requests observed.")
        (root / "empty.txt").touch()
        line = f"Privacy: removed-unregistered - Stop dictionary downloads | Evidence: {path}"
        with patch("privacy_review.publish_report") as report:
            self.assertFalse(review(line, self.ids, [path]))
            report.assert_called_once()
            self.assertIn("removal", report.call_args.args[0])
        for body, paths in [
            (line, []), (line, [path, "privacy/processing-register.json"]),
            (line.split(" |")[0], [path]), (line.replace("Stop dictionary downloads", ""), [path]),
            (line + "\nPrivacy: unchanged - no", [path]),
            (line.replace(path, "empty.txt"), ["empty.txt"]),
            (line.replace(path, "missing.txt"), ["missing.txt"]),
            (line.replace(path, "../outside"), ["../outside"]),
            (line.replace(path, ""), [path]),
        ]:
            with self.subTest(body=body, paths=paths), self.assertRaises(ValueError):
                review(body, self.ids, paths)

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

    def test_summary_write_failure_remains_advisory(self):
        with tempfile.TemporaryDirectory() as directory, \
                patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": directory}), \
                patch("builtins.print") as output:
            report_impact(self.data, {"replay"}, [])
        self.assertIn("Declared without a register edit", output.call_args_list[0].args[0])
        self.assertEqual(output.call_args.args[0], "::warning::Could not write privacy job summary.")

    def test_priority_change_requires_one_visible_current_decision(self):
        sha = "a" * 40
        valid = f"Privacy decision: approved {sha} | Evidence: PRIV-42"
        after = copy.deepcopy(self.data)
        after["recipients"][self.ids["replay"]["recipient"]]["region"] = "different"
        with patch.object(subprocess, "check_output", return_value=json.dumps(self.data).encode()), \
                patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}), patch("builtins.print") as out:
            def check(line, head=sha):
                body = "Privacy: changed [replay] - Changed region\n" + line
                review(body, self.ids, ["privacy/processing-register.json"], register=after, head=head)

            check(valid)
            check("```html\n<pre>\n```\n" + valid)
            for invalid in ("", valid + "\n" + valid, valid.replace("approved", "pending"),
                            valid.replace("PRIV-42", ""), valid.replace("PRIV-42", "TBD"),
                            valid.replace("PRIV-42", "https://private.invalid"),
                            valid.replace(sha, sha[:8]), f"<!-- {valid} -->", "    " + valid,
                            f"```text\n{valid}\n```", f"~~~\n{valid}\n~~~",
                            f"<PRE class=example>\n{valid}\n</PRE>"):
                with self.subTest(line=invalid), self.assertRaisesRegex(ValueError, "Privacy decision"):
                    check(invalid)
            for other in ("b" * 40, None, "bad"):
                with self.subTest(head=other), self.assertRaises(ValueError):
                    check(valid, other)
            self.assertNotIn("PRIV-42", str(out.call_args_list))

    def test_unknown_base_needs_decision_only_when_register_changes(self):
        sha = "a" * 40
        body = "Privacy: unchanged - administrative edit"
        with patch.object(subprocess, "check_output", side_effect=subprocess.CalledProcessError(1, "git")), \
                patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}), patch("builtins.print"):
            review(body, self.ids, ["scripts/example.py"], register=self.data, head=sha)
            with self.assertRaises(ValueError):
                review(body, self.ids, ["privacy/processing-register.json"], register=self.data, head=sha)
            review(body + f"\nPrivacy decision: approved {sha} | Evidence: PRIV-42",
                   self.ids, ["privacy/processing-register.json"], register=self.data, head=sha)

    def test_priority_review_tracks_both_sides_of_shared_records(self):
        before = copy.deepcopy(self.data)
        before["activities"] = {key: self.ids["replay"].copy()
                                for key in ("moved", "stayed", "unrelated")}
        for section, link, fields in (("recipients", "recipient", ("destination", "region")),
                                      ("policies", "retention", ("duration", "removal"))):
            shared = before["activities"]["stayed"][link]
            before[section]["other"] = before[section][shared].copy()
            before["activities"]["unrelated"][link] = "other"
            for field in fields:
                after = copy.deepcopy(before)
                after[section][shared][field] = "private sentinel"
                after["activities"]["moved"][link] = "other"
                with self.subTest(field=field):
                    reasons = priority_changes(before, after)
                    self.assertEqual(reasons[f"{section}.{field}"], {shared})
                    self.assertEqual(reasons[f"activities.{link}"], {"moved"})
                    self.assertEqual(reasons["Affected activities"], {"moved", "stayed"})
                    self.assertNotIn("sentinel", str(reasons))

    def test_priority_review_includes_new_and_retired_ids(self):
        after = copy.deepcopy(self.data)
        after["activities"]["new"] = after["activities"].pop("replay")
        after["recipients"]["unused"] = {"destination": "private", "region": "private"}
        changes = priority_changes(self.data, after)
        self.assertEqual(changes["Added recipients"], {"unused"})
        self.assertEqual(changes["Affected activities"], {"new", "replay"})
        self.assertEqual(changes["Added activities"], {"new"})
        self.assertEqual(changes["Removed activities"], {"replay"})

    def test_deadline_extension_needs_reassessment_and_decision(self):
        group = self.ids["replay"]["review"]
        self.data["reviews"][group].update(reviewed="2000-01-01", next="2000-04-01")
        after = copy.deepcopy(self.data)
        row = after["reviews"][group]
        row["next"] = "2000-07-01"
        sha = "a" * 40
        body = "Privacy: unchanged - Reviewed the existing processing."
        approved = body + f"\nPrivacy decision: approved {sha} | Evidence: PRIV-42"
        with patch.object(subprocess, "check_output", return_value=json.dumps(self.data).encode()), \
                patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}), patch("builtins.print"):
            def check(text):
                review(text, self.ids, ["privacy/processing-register.json"], register=after, head=sha)

            with self.assertRaisesRegex(ValueError, "reviewed"):
                check(approved)
            row["reviewed"] = "2000-03-31"
            with self.assertRaisesRegex(ValueError, "Privacy decision"):
                check(body)
            check(approved)
            self.assertIn("replay", priority_changes(self.data, after)["Affected activities"])
            row.update(reviewed="9999-01-01", next="9999-04-01")
            with self.assertRaisesRegex(ValueError, "Future review"):
                check(approved)

    def test_review_group_replacements_require_decisions(self):
        after = copy.deepcopy(self.data)
        old = self.ids["replay"]["review"]
        after["reviews"]["replacement"] = after["reviews"].pop(old)
        for activity in after["activities"].values():
            if activity["review"] == old:
                activity["review"] = "replacement"
        changes = priority_changes(self.data, after)
        self.assertIn("replay", changes["activities.review"])
        self.assertEqual(changes["Added reviews"], {"replacement"})
        self.assertEqual(changes["Removed reviews"], {old})

    def test_administrative_changes_do_not_trigger_priority_review(self):
        after = copy.deepcopy(self.data)
        for row in after["reviews"].values():
            row.update(owner="updated", reviewed="2026-12-01", next="2027-03-01")
        after["activities"]["replay"]["evidence"] = "different.md"
        self.assertFalse(priority_changes(self.data, after))

    def test_priority_summary_visible_for_fully_declared_change(self):
        after = copy.deepcopy(self.data)
        shared = self.ids["replay"]["recipient"]
        after["recipients"][shared]["region"] = "private sentinel"
        with patch.object(subprocess, "check_output", return_value=json.dumps(self.data).encode()), \
                patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}), patch("builtins.print") as out:
            report_impact(after, set(self.ids), ["privacy/processing-register.json"])
        output = str(out.call_args_list)
        self.assertIn("Priority privacy review", output)
        self.assertIn("recipients.region", output)
        self.assertIn("replay", output)
        self.assertNotIn("sentinel", output)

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

    def test_environment_replacement_reports_both_sides(self):
        report = source_report([
            "diff --git a/run.ts b/run.ts", "+++ b/run.ts",
            "@@ -2,3 +2,3 @@", " spawn(tool, args, {", "-  env: limited,",
            "+  env: { ...process.env, KEY: 'private sentinel' },", " });",
        ])
        self.assertIn("Subprocess environment (1): `run.ts:3`", report)
        self.assertIn("Removed environment controls (1): `run.ts:3`", report)
        self.assertNotIn("sentinel", report)
        self.assertNotIn("process.env", report)

    def test_exact_environment_filter_edits(self):
        for path, rule in (
            ("runtime.rs", '&& key != "PRIVATE_TOKEN"'),
            ("runtime.rs", '&& "PRIVATE_TOKEN" != key'),
            ("runtime.rs", '&& crate::http::api_auth::PRIVATE_TOKEN_ENV != key'),
            ("main.ts", 'if (excludedEnvKeys.includes(key)) continue;'),
            ("runtime.rs", '&& !DENIED_ENV_KEYS.contains(&key)'),
            ("main.ts", 'if (excludedEnvKeys.has(key)) continue;'),
            ("probe.py", 'if key not in BLOCKED_ENV:'),
            ("probe.py", 'if BLOCKED_ENV & os.environ.keys():'),
            ("runtime.rs", '&& !key.eq_ignore_ascii_case("Private_Token")'),
            ("runtime.rs", '&& key != crate::http::api_auth::PRIVATE_TOKEN_ENV'),
            ("launch.rs", '.filter(|(key, _)| !key.eq_ignore_ascii_case(PRIVATE_TOKEN_ENV))'),
            ("provider.rs", '&& !matches!(normalized.as_str(), "PRIVATE_TOKEN" | "ENV")'),
            ("main.ts", "if (envKey !== 'PRIVATE_TOKEN') {"),
            ("main.ts", "if (key.toUpperCase() === 'PRIVATE_TOKEN') continue;"),
            ("main.ts", "if (key === 'PRIVATE_TOKEN' || key === 'OTHER_TOKEN') return;"),
            ("probe.py", "if key != 'PRIVATE_TOKEN':"),
            ("probe.py", "if name not in {'PRIVATE_TOKEN', 'OTHER_TOKEN'}:"),
        ):
            with self.subTest(rule=rule):
                report = source_report([
                    f"--- a/{path}", f"+++ b/{path}", "@@ -6,2 +20,2 @@",
                    " unchanged", "-" + rule,
                    "+" + rule.replace("PRIVATE", "OTHER").replace("Private", "Other")
                              .replace("excludedEnvKeys", "deniedEnvKeys")
                              .replace("BLOCKED_ENV", "DENIED_ENV").replace("DENIED_ENV_KEYS", "BLOCKED_ENV_KEYS"),
                ])
                self.assertIn(f"Environment filter removals (1): `{path}:7`", report)
                self.assertIn(f"Environment filter additions (1): `{path}:21`", report)
                self.assertNotIn("private", report.lower())

    def test_blocked_environment_entries_are_filters(self):
        for path, opening, closing in [
            ("guest.py", 'BLOCKED_ENV = {"OTHER_TOKEN",', "}"),
            ("tool.ts", 'const excludedEnvKeys = new Set([', "]);"),
            ("tool.rs", 'const DENIED_ENV_KEYS: &[&str] = &[', "];"),
        ]:
            with self.subTest(path=path):
                report = source_report([f"--- a/{path}", f"+++ b/{path}", "@@ -2,3 +2,2 @@",
                                        " " + opening, '-  "PRIVATE_TOKEN",', " " + closing])
                self.assertIn(f"Environment filter removals (1): `{path}:3`", report)
                self.assertNotIn("allowlist", report.lower())
                self.assertNotIn("PRIVATE_TOKEN", report)

    def test_exact_filters_ignore_unrelated_comparisons_and_reads(self):
        for line in ('if (key === "Enter")', 'key != "ArrowDown"', 'name == "source_file"',
                     'status != "PRIVATE_TOKEN"', 'value = env["PRIVATE_TOKEN"]',
                     '// key != "PRIVATE_TOKEN"', '# key != "PRIVATE_TOKEN"',
                     'if key == "x":', 'if key != options.allowed:'):
            with self.subTest(line=line):
                self.assertFalse(source_report(["+++ b/tool.ts", "@@ -2,2 +2,2 @@",
                                                ' key !== "UNCHANGED_TOKEN"', "-" + line, "+" + line]))

    def test_environment_filters_on_both_sides_of_diff(self):
        for path, rule in (
            ("skillInstall.ts", "if (installKeys.has(key) || /^PRIVATE_PAT_[A-Z0-9_]+$/.test(key)) {"),
            ("tool.ts", "if (/^PRIVATE/.test(key)) {"),
            ("tool.js", "if (/PRIVATE$/.test(envKey)) {"),
            ("test.py", "if re.match(r'^PRIVATE', key):"),
            ("main.ts", 'Object.entries(process.env).filter(([key]) => !key.startsWith("PRIVATE_"))'),
            ("tool.js", "key.toUpperCase().startsWith('PRIVATE_')"),
            ("probe.rs", '.starts_with("PRIVATE_")'),
            ("provider.rs", 'if !normalized.starts_with("PRIVATE_")'),
            ("runtime.rs", '&& !key.starts_with("PRIVATE_") && !key.starts_with("OTHER_")'),
            ("test.py", "any(key.startswith('PRIVATE_') for key in os.environ)"),
            ("test.py", "fnmatch.fnmatchcase(name, 'PRIVATE_*')"),
            ("test.py", "re.fullmatch(r'PRIVATE_.*', key)"),
            ("test.py", "key.endswith('_PRIVATE')"),
        ):
            with self.subTest(rule=rule):
                report = source_report([
                    f"--- a/{path}", f"+++ b/{path}", "@@ -8,2 +21,2 @@",
                    " unchanged", "-" + rule, "+" + rule.replace("PRIVATE", "WIDER"),
                ])
                self.assertIn(f"Environment filter removals (1): `{path}:9`", report)
                self.assertIn(f"Environment filter additions (1): `{path}:22`", report)
                self.assertNotIn("PRIVATE", report)
                self.assertNotIn("WIDER", report)

    def test_environment_filter_additions_and_removals_stand_alone(self):
        for sign, label, line in (
            ("+", "additions", "if (/^.*$/.test(key)) {"),
            ("+", "additions", "if (/^GITHUB.*/i.test(key)) {"),
            ("+", "additions", "fnmatch(key, 'GITHUB*')"),
            ("+", "additions", "fnmatch(key, '*TOKEN')"),
            ("+", "additions", "if (key.startsWith(`TOKEN_`)) {"),
            ("+", "additions", "if (key.startsWith('')) {"),
            ("-", "removals", "if (!key.startsWith('PRIVATE_')) {"),
        ):
            report = source_report(["--- a/private file.ts", "+++ b/private file.ts",
                                    "@@ -1 +1 @@", sign + line])
            self.assertIn(f"Environment filter {label} (1): `path-withheld:1`", report)
            self.assertNotIn("private", report.lower())

    def test_environment_filters_ignore_unrelated_code_and_context(self):
        for line in ('// key.startsWith("PRIVATE_")', '# key.startswith("PRIVATE_")',
                     'path.starts_with("refs/heads/")', 'name.startsWith("file-")',
                     'name.starts_with("test")', "fnmatch(name, '*.py')",
                     r'if (/^F([1-9]|1\d|2[0-4])$/.test(key)) return true;',
                     'if (/^PRIVATE_/.test(filename)) return;', 'if (/^ENTER$/.test(key)) return;', "fnmatch(path, '*.py')",
                     'const setting = process.env.PRIVATE_KEY;'):
            with self.subTest(line=line):
                self.assertFalse(source_report([
                    "+++ b/run.ts", "@@ -1,2 +1,2 @@", " key.startsWith('PRIVATE_')",
                    "-" + line, "+" + line,
                ]))

    def test_allowlist_edits_in_existing_collections(self):
        for path, opening, closing in (
            ("skillInstall.ts", "const probeKeys = new Set([", "]);"),
            ("skillInstall.ts", "const windowsProbeKeys = new Set([", "]);"),
            ("skillInstall.ts", "const installKeys = new Set([", "]);"),
            ("helper.js", "const allowedEnvKeys = [", "];"),
            ("crates/orkworksd/src/harness/detect.rs", "const COMMON: &[&str] = &[", "];"),
            ("crates/orkworksd/src/harness/detect.rs", "const WINDOWS: &[&str] = &[", "];"),
            ("probe.rs", "for key in [", "] {"),
            ("probe.rs", "const ENV_ALLOWLIST: &[&str] = &[", "];"),
            ("probe.py", "SAFE_ENV_KEYS = (", ")"),
            ("probe.py", "ENV_PREFIXES = (", ")"),
            ("probe.ts", "const allowedEnvPatterns = [", "];"),
            ("probe.py", "ALLOWED_ENV = {", "}"),
        ):
            with self.subTest(path=path, opening=opening):
                report = source_report([
                    f"--- a/{path}", f"+++ b/{path}", "@@ -7,4 +12,5 @@", " " + opening,
                    '     "PATH",', '-    "HOME",', '+    "PRIVATE_API_TOKEN",',
                    '+    "TMPDIR", "LANG",', " " + closing,
                ])
                self.assertIn(f"Environment allowlist additions (2): `{path}:14`, `{path}:15`", report)
                self.assertIn(f"Environment allowlist removals (1): `{path}:9`", report)
                self.assertNotIn("PRIVATE_API_TOKEN", report)
                self.assertNotIn("HOME", report)

    def test_single_line_environment_admission(self):
        for path, line in (
            ("tool.ts", "const probeKeys = new Set(['PRIVATE_KEY']);"),
            ("tool.js", "childEnv.PRIVATE_KEY = input.PRIVATE_KEY;"),
            ("tool.py", "env['PRIVATE_KEY'] = source['PRIVATE_KEY']"),
            ("tool.rs", 'probe.env("PRIVATE_KEY", value);'),
            ("tool.rs", 'for key in ["HOME", "PRIVATE_KEY"] {'),
            ("tool.py", "SAFE_ENV_KEYS = ('HOME', 'PRIVATE_KEY')"),
        ):
            with self.subTest(line=line):
                report = source_report([f"+++ b/{path}", "@@ -1 +1 @@", "+" + line])
                self.assertIn("Environment allowlist additions (1)", report)
                self.assertNotIn("PRIVATE_KEY", report)

    def test_allowlist_state_is_separate_for_each_side_and_hunk(self):
        report = source_report([
            "--- a/unsafe name.ts", "+++ b/unsafe name.ts", "@@ -2,3 +2,3 @@",
            "-const installKeys = new Set([", "+const other = new Set([",
            '-  "PRIVATE_KEY",', '+  "UNRELATED",', " ]);",
        ])
        self.assertIn("Environment allowlist removals (1): `path-withheld:3`", report)
        self.assertNotIn("Environment allowlist additions (", report)
        self.assertNotIn("unsafe", report)
        self.assertNotIn("PRIVATE_KEY", report)
        for boundary in ([" ]);"], ["@@ -101 +102 @@"],
                         ["diff --git a/b b/b", "+++ b/b.ts", "@@ -1 +1 @@"]):
            self.assertFalse(source_report([
                "+++ b/tool.ts", "@@ -1 +1 @@", " const installKeys = new Set([",
                *boundary, '+ "SECRET_TOKEN",',
            ]))

    def test_allowlist_ignores_unrelated_names_reads_and_comments(self):
        for path, opening, addition in (
            ("tool.ts", "const ALLOWED_MANIFEST_KEYS = new Set([", '"TOKEN",'),
            ("tool.ts", "const probeKeys = new Set([", '// "SECRET_TOKEN",'),
            ("tool.py", "SAFE_ENV_KEYS = (", "# 'PRIVATE_KEY',"),
            ("tool.rs", "for key in [", '"databaseEpoch",'),
            ("tool.js", "const config = {};", "const value = process.env.API_TOKEN;"),
            ("tool.py", "config = {}", "value = env['SECRET_TOKEN']"),
        ):
            with self.subTest(addition=addition):
                self.assertFalse(source_report([f"+++ b/{path}", "@@ -1 +1,2 @@",
                                                " " + opening, "+" + addition]))

    def test_removed_environment_controls_use_base_coordinates(self):
        for path, removed in [
            ("probe.rs", "command.env_clear();"),
            ("probe.rs", '.env_remove("private")'),
            ("run.ts", "env: restricted,"),
            ("run.js", "const options = { cwd, env, timeout };"),
            ("run.mjs", "  env,"),
            ("run.ts", "delete childEnv.PRIVATE;"),
            ("run.py", "    env=limited,"),
            ("run.py", '    **{"env": limited},'),
            ("run.py", "options = {'env': clean}"),
            ("run.py", "env.pop('private', None)"),
            ("run.py", "del os.environ['private']"),
        ]:
            with self.subTest(removed=removed):
                report = source_report([
                    f"--- a/{path}", f"+++ b/{path}", "@@ -40,4 +80,3 @@",
                    " unchanged", "-unrelated", "+replacement", "-" + removed, " unchanged",
                ])
                self.assertIn(f"Removed environment controls (1): `{path}:42`", report)
                self.assertIn("base", report)
                self.assertNotIn("private", report.lower())

    def test_removed_environment_controls_withhold_paths_and_bound_samples(self):
        report = source_report([
            "diff --git a/a b/a", "--- a/private::warning::x.rs", "+++ /dev/null",
            "@@ -1,12 +0,0 @@", *['-cmd.env_remove("private");'] * 12,
            "diff --git a/b b/b", "--- a/b.py", "+++ b/b.py", "@@ -1 +1 @@",
            "-old", "+requests.post(url)",
        ])
        self.assertIn("Removed environment controls (12)", report)
        self.assertEqual(report.count("path-withheld:"), 10)
        self.assertNotIn("private", report)
        self.assertIn("Outbound (1): `b.py:1`", report)

    def test_ignore_unrelated_deletions_and_unchanged_controls(self):
        for path, removed in [
            ("probe.rs", "// cmd.env_clear();"), ("probe.rs", "command.env(key, value);"),
            ("x.py", "# env=restricted,"), ("x.py", "events.pop(0)"),
            ("x.py", "value = env.get('KEY')"), ("x.ts", "env: NodeJS.ProcessEnv,"),
            ("x.ts", "const env = process.env;"), ("x.ts", "delete cache[key];"),
        ]:
            with self.subTest(removed=removed):
                self.assertFalse(source_report([
                    f"--- a/{path}", f"+++ b/{path}", "@@ -1,2 +1 @@",
                    " cmd.env_clear();", "-" + removed,
                ]))

    def test_helper_assignment_before_unchanged_launch(self):
        for path, assignment, launch in [
            ("run.ts", "const childEnv = process.env;", "spawn(tool, [], { env: childEnv })"),
            ("run.py", "child_env = os.environ.copy()", "subprocess.run(args, env=child_env)"),
            ("run.py", "child_env = dict(os.environ)", "subprocess.run(args, env=child_env)"),
        ]:
            with self.subTest(assignment=assignment):
                report = source_report([
                    f"diff --git a/{path} b/{path}", f"+++ b/{path}",
                    "@@ -2 +2,2 @@", "+" + assignment, " " + launch,
                ])
                self.assertIn(f"Subprocess environment (1): `{path}:2`", report)

    def test_environment_alias_copy_in_unchanged_context(self):
        for declaration, use in (
            ("const env = process.env;", "return {id, helper, env:{...env}};"),
            ("let parent = process.env", "const options = {env: parent};"),
            ("const parent: NodeJS.ProcessEnv = process.env;", "const options = { ...parent };"),
            ("const host = process.env // from node", "spawn(tool, [], {env: host});"),
            ("const { env: inherited } = process;", "return Object.assign({}, inherited);"),
            ("const {env} = process;", "return {env};"),
            ("const $base = process.env;", "return { ...$base, ...$base };"),
        ):
            with self.subTest(use=use):
                report = source_report([
                    "+++ b/render.ts", "@@ -1,3 +1,4 @@", " " + declaration,
                    " const key = 'private sentinel';", "+" + use, " start(options);",
                ])
                self.assertIn("Subprocess environment (1): `render.ts:3`", report)
                self.assertNotIn("sentinel", report)

    def test_multiline_shorthand_in_existing_launch(self):
        for addition in ("+  env,", "+  env"):
            report = source_report([
                "+++ b/render.js", "@@ -1,3 +1,4 @@", " const {env} = process;",
                " spawn(tool, args, {", addition, " });",
            ])
            self.assertIn("Subprocess environment (1): `render.js:3`", report)

    def test_hidden_path_still_checks_environment_aliases(self):
        report = source_report([
            '+++ b/private file.ts', '@@ -1 +1,2 @@',
            ' const parent = process.env;', '+return {...parent};',
        ])
        self.assertIn("Subprocess environment (1): `path-withheld:2`", report)
        self.assertNotIn("private", report)

    def test_environment_alias_boundaries(self):
        prefix = ["+++ b/render.js", "@@ -1 +1,2 @@", " const env = process.env;"]
        for addition in ("+return {...env.HOME};", "+return {env:env['PATH']};",
                         "+return {...envFiltered};", "+// return {...env};",
                         "+return {...env?.PATH};", "+return {env: allowed};"):
            with self.subTest(addition=addition):
                self.assertFalse(source_report(prefix + [addition]))
        for context in (["@@ -90 +91 @@"], ["diff --git a/b.js b/b.js", "+++ b/b.js", "@@ -1 +1 @@"],
                        [" const env = limited;"]):
            self.assertFalse(source_report(prefix + context + ["+return {...env};"]))
        for declaration in ("-const env = process.env;", " // const env = process.env;",
                            " const env = process.env.HOME;", " const env = process.env['HOME'];"):
            self.assertFalse(source_report(prefix[:2] + [declaration, "+return {...env};"]))

    def test_python_environment_copies_from_context(self):
        for binding, use in (
            ("parent = os.environ", "child = parent.copy()"),
            ("from os import environ as parent", "child = dict(parent, EXTRA='private')"),
            ("from os import environ", "child = {**environ, 'KEY': 'private'}"),
            ("import os as system", "child = system.environ.copy()"),
            ("parent = os.environ.copy()", "    env=parent,"),
            ("parent = dict(os.environ)", "    env=parent,"),
            ("parent = {**os.environ}", "    env=parent,"),
            ("parent = {**os.environ, 'EXTRA': '1'}", "options = dict(env=parent)"),
            ("parent = dict(os.environ, EXTRA='1')", "options = dict(env=parent)"),
            ("parent = os.environ", "options = {'env': parent}"),
            ("parent = os.environ", "subprocess.run(args, env=parent)"),
        ):
            with self.subTest(use=use):
                report = source_report([
                    "+++ b/run.py", "@@ -1,2 +1,3 @@", " " + binding,
                    " # unchanged", "+" + use,
                ])
                self.assertIn("Subprocess environment (1): `run.py:3`", report)
                self.assertNotIn("private", report)

    def test_python_keyword_arguments_do_not_rebind_environment_aliases(self):
        for argument in ("env=limited,", "env=limited", "env=limited,  # selected keys"):
            with self.subTest(argument=argument):
                report = source_report([
                    "+++ b/run.py", "@@ -1,4 +1,5 @@", " env = os.environ.copy()",
                    " run(", "     " + argument, " )", "+options = dict(env=env)",
                ])
                self.assertIn("Subprocess environment (1): `run.py:5`", report)

    def test_python_environment_alias_boundaries(self):
        prefix = ["+++ b/run.py", "@@ -1 +1,2 @@", " parent = os.environ"]
        for use in ("parent.get('HOME')", "env=parent['PATH']", "child = dict(parent.get('KEY'))",
                    "other = parent_config.copy()", "# child = parent.copy()", "child = {**limited}",
                    "child = other.parent.copy()", "child = other.parent", "child = parent['HOME'].copy()"):
            with self.subTest(use=use):
                self.assertFalse(source_report(prefix + ["+" + use]))
        for context in ([" parent = limited"], ["@@ -99 +100 @@"],
                        ["diff --git a/x.py b/x.py", "+++ b/x.py", "@@ -1 +1 @@"]):
            self.assertFalse(source_report(prefix + context + ["+env=parent,"]))
        for declaration in ("-parent = os.environ", " parent = os.environ['KEY']",
                            " # parent = os.environ", " parent = os.environ.get('HOME')"):
            self.assertFalse(source_report(prefix[:2] + [declaration, "+child = parent.copy()"]))

    def test_python_environment_alias_with_hidden_path(self):
        report = source_report(["+++ b/private file.py", "@@ -1 +1,2 @@",
                                " parent = os.environ", "+child = dict(parent)"])
        self.assertIn("Subprocess environment (1): `path-withheld:2`", report)
        self.assertNotIn("private", report)

    def test_subprocess_environment_review(self):
        for line in (
            "spawn(tool, args)", "child_process.spawnSync(tool)", "childProcess.exec(command)",
            "execFile(tool, args, { env: restricted })", "execFileSync(tool)", "execSync(cmd)",
            "cp.spawn(bin, args)", "require('node:child_process').spawn(tool)",
            "fork(modulePath)", "utilityProcess.fork(file)", "pty.spawn(bin, args, options)",
            "std::process::Command::new(tool)", "tokio::process::Command::new(tool)",
            "CommandBuilder::new(shell)", "cmd.spawn()?", "pty.spawn_command(cmd)",
            "subprocess.run(args)", "subprocess.Popen(args)", "subprocess.check_output(args)",
            "os.execvp(file, args)", "os.spawnve(mode, path, argv, env)",
            "env = os.environ.copy()", "env = {**os.environ, 'MODE': 'test'}",
            "os.system(command)", "asyncio.create_subprocess_exec(tool)",
            "env: { ...process.env, EXTRA: value },", "env: process.env,",
            "Object.assign({}, process.env, extras)",
            ".envs(std::env::vars_os())", "env=dict(os.environ, LC_ALL='C')",
        ):
            with self.subTest(line=line):
                self.assertEqual(source_signals(line), ["Subprocess environment"])
        self.assertEqual(source_signals("  .run(args)", "subprocess"), ["Subprocess environment"])
        for line in ("tokio::spawn(async move {})", "std::thread::spawn(work)",
                     "scope.spawn(move || {})", "pattern.exec(text)", "tasks.run(task)",
                     "// spawn(tool)", "# subprocess.run(argv)", "env: process.env.HOME",
                     "const value = process.env.PATH", "key = os.environ['KEY']",
                     "env: allowed", "cmd.env_clear()", "env=os.environ.get('HOME')"):
            with self.subTest(line=line):
                self.assertFalse(source_signals(line))

    def test_electron_messages_and_dynamic_navigation(self):
        for line in ("ipcRenderer.invoke(channel, payload)", "ipcRenderer.send(channel, id)",
                     "ipcRenderer.sendSync(channel)", "ipcRenderer.postMessage(channel, data)",
                     "mainWindow?.webContents.send(channel, data)", "webContents?.sendToFrame(id, channel)",
                     "window.webContents.postMessage(channel, data)"):
            with self.subTest(line=line):
                self.assertEqual(source_signals(line), ["IPC message"])
        for line in ("shell.openExternal(url)", "options.openExternal(target)",
                     "mainWindow.loadURL(target)", "webContents?.loadURL(url)"):
            with self.subTest(line=line):
                self.assertEqual(source_signals(line), ["Outbound"])
        for line in ("queue.send(value)", "window.postMessage(payload)", "client.invoke(task)",
                     "mainWindow.loadFile(path)", "// ipcRenderer.send(channel)"):
            with self.subTest(line=line):
                self.assertFalse(source_signals(line))
        self.assertEqual(source_signals("  .invoke(channel)", "return ipcRenderer"), ["IPC message"])
        self.assertEqual(source_signals("  ?.send(channel, data)", "win.webContents"), ["IPC message"])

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

    def test_binary_source_preserves_other_findings(self):
        lines = ["diff --git a/x b/x", "+++ b/x", "@@ -0,0 +1 @@"]
        mixed = source_report(lines + ["+fetch(url)", "diff --git a/y b/y",
                                       "Binary files a/private and b/private differ"])
        self.assertIn("Outbound (1)", mixed)
        self.assertIn("Binary source", mixed)
        self.assertNotIn("private", mixed)

    def test_source_review_survives_diff_failure(self):
        with patch.object(subprocess, "Popen", side_effect=OSError("private sentinel")), \
                patch("builtins.print") as output:
            self.assertTrue(report_source_changes())
        output.assert_called_once_with("::warning::Source comparison unavailable. Review potential data flows manually.")

    def test_unchanged_assessment_matches_head_and_is_visible(self):
        sha = "a" * 40
        body = "Privacy: unchanged - Test fixtures only\n"
        line = f"Privacy assessment: {sha} - Only synthetic data reaches the mock."
        self.assertFalse(review(body, self.ids, []))
        self.assertFalse(review(body + line, self.ids, [], head=sha, findings=True))
        for invalid in ("", line + "\n" + line, line.replace(sha, "b" * 40),
                        line.replace(sha, sha[:7]), line.split(" - ")[0] + " - ",
                        f"<!-- {line} -->", "    " + line, f"~~~\n{line}\n~~~"):
            with self.subTest(invalid=invalid), self.assertRaisesRegex(ValueError, "Privacy assessment"):
                review(body + invalid, self.ids, [], head=sha, findings=True)
        with self.assertRaisesRegex(ValueError, "Privacy assessment"):
            review(body + line, self.ids, [], findings=True)

    def write_vendor_fixture(self, root):
        from privacy_dashboard import CHECKS
        from privacy_vendors import REQUIRED_VENDOR_LINKS
        shutil.copy(Path(__file__).with_name("privacy_dashboard.py"), root / "scripts")
        shutil.copy(Path(__file__).with_name("privacy_vendors.py"), root / "scripts")
        (root / "privacy").mkdir()
        (root / "privacy/release-readiness.json").write_text(json.dumps(dict.fromkeys(CHECKS)))
        vendors = {}
        for scope, links in REQUIRED_VENDOR_LINKS.items():
            vendors[scope] = dict(recipient=self.ids[links[0]]["recipient"], activities=links,
                                  role="unresolved", status="pending", contract=None, transfer=None,
                                  access=None, storage=None, subprocessors=None)
        (root / "privacy/vendor-reviews.json").write_text(json.dumps(vendors))

    def test_pr_compares_first_parent_without_leaking_free_text(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            script = root / "scripts/privacy_review.py"
            script.parent.mkdir()
            shutil.copyfile(Path(__file__).with_name(script.name), script)
            shutil.copy(Path(__file__).with_name("privacy_review_dependencies.py"), script.parent)
            self.write_vendor_fixture(root)
            register = root / "privacy/processing-register.json"
            (root / "source.md").touch()
            for row in self.ids.values():
                row["evidence"] = "source.md"

            def git(*args):
                subprocess.run(["git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                                *args], cwd=root, capture_output=True, check=True)

            git("init", "-q")
            for value in ("base", "private sentinel"):
                if value != "base":
                    (root / "client.py").write_text("requests.post(url)\n")
                self.ids["replay"]["fields"] = value
                policy = self.ids["replay"]["retention"]
                self.data["policies"][policy]["removal"] = value
                register.write_text(json.dumps(self.data))
                git("add", ".")
                git("commit", "-qm", "fixture")
            summary = root / "summary"
            event = root / "event"
            sha = "a" * 40
            assessment = f"\nPrivacy assessment: {sha} - Only private sentinel fixtures changed."
            pr = {"body": "Privacy: unchanged - private sentinel", "head": {"sha": sha}}
            command = [sys.executable, "-B", script, "--pr"]
            env = dict(os.environ, GITHUB_EVENT_PATH=str(event), GITHUB_STEP_SUMMARY=str(summary))
            event.write_text(json.dumps({"pull_request": {"body": None}}))
            missing = subprocess.run(command, env=env, capture_output=True, text=True)
            self.assertEqual(missing.returncode, 1)
            self.assertIn("exactly one", missing.stderr)
            summary.write_text("")
            event.write_text(json.dumps({"pull_request": pr}))
            blocked = subprocess.run(command, env=env, capture_output=True, text=True)
            self.assertEqual(blocked.returncode, 1)
            self.assertIn("Privacy decision", blocked.stderr)
            self.assertIn("Outbound (1)", summary.read_text())
            self.assertIn("policies.removal", summary.read_text())
            summary.write_text("")
            pr["body"] += f"\nPrivacy decision: approved {sha} | Evidence: PRIV-42"
            event.write_text(json.dumps({"pull_request": pr}))
            blocked = subprocess.run(command, env=env, capture_output=True, text=True)
            self.assertEqual(blocked.returncode, 1)
            self.assertIn("Privacy assessment", blocked.stderr)
            pr["body"] += assessment
            event.write_text(json.dumps({"pull_request": pr}))
            result = subprocess.run(command, env=env, capture_output=True, text=True, check=True)
            self.assertNotIn("PRIV-42", summary.read_text() + result.stdout + result.stderr)
            pr["body"] = "Privacy: unchanged - private sentinel"
            event.write_text(json.dumps({"pull_request": pr}))
            self.assertIn("::warning::", result.stdout)
            self.assertTrue(summary.exists())
            self.assertIn("Priority privacy review", summary.read_text())
            self.assertIn("policies.removal", summary.read_text())
            self.assertIn("Edited activities: `replay`", summary.read_text())
            self.assertNotIn("sentinel", summary.read_text() + result.stdout + result.stderr)

            # An unchanged PR with no matches needs only its declaration.
            (root / "plain.ts").write_text("export const count = 1;\n")
            git("add", "plain.ts")
            git("commit", "-qm", "no findings")
            summary.write_text("")
            subprocess.run(command, env=env, capture_output=True, text=True, check=True)
            self.assertNotIn("Potential processing changes", summary.read_text())

            # Git skips a binary source diff even when it exits successfully.
            (root / "raw.sql").write_bytes(b"private sentinel\x00")
            git("add", "raw.sql")
            git("commit", "-qm", "binary source")
            blocked = subprocess.run(command, env=env, capture_output=True, text=True)
            self.assertEqual(blocked.returncode, 1)
            self.assertIn("Privacy assessment", blocked.stderr)
            self.assertIn("Binary source", summary.read_text())
            self.assertNotIn("sentinel", summary.read_text() + blocked.stdout + blocked.stderr)

            # An external activity cannot silently go live without a vendor scope.
            self.ids["new-transfer"] = self.ids["updates"].copy()
            register.write_text(json.dumps(self.data))
            git("add", "privacy")
            git("commit", "-qm", "unmapped activity")
            pr["body"] += f"\nPrivacy decision: approved {sha} | Evidence: PRIV-42"
            event.write_text(json.dumps({"pull_request": pr}))
            blocked = subprocess.run(command, env=env, capture_output=True, text=True)
            self.assertEqual(blocked.returncode, 1)
            self.assertIn("Missing vendor coverage", blocked.stderr)
            pr["body"] = "Privacy: unchanged - private sentinel"
            event.write_text(json.dumps({"pull_request": pr}))
            del self.ids["new-transfer"]
            register.write_text(json.dumps(self.data))
            git("add", "privacy")
            git("commit", "-qm", "restore fixture")

            vendor_file = root / "privacy/vendor-reviews.json"
            vendors = json.loads(vendor_file.read_text())
            vendors["github-releases"].update(access=["NO"], contract="TEST-999", notice_due="2000-01-01")
            vendor_file.write_text(json.dumps(vendors))
            git("add", "privacy")
            git("commit", "-qm", "changed vendor")
            summary.write_text("")
            blocked = subprocess.run(command, env=env, capture_output=True, text=True)
            self.assertEqual(blocked.returncode, 1)
            self.assertIn("Privacy decision", blocked.stderr)
            self.assertIn("access, contract, notice_due", summary.read_text())
            self.assertNotIn("TEST-999", summary.read_text() + blocked.stdout + blocked.stderr)
            original = pr["body"]
            pr["body"] += f"\nPrivacy decision: approved {sha} | Evidence: PRIV-42"
            event.write_text(json.dumps({"pull_request": pr}))
            subprocess.run(command, env=env, capture_output=True, text=True, check=True)
            pr["body"] = original
            event.write_text(json.dumps({"pull_request": pr}))
            due = subprocess.run([*command[:-1], "--quarterly"], env=env, capture_output=True, text=True)
            self.assertEqual(due.returncode, 1)
            self.assertIn("vendor/github-releases", due.stderr)

            # A dependency alone should surface even when no source or register changed.
            (root / "package.json").write_text('{"dependencies":{"new-sdk":"https://private.invalid"}}')
            git("add", "package.json")
            git("commit", "-qm", "dependency only")
            summary.write_text("")
            blocked = subprocess.run(command, env=env, capture_output=True, text=True)
            self.assertEqual(blocked.returncode, 1)
            self.assertIn("Privacy assessment", blocked.stderr)
            self.assertIn("new-sdk", summary.read_text())
            pr["body"] += assessment
            event.write_text(json.dumps({"pull_request": pr}))
            result = subprocess.run(command, env=env, capture_output=True, text=True, check=True)
            self.assertIn("new-sdk", summary.read_text())
            self.assertIn("::warning::", result.stdout)
            self.assertNotIn("private", summary.read_text() + result.stdout + result.stderr)

            # A subprocess alone requires assessment, without printing arguments.
            (root / "launch.ts").write_text("spawn('private sentinel', args)\n")
            git("add", "launch.ts")
            git("commit", "-qm", "subprocess only")
            for explanation in ("", assessment.replace(sha, "f" * 40), assessment):
                pr["body"] = original + explanation
                event.write_text(json.dumps({"pull_request": pr}))
                summary.write_text("")
                result = subprocess.run(command, env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0 if explanation == assessment else 1)
                if result.returncode:
                    self.assertIn("Privacy assessment", result.stderr)
                report = summary.read_text()
                self.assertIn("Subprocess environment (1): `launch.ts:1`", report)
                self.assertIn("inherited", report)
                self.assertNotIn("private", report + result.stdout + result.stderr)

            # Only the option changes. Both the alias and launch are outside one-line context.
            def check_alias_change(filename, context, before, after, launch):
                for option in (before, after):
                    (root / filename).write_text(context + option + "\n\n" + launch + "\n")
                    git("add", filename)
                    git("commit", "-qm", "alias fixture")
                for explanation in ("", assessment):
                    pr["body"] = original + explanation
                    event.write_text(json.dumps({"pull_request": pr}))
                    summary.write_text("")
                    result = subprocess.run(command, env=env, capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0 if explanation else 1)
                    if not explanation:
                        self.assertIn("Privacy assessment", result.stderr)
                    self.assertIn(f"Subprocess environment (1): `{filename}:14`", summary.read_text())
                    self.assertNotIn("private", summary.read_text() + result.stdout + result.stderr)

            check_alias_change(
                "launch.ts", "const inherited = process.env;\n" + "// unchanged\n" * 12,
                "const options = {};", "const options = {env:{...inherited, KEY:'private'}};",
                "spawn(tool, args, options);")
            check_alias_change(
                "launch.py", "from os import environ as private_parent\n" + "# unchanged\n" * 12,
                "options = dict(env=limited)", "options = dict(env=private_parent)",
                "subprocess.run(args, **options)")

            def check_environment_assessment(expected, marker):
                for explanation in ("", assessment.replace(sha, "f" * 40), assessment):
                    pr["body"] = original + explanation
                    event.write_text(json.dumps({"pull_request": pr}))
                    summary.write_text("")
                    result = subprocess.run(command, env=env, capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0 if explanation == assessment else 1)
                    if result.returncode:
                        self.assertIn("Privacy assessment", result.stderr)
                    self.assertIn(expected, summary.read_text())
                    self.assertNotIn(marker, summary.read_text() + result.stdout + result.stderr)

            # No added line can signal that the existing command now inherits its environment.
            probe = root / "probe.rs"
            for control in ('    cmd.env_remove("private");\n', ''):
                probe.write_text("fn probe() {\n" + control + "    cmd.spawn();\n}\n")
                git("add", "probe.rs")
                git("commit", "-qm", "removal fixture")
            check_environment_assessment("Removed environment controls (1): `probe.rs:2`", "private")

            # Only the list contents change.
            keys = root / "keys.ts"
            for extra in ("", '  "PRIVATE_TEST_TOKEN",\n'):
                keys.write_text('const probeKeys = new Set([\n  "PATH",\n' + extra + ']);\n')
                git("add", "keys.ts")
                git("commit", "-qm", "allowlist fixture")
            check_environment_assessment("Environment allowlist additions (1): `keys.ts:3`", "PRIVATE_TEST_TOKEN")

            # Only the credential-family rule changes.
            for pattern in ("PRIVATE_PAT_[A-Z0-9_]+", "PRIVATE_.*"):
                keys.write_text("function admit(key) {\n  return /^" + pattern + "$/.test(key);\n}\n")
                git("add", "keys.ts")
                git("commit", "-qm", "credential rule fixture")
            check_environment_assessment("Environment filter additions (1): `keys.ts:2`", "PRIVATE_")

            # Deleting just one token exclusion changes no launch or prefix checks.
            for exclusion in ('        && key != crate::auth::PRIVATE_TOKEN_ENV\n', ''):
                probe.write_text('fn forward(key: &str) -> bool {\n    key != "NODE_OPTIONS"\n'
                                 + exclusion + '}\n')
                git("add", "probe.rs")
                git("commit", "-qm", "individual exclusion fixture")
            check_environment_assessment("Environment filter removals (1): `probe.rs:3`", "PRIVATE_TOKEN_ENV")

            # New handler and outbound call, unchanged register. Check all declaration modes.
            source = root / "apps/desktop/electron/new.ts"
            source.parent.mkdir(parents=True)
            source.write_text("ipcMain.handle('private sentinel', fn)\nfetch('https://private.invalid')\n")
            (source.parent / "schema.sql").write_text("CREATE TABLE private_data(value TEXT);\n")
            with source.open("a") as f:
                f.write("console.warn('private sentinel')\nanalytics.track('private sentinel')\n")
                f.write("ipcRenderer.invoke('private sentinel', data)\nshell.openExternal(target)\n")
            (root / "notes.md").write_text("fetch('example')\n")
            git("add", "apps", "notes.md")
            git("commit", "-qm", "add source only")
            for declaration in ("unchanged - Reason", "changed [replay] - Reason",
                                "removed-unregistered - private sentinel | Evidence: notes.md"):
                summary.write_text("")
                pr["body"] = f"Privacy: {declaration}"
                event.write_text(json.dumps({"pull_request": pr}))
                if declaration.startswith("unchanged"):
                    blocked = subprocess.run(command, env=env, capture_output=True, text=True)
                    self.assertEqual(blocked.returncode, 1)
                    self.assertIn("Privacy assessment", blocked.stderr)
                    self.assertIn("IPC message (1)", summary.read_text())
                    summary.write_text("")
                    pr["body"] += assessment
                    event.write_text(json.dumps({"pull_request": pr}))
                result = subprocess.run(
                    [sys.executable, "-B", script, "--pr"],
                    env=dict(os.environ, GITHUB_EVENT_PATH=str(event), GITHUB_STEP_SUMMARY=str(summary)),
                    capture_output=True, text=True, check=True)
                report = summary.read_text()
                self.assertIn("Handler (1)", report)
                self.assertIn("Outbound (2)", report)
                self.assertIn("IPC message (1)", report)
                self.assertIn("apps/desktop/electron/new.ts:5", report)
                self.assertIn("apps/desktop/electron/new.ts:6", report)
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
            script = root / "scripts/privacy_review.py"
            shutil.copyfile(Path(__file__).with_name(script.name), script)
            shutil.copy(Path(__file__).with_name("privacy_review_dependencies.py"), script.parent)
            self.write_vendor_fixture(root)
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
            self.assertIn("GDPR release readiness", result.stdout)
            self.assertIn("Operator identity", result.stdout)
            self.assertEqual(summary.read_text(encoding="utf-8"), result.stdout)
            self.assertEqual(json.loads(register.read_text()), self.data)
            preview = subprocess.run(
                [sys.executable, "-B", script, "--dashboard"],
                env=dict(os.environ, GITHUB_STEP_SUMMARY=str(summary)),
                capture_output=True, text=True, encoding="utf-8", check=True)
            self.assertTrue(preview.stdout.startswith("<!doctype html>"))
            self.assertIn("Overdue", preview.stdout)
            self.assertIn("<details>", preview.stdout)
            self.assertEqual(summary.read_text(encoding="utf-8"), result.stdout)

            # Corrupt dashboard metadata must not hide an overdue release check.
            for bad in ('{"private": "sentinel"}', "[" * 10000 + "]" * 10000):
                (root / "privacy/release-readiness.json").write_text(bad)
                for row in self.data["reviews"].values():
                    row["next"] = "2000-04-01"
                register.write_text(json.dumps(self.data))
                failed = subprocess.run(
                    [sys.executable, "-B", script, "--quarterly"],
                    capture_output=True, text=True, encoding="utf-8")
                self.assertEqual(failed.returncode, 1)
                self.assertIn("Privacy review due for", failed.stderr)
                self.assertIn("Checklist unavailable", failed.stdout)
                self.assertNotIn("sentinel", failed.stdout + failed.stderr)
                for row in self.data["reviews"].values():
                    row["next"] = "9999-01-01"
                register.write_text(json.dumps(self.data))
                clear = subprocess.run([sys.executable, "-B", script, "--quarterly"],
                                       capture_output=True, text=True, check=True)
                self.assertIn("Checklist unavailable", clear.stdout)
                invalid = subprocess.run([sys.executable, "-B", script], capture_output=True, text=True)
                self.assertEqual(invalid.returncode, 1)
                self.assertNotIn("sentinel", invalid.stderr)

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
