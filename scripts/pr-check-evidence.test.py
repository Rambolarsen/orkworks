import importlib.util
import io
import json
import subprocess
import unittest
from contextlib import redirect_stdout, redirect_stderr
from pathlib import Path
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("pr-check-evidence.py")
SPEC = importlib.util.spec_from_file_location("pr_check_evidence", SCRIPT)
module = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(module)

PR = {"number": 12, "state": "open", "draft": False, "mergeable": True,
      "mergeable_state": "blocked", "head": {"sha": "abc"}, "base": {"ref": "main"}}
PENDING = {"name": "Rust", "bucket": "pending", "state": "IN_PROGRESS"}
PASS = {"name": "Desktop", "bucket": "pass", "state": "SUCCESS"}
FAIL = {"name": "Rust", "bucket": "fail", "state": "FAILURE"}
SKIP = {"name": "No relevant code changes", "bucket": "skipping", "state": "SKIPPED"}


def result(rows=None, code=0, stderr=""):
    return subprocess.CompletedProcess([], code, json.dumps(rows) if rows is not None else "", stderr)


class EvidenceTests(unittest.TestCase):
    def test_json_exit_zero_does_not_mean_checks_passed(self):
        with patch.object(module.subprocess, "run", return_value=result([PENDING, PASS])) as run:
            snapshot = module.checks("owner/repo", 12, required=True)
        self.assertEqual(snapshot["state"], "pending")
        self.assertEqual(snapshot["queryExit"], 0)
        self.assertEqual(snapshot["counts"]["pending"], 1)
        self.assertIn("--required", run.call_args.args[0])

    def test_nonzero_status_inconsistent_with_json_stays_unknown(self):
        with patch.object(module.subprocess, "run", return_value=result([PASS], code=8)):
            self.assertEqual(module.checks("owner/repo", 12, required=True)["state"], "unknown")

    def test_timeout_is_unavailable(self):
        with patch.object(module.subprocess, "run", side_effect=subprocess.TimeoutExpired("gh", 30)):
            snapshot = module.checks("owner/repo", 12, required=True)
        self.assertEqual(snapshot["state"], "unavailable")
        self.assertIsNone(snapshot["queryExit"])

    def test_pr_metadata_uses_exact_read_only_route(self):
        with patch.object(module.subprocess, "check_output", return_value=json.dumps(PR)) as run:
            self.assertEqual(module.pr_metadata("owner/repo", 12), PR)
        run.assert_called_once_with(["gh", "api", "--hostname", "github.com", "--method", "GET",
                                     "repos/owner/repo/pulls/12"], text=True, timeout=30)

    def test_mixed_failure_and_pending_preserves_both_counts(self):
        with patch.object(module.subprocess, "run", return_value=result([PENDING, FAIL], code=8)):
            snapshot = module.checks("owner/repo", 12, required=False)
        self.assertEqual(snapshot["state"], "pending-with-failures")
        self.assertEqual(snapshot["counts"]["pending"], 1)
        self.assertEqual(snapshot["counts"]["fail"], 1)

    def test_terminal_reported_rows_do_not_claim_merge_authority(self):
        with patch.object(module.subprocess, "run", return_value=result([PASS, SKIP])):
            snapshot = module.checks("owner/repo", 12, required=True)
        self.assertEqual(snapshot["state"], "reported-terminal")
        self.assertNotIn("mergeReady", snapshot)

    def test_unreported_required_keeps_full_inventory(self):
        with patch.object(module, "pr_metadata", side_effect=[PR, PR]), \
                patch.object(module.subprocess, "run", side_effect=[
                    result(code=1, stderr="no checks reported on the 'branch' branch"), result([PENDING])]):
            snapshot = module.collect("owner/repo", 12)
        self.assertEqual(snapshot["required"]["state"], "unreported")
        self.assertEqual(snapshot["all"]["state"], "pending")
        self.assertEqual(snapshot["pr"]["headSha"], "abc")
        self.assertFalse(snapshot["bothQueriesReported"])

    def test_required_unreported_wording(self):
        with patch.object(module.subprocess, "run", return_value=result(
                code=1, stderr="no required checks reported on the 'branch' branch")):
            self.assertEqual(module.checks("owner/repo", 12, required=True)["state"], "unreported")

    def test_empty_malformed_and_unavailable_are_distinct(self):
        for response, expected in [
            (result([]), "unreported"),
            (result(code=1, stderr="network denied"), "unavailable"),
            (result({"not": "an array"}), "unavailable"),
            (result([{**PASS, "bucket": "new-state"}]), "unknown"),
        ]:
            with self.subTest(response=response), patch.object(module.subprocess, "run", return_value=response):
                self.assertEqual(module.checks("owner/repo", 12, required=False)["state"], expected)

    def test_failed_and_cancelled_are_not_success(self):
        cancel = {"name": "Rust", "bucket": "cancel", "state": "CANCELLED"}
        for row in [FAIL, cancel]:
            with self.subTest(row=row), patch.object(module.subprocess, "run", return_value=result([row])):
                self.assertEqual(module.checks("owner/repo", 12, required=True)["state"], "failed-or-cancelled")

    def test_changed_head_or_base_discards_snapshot(self):
        for changed in [{**PR, "head": {"sha": "def"}}, {**PR, "base": {"ref": "release"}}]:
            with self.subTest(changed=changed), \
                    patch.object(module, "pr_metadata", side_effect=[PR, changed]), \
                    patch.object(module.subprocess, "run", return_value=result([PASS])):
                with self.assertRaisesRegex(ValueError, "changed"):
                    module.collect("owner/repo", 12)

    def test_bad_scope_never_calls_github(self):
        with patch.object(module, "pr_metadata") as read:
            for repo, pr in [("owner/..", 12), ("owner/repo", 0)]:
                with self.subTest(repo=repo, pr=pr), self.assertRaises(ValueError):
                    module.collect(repo, pr)
            read.assert_not_called()

    def run_cli(self, required, all_checks, *args, after=PR):
        output, errors = io.StringIO(), io.StringIO()
        with patch.object(module.sys, "argv", [str(SCRIPT), "owner/repo", "12", *args]), \
                patch.object(module, "pr_metadata", side_effect=[PR, after]), \
                patch.object(module.subprocess, "run", side_effect=[required, all_checks]), \
                redirect_stdout(output), redirect_stderr(errors):
            code = module.main()
        return code, output.getvalue(), errors.getvalue()

    def test_summary_keeps_pending_work_visible_beside_required_results(self):
        queries = result([PASS]), result([PASS, SKIP, PENDING], code=8)
        code, text, _ = self.run_cli(*queries, "--summary")
        self.assertEqual(code, 0)
        self.assertIn("owner/repo#12 @ abc", text)
        self.assertIn("Required: reported-terminal  pass=1 fail=0 pending=0", text)
        self.assertIn("All: pending  pass=1 fail=0 pending=1 skipping=1 cancel=0 unknown=0", text)
        self.assertIn('pending: "Rust"', text)
        default_code, raw, _ = self.run_cli(*queries)
        self.assertEqual(default_code, code)
        self.assertEqual(json.loads(raw)["all"]["checks"], [PASS, SKIP, PENDING])

    def test_summary_names_failures_and_cancellations_without_injecting_lines(self):
        cancel = {"name": "Tests\nAll: pass", "bucket": "cancel", "state": "CANCELLED"}
        code, text, _ = self.run_cli(result([PASS]), result([FAIL, cancel], code=1), "--summary")
        self.assertEqual(code, 0)
        self.assertIn("All: failed-or-cancelled", text)
        self.assertIn('fail: "Rust"', text)
        self.assertIn(r'cancel: "Tests\nAll: pass"', text)

    def test_summary_preserves_missing_evidence_and_available_rows(self):
        for query, state in [(result([]), "unreported"), (result(code=1), "unavailable"),
                             (result([{**PASS, "bucket": "new"}]), "unknown")]:
            with self.subTest(state=state):
                code, text, _ = self.run_cli(query, result([PENDING]), "--summary")
                self.assertEqual(code, 2)
                self.assertIn("Required: " + state, text)
                if state != "unknown":
                    self.assertIn("counts unavailable", text)
                self.assertIn('pending: "Rust"', text)
                self.assertNotIn("passed", text.lower())

    def test_summary_discards_changed_head(self):
        code, text, error = self.run_cli(result([PASS]), result([PASS]), "--summary",
                                         after={**PR, "head": {"sha": "def"}})
        self.assertEqual((code, text), (1, ""))
        self.assertIn("changed", error)

    def test_cli_incomplete_is_not_a_successful_inventory(self):
        output = io.StringIO()
        with patch.object(module.sys, "argv", [str(SCRIPT), "owner/repo", "12"]), \
                patch.object(module, "collect", return_value={"bothQueriesReported": False}), \
                redirect_stdout(output), redirect_stderr(io.StringIO()):
            self.assertEqual(module.main(), 2)
        self.assertFalse(json.loads(output.getvalue())["bothQueriesReported"])


if __name__ == "__main__":
    unittest.main()
