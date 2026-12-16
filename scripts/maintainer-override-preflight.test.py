import importlib.util
import io
import json
import subprocess
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("maintainer-override-preflight.py")


def load_module():
    spec = importlib.util.spec_from_file_location("maintainer_override_preflight", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


HEAD_SHA = "b31a9f36a02e4a30cb2eb6c0cdd7f35c5c7bacf9"
OLD_SHA = "1111111111111111111111111111111111111111"
NEW_SHA = "2222222222222222222222222222222222222222"

VALID_BODY = f"""## Summary
- Fix something

## Code review
- Method: `requesting-code-review`
- Reviewed code head SHA: `{HEAD_SHA}`
- Effort: `low`
- Findings & disposition: None.
"""

TEMPLATE_ONLY_BODY = f"""## Summary
- Fix something

## Code review
<!-- Record the method, reviewed code head SHA: `{HEAD_SHA}`, effort: `low`, and findings disposition here. -->
"""

PR_BASE = {
    "number": 42,
    "state": "open",
    "draft": False,
    "mergeable": True,
    "mergeable_state": "blocked",
    "head": {"sha": HEAD_SHA},
    "base": {"ref": "main"},
    "body": VALID_BODY,
}

REQUIRED_CONTEXTS = [
    "Desktop",
    "Rust",
    "No relevant code changes",
    "Processing register and PR declaration",
]


def make_snapshot(pr_meta=None, all_rows=None, required_rows=None, all_state="reported-terminal", req_state="reported-terminal"):
    pr = pr_meta or PR_BASE
    if all_rows is None:
        all_rows = [
            {"name": "Desktop", "bucket": "pass", "state": "SUCCESS"},
            {"name": "Rust", "bucket": "pass", "state": "SUCCESS"},
            {"name": "No relevant code changes", "bucket": "skipping", "state": "SKIPPED"},
            {"name": "Processing register and PR declaration", "bucket": "pass", "state": "SUCCESS"},
        ]
    if required_rows is None:
        required_rows = list(all_rows)
    return {
        "repository": "owner/repo",
        "pr": {
            "number": pr["number"],
            "headSha": pr["head"]["sha"],
            "baseRef": pr["base"]["ref"],
            "state": pr["state"],
            "draft": pr["draft"],
            "mergeable": pr["mergeable"],
            "mergeableState": pr["mergeable_state"],
        },
        "required": {"queryExit": 0, "state": req_state, "checks": required_rows},
        "all": {"queryExit": 0, "state": all_state, "checks": all_rows},
        "bothQueriesReported": req_state == "reported-terminal" and all_state == "reported-terminal",
    }


class MaintainerOverridePreflightTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.module = load_module()

    def test_valid_candidate_satisfies_preflight_and_leaves_decision_to_maintainer(self):
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot()), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[PR_BASE, PR_BASE]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "ok", "contexts": REQUIRED_CONTEXTS}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["apps/desktop/src/App.tsx"]}):
            report = self.module.run_preflight("owner/repo", 42)

        self.assertTrue(report["preflightSatisfied"])
        self.assertEqual(report["unresolved"], [])
        self.assertEqual(report["requiredContexts"]["state"], "satisfied")
        self.assertEqual(report["codeReview"]["state"], "current")
        self.assertTrue(report["codeReview"]["satisfied"])
        self.assertEqual(report["mergeDecision"], "maintainer-required")

    def test_changed_head_during_preflight_discards_snapshot(self):
        changed_pr = {**PR_BASE, "head": {"sha": NEW_SHA}}
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot()), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[PR_BASE, changed_pr]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "ok", "contexts": REQUIRED_CONTEXTS}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["apps/desktop/src/App.tsx"]}):
            with self.assertRaisesRegex(ValueError, "changed"):
                self.module.run_preflight("owner/repo", 42)

    def test_missing_required_context_fails_preflight(self):
        partial_rows = [
            {"name": "Desktop", "bucket": "pass", "state": "SUCCESS"},
            {"name": "No relevant code changes", "bucket": "skipping", "state": "SKIPPED"},
            {"name": "Processing register and PR declaration", "bucket": "pass", "state": "SUCCESS"},
        ]
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot(all_rows=partial_rows)), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[PR_BASE, PR_BASE]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "ok", "contexts": REQUIRED_CONTEXTS}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["apps/desktop/src/App.tsx"]}):
            report = self.module.run_preflight("owner/repo", 42)

        self.assertFalse(report["preflightSatisfied"])
        self.assertEqual(report["requiredContexts"]["state"], "missing-contexts")
        self.assertEqual(report["requiredContexts"]["missing"], ["Rust"])
        self.assertIn("missing-required-contexts", report["unresolved"])

    def test_pending_or_failed_required_context_fails_preflight(self):
        failing_rows = [
            {"name": "Desktop", "bucket": "pass", "state": "SUCCESS"},
            {"name": "Rust", "bucket": "fail", "state": "FAILURE"},
            {"name": "No relevant code changes", "bucket": "skipping", "state": "SKIPPED"},
            {"name": "Processing register and PR declaration", "bucket": "pass", "state": "SUCCESS"},
        ]
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot(all_rows=failing_rows, all_state="failed-or-cancelled")), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[PR_BASE, PR_BASE]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "ok", "contexts": REQUIRED_CONTEXTS}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["apps/desktop/src/App.tsx"]}):
            report = self.module.run_preflight("owner/repo", 42)

        self.assertFalse(report["preflightSatisfied"])
        self.assertEqual(report["requiredContexts"]["state"], "non-passing-contexts")
        self.assertEqual(report["requiredContexts"]["nonPassing"], [{"name": "Rust", "bucket": "fail", "state": "FAILURE"}])
        self.assertIn("non-passing-required-contexts", report["unresolved"])

    def test_stale_code_review_fails_preflight(self):
        stale_pr = {
            **PR_BASE,
            "body": VALID_BODY.replace(HEAD_SHA, OLD_SHA),
        }
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot(pr_meta=stale_pr)), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[stale_pr, stale_pr]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "ok", "contexts": REQUIRED_CONTEXTS}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["crates/orkworksd/src/main.rs"]}), \
                patch.object(self.module, "fetch_compare", return_value={
                    "state": "ok", "status": "ahead", "files": ["crates/orkworksd/src/main.rs"], "truncated": False,
                }):
            report = self.module.run_preflight("owner/repo", 42)

        self.assertFalse(report["preflightSatisfied"])
        self.assertEqual(report["codeReview"]["state"], "stale")
        self.assertFalse(report["codeReview"]["satisfied"])
        self.assertIn("stale-code-review", report["unresolved"])

    def test_docs_only_commit_after_code_review_still_satisfies_preflight(self):
        docs_followup_pr = {
            **PR_BASE,
            "body": VALID_BODY.replace(HEAD_SHA, OLD_SHA),
        }
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot(pr_meta=docs_followup_pr)), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[docs_followup_pr, docs_followup_pr]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "ok", "contexts": REQUIRED_CONTEXTS}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["apps/desktop/src/App.tsx", "docs/agents/development-workflow.md"]}), \
                patch.object(self.module, "fetch_compare", return_value={
                    "state": "ok", "status": "ahead", "files": ["docs/agents/development-workflow.md"], "truncated": False,
                }):
            report = self.module.run_preflight("owner/repo", 42)

        self.assertTrue(report["preflightSatisfied"])
        self.assertEqual(report["codeReview"]["state"], "current-code-diff")
        self.assertTrue(report["codeReview"]["satisfied"])

    def test_unavailable_protection_query_fails_preflight(self):
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot()), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[PR_BASE, PR_BASE]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "unavailable", "error": "HTTP 403", "contexts": []}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["apps/desktop/src/App.tsx"]}):
            report = self.module.run_preflight("owner/repo", 42)

        self.assertFalse(report["preflightSatisfied"])
        self.assertEqual(report["requiredContexts"]["state"], "unavailable")
        self.assertIn("branch-protection-unavailable", report["unresolved"])

    def test_docs_only_pr_is_exempt_from_code_review(self):
        docs_pr = {**PR_BASE, "body": "## Summary\n- Docs update\n"}
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot(pr_meta=docs_pr)), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[docs_pr, docs_pr]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "ok", "contexts": REQUIRED_CONTEXTS}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["docs/agents/development-workflow.md", "scripts/maintainer-override-preflight.py"]}):
            report = self.module.run_preflight("owner/repo", 42)

        self.assertTrue(report["preflightSatisfied"])
        self.assertFalse(report["codeReview"]["required"])
        self.assertEqual(report["codeReview"]["state"], "exempt")

    def test_html_comment_template_text_does_not_satisfy_code_review(self):
        template_pr = {**PR_BASE, "body": TEMPLATE_ONLY_BODY}
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot(pr_meta=template_pr)), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[template_pr, template_pr]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "ok", "contexts": REQUIRED_CONTEXTS}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["apps/desktop/src/App.tsx"]}):
            report = self.module.run_preflight("owner/repo", 42)

        self.assertFalse(report["preflightSatisfied"])
        self.assertEqual(report["codeReview"]["state"], "missing")
        self.assertIn("missing-code-review", report["unresolved"])

    def test_draft_pr_fails_preflight(self):
        draft_pr = {**PR_BASE, "draft": True}
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot(pr_meta=draft_pr)), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[draft_pr, draft_pr]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "ok", "contexts": REQUIRED_CONTEXTS}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["docs/agents/development-workflow.md"]}):
            report = self.module.run_preflight("owner/repo", 42)

        self.assertFalse(report["preflightSatisfied"])
        self.assertIn("pr-is-draft", report["unresolved"])

    def test_fetch_helpers_use_read_only_routes_and_handle_errors(self):
        protection_payload = {
            "contexts": ["Desktop", "Rust"],
            "checks": [{"context": "Desktop", "app_id": 15368}, {"context": "Processing register and PR declaration", "app_id": 15368}],
        }
        with patch.object(
            self.module.subprocess,
            "run",
            return_value=subprocess.CompletedProcess([], 0, json.dumps(protection_payload), ""),
        ) as run:
            res = self.module.fetch_required_contexts("owner/repo", "release/1.0")
        self.assertEqual(res["state"], "ok")
        self.assertEqual(res["contexts"], ["Desktop", "Processing register and PR declaration", "Rust"])
        self.assertEqual(
            run.call_args.args[0],
            ["gh", "api", "--hostname", "github.com", "--method", "GET",
             "repos/owner/repo/branches/release%2F1.0/protection/required_status_checks"],
        )

        with patch.object(self.module.subprocess, "run", side_effect=subprocess.TimeoutExpired("gh", 30)):
            timeout_res = self.module.fetch_required_contexts("owner/repo", "main")
        self.assertEqual(timeout_res["state"], "unavailable")
        self.assertEqual(timeout_res["error"], "TimeoutExpired")

        paginated_files = [[{"filename": "apps/desktop/src/App.tsx"}], [{"filename": "docs/index.md"}]]
        with patch.object(
            self.module.subprocess,
            "run",
            return_value=subprocess.CompletedProcess([], 0, json.dumps(paginated_files), ""),
        ) as run:
            files_res = self.module.fetch_pr_files("owner/repo", 42)
        self.assertEqual(files_res, {"state": "ok", "files": ["apps/desktop/src/App.tsx", "docs/index.md"]})
        self.assertEqual(
            run.call_args.args[0],
            ["gh", "api", "--hostname", "github.com", "--method", "GET", "--paginate", "--slurp",
             "repos/owner/repo/pulls/42/files?per_page=100"],
        )

    def test_parse_code_review_supports_bold_markdown_and_ignores_base_sha(self):
        body = f"""## Code Review
- **Reviewed SHA:** `{HEAD_SHA}` (base `{OLD_SHA}`)
- **Effort:** low (`requesting-code-review` subagent)
"""
        parsed = self.module.parse_code_review(body)
        self.assertTrue(parsed["sectionPresent"])
        self.assertEqual(parsed["reviewedSha"], HEAD_SHA)
        self.assertEqual(parsed["effort"], "low")

    def test_docs_only_inside_product_dir_is_exempt_and_does_not_stale_review(self):
        docs_in_product_pr = {**PR_BASE, "body": "## Summary\n- Update AGENTS.md\n"}
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot(pr_meta=docs_in_product_pr)), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[docs_in_product_pr, docs_in_product_pr]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "ok", "contexts": REQUIRED_CONTEXTS}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["apps/desktop/AGENTS.md", "crates/orkworksd/AGENTS.md"]}):
            report = self.module.run_preflight("owner/repo", 42)
        self.assertTrue(report["preflightSatisfied"])
        self.assertFalse(report["codeReview"]["required"])
        self.assertEqual(report["codeReview"]["state"], "exempt")

        followup_pr = {**PR_BASE, "body": VALID_BODY.replace(HEAD_SHA, OLD_SHA)}
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot(pr_meta=followup_pr)), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[followup_pr, followup_pr]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "ok", "contexts": REQUIRED_CONTEXTS}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["apps/desktop/src/App.tsx", "apps/desktop/AGENTS.md"]}), \
                patch.object(self.module, "fetch_compare", return_value={
                    "state": "ok", "status": "ahead", "files": ["apps/desktop/AGENTS.md"], "truncated": False,
                }):
            followup_report = self.module.run_preflight("owner/repo", 42)
        self.assertTrue(followup_report["preflightSatisfied"])
        self.assertEqual(followup_report["codeReview"]["state"], "current-code-diff")

    def test_rename_out_of_product_dir_preserves_previous_filename(self):
        paginated_rename = [[{
            "filename": "scripts/moved.ts",
            "previous_filename": "apps/desktop/src/moved.ts",
        }]]
        with patch.object(
            self.module.subprocess,
            "run",
            return_value=subprocess.CompletedProcess([], 0, json.dumps(paginated_rename), ""),
        ):
            files_res = self.module.fetch_pr_files("owner/repo", 42)
        self.assertEqual(files_res["state"], "ok")
        self.assertIn("apps/desktop/src/moved.ts", files_res["files"])
        self.assertIn("scripts/moved.ts", files_res["files"])

        compare_rename = {
            "status": "ahead",
            "files": [{"filename": "scripts/moved.ts", "previous_filename": "crates/orkworksd/src/moved.rs"}],
        }
        with patch.object(
            self.module.subprocess,
            "run",
            return_value=subprocess.CompletedProcess([], 0, json.dumps(compare_rename), ""),
        ):
            cmp_res = self.module.fetch_compare("owner/repo", OLD_SHA, HEAD_SHA)
        self.assertEqual(cmp_res["state"], "ok")
        self.assertIn("crates/orkworksd/src/moved.rs", cmp_res["files"])

    def test_linked_review_artifact_satisfies_code_review(self):
        linked_pr = {
            **PR_BASE,
            "body": "## Summary\n- Code change\n\n## Code review\n- See [review comment](https://github.com/owner/repo/pull/42#issuecomment-999)\n",
        }
        artifact_text = f"Reviewed code head SHA: `{HEAD_SHA}`\nEffort: `low`\nFindings: None.\n"
        with patch.object(self.module.pr_check_evidence, "collect", return_value=make_snapshot(pr_meta=linked_pr)), \
                patch.object(self.module.pr_check_evidence, "pr_metadata", side_effect=[linked_pr, linked_pr]), \
                patch.object(self.module, "fetch_required_contexts", return_value={"state": "ok", "contexts": REQUIRED_CONTEXTS}), \
                patch.object(self.module, "fetch_pr_files", return_value={"state": "ok", "files": ["apps/desktop/src/App.tsx"]}), \
                patch.object(self.module, "fetch_review_artifact", return_value={"state": "ok", "content": artifact_text}) as fetch_art:
            report = self.module.run_preflight("owner/repo", 42)
        self.assertTrue(report["preflightSatisfied"])
        self.assertEqual(report["codeReview"]["state"], "current")
        self.assertEqual(report["codeReview"]["reviewedSha"], HEAD_SHA)
        self.assertEqual(report["codeReview"]["effort"], "low")
        fetch_art.assert_called_once()

    def test_cli_exit_codes_for_satisfied_unresolved_and_error(self):
        for outcome, expected_code in [
            ({"preflightSatisfied": True, "mergeDecision": "maintainer-required"}, 0),
            ({"preflightSatisfied": False, "unresolved": ["missing-required-contexts"]}, 2),
        ]:
            output = io.StringIO()
            with self.subTest(expected_code=expected_code), \
                    patch.object(self.module.sys, "argv", [str(SCRIPT), "owner/repo", "42"]), \
                    patch.object(self.module, "run_preflight", return_value=outcome), \
                    redirect_stdout(output), redirect_stderr(io.StringIO()):
                self.assertEqual(self.module.main(), expected_code)
            self.assertEqual(json.loads(output.getvalue()), outcome)

        stderr = io.StringIO()
        with patch.object(self.module.sys, "argv", [str(SCRIPT), "owner/repo", "42"]), \
                patch.object(self.module, "run_preflight", side_effect=ValueError("head changed")), \
                redirect_stdout(io.StringIO()), redirect_stderr(stderr):
            self.assertEqual(self.module.main(), 1)
        self.assertIn("head changed", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
