#!/usr/bin/env python3
"""Offline standard-library tests for scripts/task-ownership-preflight.py."""
from __future__ import annotations

import importlib.util
import io
import json
import pathlib
import unittest
from contextlib import redirect_stderr, redirect_stdout
from unittest import mock

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
SCRIPT_PATH = REPO_ROOT / "scripts" / "task-ownership-preflight.py"


def load_module():
    spec = importlib.util.spec_from_file_location("task_ownership_preflight", SCRIPT_PATH)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Unable to load {SCRIPT_PATH}")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class FakeSources:
    def __init__(
        self,
        *,
        worktrees=None,
        open_prs=None,
        issues=None,
        issue_comments=None,
        timeline_prs=None,
        pulls=None,
        recommendation_issues=None,
        worktree_error=None,
        pr_error=None,
        issue_errors=None,
        timeline_errors=None,
        search_errors=None,
    ):
        self.worktrees = list(worktrees or [])
        self.open_prs = list(open_prs or [])
        self.issues = dict(issues or {})
        self.issue_comments = dict(issue_comments or {})
        self.timeline_prs = dict(timeline_prs or {})
        self.pulls = dict(pulls or {})
        self.recommendation_issues = dict(recommendation_issues or {})
        self.worktree_error = worktree_error
        self.pr_error = pr_error
        self.issue_errors = dict(issue_errors or {})
        self.timeline_errors = dict(timeline_errors or {})
        self.search_errors = dict(search_errors or {})

    def list_worktrees(self):
        if self.worktree_error is not None:
            raise RuntimeError(self.worktree_error)
        return self.worktrees

    def list_open_prs(self, repo):
        if self.pr_error is not None:
            raise RuntimeError(self.pr_error)
        return self.open_prs

    def get_issue(self, repo, number):
        if number in self.issue_errors:
            raise RuntimeError(self.issue_errors[number])
        if number not in self.issues:
            raise RuntimeError(f"Issue #{number} not found")
        return self.issues[number]

    def list_issue_comments(self, repo, number):
        if number in self.issue_errors:
            raise RuntimeError(self.issue_errors[number])
        return self.issue_comments.get(number, [])

    def list_issue_timeline_prs(self, repo, number):
        if number in self.timeline_errors:
            raise RuntimeError(self.timeline_errors[number])
        return self.timeline_prs.get(number, [])

    def get_pull(self, repo, number):
        if number not in self.pulls:
            raise RuntimeError(f"PR #{number} not found")
        return self.pulls[number]

    def search_open_issues_for_recommendation(self, repo, rec_id):
        if rec_id in self.search_errors:
            raise RuntimeError(self.search_errors[rec_id])
        return self.recommendation_issues.get(rec_id, [])


class TaskOwnershipPreflightTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.mod = load_module()

    def test_parse_porcelain_worktrees_ignores_main_and_extracts_branches(self):
        porcelain = (
            "worktree /repo/orkworks\n"
            "HEAD aaa111\n"
            "branch refs/heads/main\n\n"
            "worktree /repo/orkworks-verify-prerequisites-3645\n"
            "HEAD bbb222\n"
            "branch refs/heads/verify-prerequisites-3645\n\n"
            "worktree /repo/orkworks-detached\n"
            "HEAD ccc333\n"
            "detached\n"
        )
        entries = self.mod.parse_worktree_porcelain(porcelain)
        self.assertEqual(len(entries), 2)
        self.assertEqual(entries[0]["branch"], "verify-prerequisites-3645")
        self.assertEqual(entries[0]["name"], "orkworks-verify-prerequisites-3645")
        self.assertIsNone(entries[1]["branch"])
        self.assertTrue(entries[1]["detached"])

    def test_active_claim_on_open_issue_reports_conflict(self):
        sources = FakeSources(
            issues={
                3645: {
                    "number": 3645,
                    "state": "open",
                    "title": "tooling: make verify-repo prerequisites independently runnable",
                    "html_url": "https://github.com/Rambolarsen/orkworks/issues/3645",
                    "body": "Tracked from recommendation-brain-c1dba1f29aa67b61",
                }
            },
            issue_comments={
                3645: [
                    {
                        "id": 101,
                        "html_url": "https://github.com/Rambolarsen/orkworks/issues/3645#issuecomment-101",
                        "created_at": "2026-12-18T05:40:00Z",
                        "user": {"login": "Rambolarsen"},
                        "body": "Task claim: `verify-prerequisites-3645` — add --prerequisites-only mode. Owned through linked PR terminal state or explicit handoff.",
                    }
                ]
            },
        )
        report, code = self.mod.evaluate("Rambolarsen/orkworks", [3645], [], sources=sources)
        self.assertEqual(code, 2)
        self.assertTrue(report["advisoryOnly"])
        self.assertEqual(report["localWorktrees"]["scopeLimitation"], "local-host-only")
        target = report["issues"][0]
        self.assertEqual(target["status"], "conflict")
        self.assertEqual(len(target["activeClaims"]), 1)
        self.assertEqual(target["activeClaims"][0]["branch"], "verify-prerequisites-3645")

    def test_open_non_draft_and_draft_prs_report_conflict(self):
        sources = FakeSources(
            open_prs=[
                {
                    "number": 3651,
                    "title": "feat(desktop): paged Sessions (#1246)",
                    "headRefName": "stage-paged-sessions-ui-electron-1246",
                    "isDraft": False,
                    "url": "https://github.com/Rambolarsen/orkworks/pull/3651",
                    "body": "Refs #1246",
                },
                {
                    "number": 3243,
                    "title": "Draft: explicit extended Uncommitted inspection",
                    "headRefName": "windows-explicit-inspection-design-2989",
                    "isDraft": True,
                    "url": "https://github.com/Rambolarsen/orkworks/pull/3243",
                    "body": "Work toward #2989",
                },
            ],
            issues={
                1246: {"number": 1246, "state": "open", "title": "Paged sessions", "html_url": "https://github.com/Rambolarsen/orkworks/issues/1246", "body": ""},
                2989: {"number": 2989, "state": "open", "title": "Windows changes", "html_url": "https://github.com/Rambolarsen/orkworks/issues/2989", "body": ""},
            },
        )
        report, code = self.mod.evaluate("Rambolarsen/orkworks", [1246, 2989], [], sources=sources)
        self.assertEqual(code, 2)
        self.assertEqual(report["issues"][0]["status"], "conflict")
        self.assertEqual(report["issues"][0]["openPrs"][0]["number"], 3651)
        self.assertEqual(report["issues"][1]["status"], "conflict")
        self.assertTrue(report["issues"][1]["openPrs"][0]["isDraft"])

    def test_local_worktree_without_claim_or_pr_reports_conflict_without_false_prefix_match(self):
        sources = FakeSources(
            worktrees=[
                {"path": "/repo/orkworks-verify-prerequisites-3645", "name": "orkworks-verify-prerequisites-3645", "branch": "verify-prerequisites-3645", "detached": False},
            ],
            issues={
                3645: {"number": 3645, "state": "open", "title": "Verify prereqs", "html_url": "https://github.com/Rambolarsen/orkworks/issues/3645", "body": ""},
                364: {"number": 364, "state": "open", "title": "Unrelated issue 364", "html_url": "https://github.com/Rambolarsen/orkworks/issues/364", "body": ""},
            },
        )
        report, code = self.mod.evaluate("Rambolarsen/orkworks", [3645, 364], [], sources=sources)
        self.assertEqual(code, 2)
        self.assertEqual(report["issues"][0]["status"], "conflict")
        self.assertEqual(len(report["issues"][0]["localWorktrees"]), 1)
        self.assertEqual(report["issues"][1]["status"], "clear-advisory")
        self.assertEqual(report["issues"][1]["localWorktrees"], [])

    def test_recommendation_conflict_detected_via_tracking_issue_and_active_claim(self):
        rec_id = "recommendation-brain-c1dba1f29aa67b61"
        sources = FakeSources(
            worktrees=[
                {"path": "/repo/orkworks-verify-prerequisites-3645", "name": "orkworks-verify-prerequisites-3645", "branch": "verify-prerequisites-3645", "detached": False},
            ],
            recommendation_issues={
                rec_id: [
                    {
                        "number": 3645,
                        "title": "tooling: make verify-repo prerequisites independently runnable",
                        "url": "https://github.com/Rambolarsen/orkworks/issues/3645",
                        "body": f"Tracked from `{rec_id}`.",
                    }
                ]
            },
            issues={
                3645: {
                    "number": 3645,
                    "state": "open",
                    "title": "tooling: make verify-repo prerequisites independently runnable",
                    "html_url": "https://github.com/Rambolarsen/orkworks/issues/3645",
                    "body": f"Tracked from `{rec_id}`.",
                }
            },
            issue_comments={
                3645: [
                    {
                        "id": 202,
                        "html_url": "https://github.com/Rambolarsen/orkworks/issues/3645#issuecomment-202",
                        "created_at": "2026-12-18T05:40:00Z",
                        "user": {"login": "Rambolarsen"},
                        "body": "Task claim: `verify-prerequisites-3645` — owned through linked PR terminal state.",
                    }
                ]
            },
        )
        report, code = self.mod.evaluate("Rambolarsen/orkworks", [], [rec_id], sources=sources)
        self.assertEqual(code, 2)
        rec = report["recommendations"][0]
        self.assertEqual(rec["status"], "conflict")
        self.assertEqual(rec["matchingIssues"][0]["number"], 3645)
        self.assertEqual(rec["matchingIssues"][0]["status"], "conflict")

    def test_handoff_releases_only_the_claim_named_in_the_opening_sentence(self):
        owner = {"login": "owner"}
        active, released = self.mod.extract_claims([
            {"id": 12, "user": owner, "body": "Task claim: goal-packet-610 — prepare packet"},
            {"id": 123, "user": owner, "body": "Task claim: parent-input-610 — verify input"},
            {"id": 124, "user": owner, "body": "Task claim: goal-packet-610 — separate claim"},
            {"id": 125, "user": owner, "html_url": "https://example.org/release",
             "body": "Handoff and release of goal-packet-610 (#issuecomment-12). "
                     "Follow-up remains with parent-input-610 (#issuecomment-123)."},
        ])
        self.assertEqual([c["id"] for c in active], [123, 124])
        self.assertEqual([c["id"] for c in released], [12])
        self.assertEqual(released[0]["releasedByCommentUrl"], "https://example.org/release")

    def test_handoff_requires_exact_branch_id_and_matching_author(self):
        claim = {"id": 12, "user": {"login": "owner"}, "body": "Task claim: goal-packet-610"}
        header = "Handoff and release of goal-packet-610 (#issuecomment-12)."
        for body, login in [
            (header.replace("12)", "123)"), "owner"),
            (header.replace("610", "610-next"), "owner"),
            (header.replace("goal", "Goal"), "owner"),
            (header, "other"),
            (header, None),
            ("> " + header, "owner"),
            ("Proposed: " + header, "owner"),
            (header.replace(" (#issuecomment-12)", ""), "owner"),
        ]:
            with self.subTest(body=body, login=login):
                active, released = self.mod.extract_claims([claim, {"body": body, "user": {"login": login}}])
                self.assertEqual([c["id"] for c in active], [12])
                self.assertEqual(released, [])

    def test_released_claim_clears_when_later_comment_releases_exact_claim(self):
        claim_url = "https://github.com/Rambolarsen/orkworks/issues/3168#issuecomment-7580423855"
        sources = FakeSources(
            issues={
                3168: {"number": 3168, "state": "open", "title": "Bracketed paste", "html_url": "https://github.com/Rambolarsen/orkworks/issues/3168", "body": ""},
            },
            issue_comments={
                3168: [
                    {
                        "id": 7580423855,
                        "html_url": claim_url,
                        "created_at": "2026-12-10T08:47:02Z",
                        "user": {"login": "Rambolarsen"},
                        "body": "Task claim: `compact-fix-prompt-3168` — compact default handoff.",
                    },
                    {
                        "id": 7580999999,
                        "html_url": "https://github.com/Rambolarsen/orkworks/issues/3168#issuecomment-7580999999",
                        "created_at": "2026-12-10T09:23:03Z",
                        "user": {"login": "Rambolarsen"},
                        "body": f"Merged in PR #3169, releasing the linked task claim ({claim_url}) for `compact-fix-prompt-3168`.",
                    },
                ]
            },
        )
        report, code = self.mod.evaluate("Rambolarsen/orkworks", [3168], [], sources=sources)
        self.assertEqual(code, 0)
        self.assertEqual(report["issues"][0]["status"], "clear-advisory")
        self.assertEqual(report["issues"][0]["activeClaims"], [])
        self.assertEqual(len(report["issues"][0]["releasedClaims"]), 1)

    def test_closed_issue_returns_closed_status(self):
        sources = FakeSources(
            issues={
                3635: {"number": 3635, "state": "closed", "title": "Done", "html_url": "https://github.com/Rambolarsen/orkworks/issues/3635", "body": ""},
            },
        )
        report, code = self.mod.evaluate("Rambolarsen/orkworks", [3635], [], sources=sources)
        self.assertEqual(code, 2)
        self.assertEqual(report["issues"][0]["status"], "closed-issue")

    def test_closed_issue_stays_unresolved_when_global_evidence_incomplete(self):
        sources = FakeSources(
            pr_error="gh: offline",
            issues={
                3635: {"number": 3635, "state": "closed", "title": "Done", "html_url": "https://github.com/Rambolarsen/orkworks/issues/3635", "body": ""},
            },
        )
        report, code = self.mod.evaluate("Rambolarsen/orkworks", [3635], [], sources=sources)
        self.assertEqual(code, 1)
        self.assertEqual(report["issues"][0]["status"], "unresolved")

    def test_branch_boundary_and_quoted_claim_release_and_concurrent_claims(self):
        # 1. Releasing feat-123-followup must NOT release active claim feat-123
        active, released = self.mod.extract_claims([
            {
                "id": 1,
                "html_url": "https://example/1",
                "created_at": "2026-12-18T01:00:00Z",
                "user": {"login": "a"},
                "body": "Task claim: `feat-123` — owned through linked PR terminal state or explicit handoff.",
            },
            {
                "id": 2,
                "html_url": "https://example/2",
                "created_at": "2026-12-18T01:10:00Z",
                "user": {"login": "b"},
                "body": "Task claim: `feat-123-followup` — owned through linked PR terminal state or explicit handoff.",
            },
            {
                "id": 3,
                "html_url": "https://example/3",
                "created_at": "2026-12-18T02:00:00Z",
                "user": {"login": "b"},
                "body": "Claim released for `feat-123-followup` after merge.",
            },
        ])
        self.assertEqual([c["branch"] for c in active], ["feat-123"])
        self.assertEqual([c["branch"] for c in released], ["feat-123-followup"])

        # 2. A release comment quoting `> Task claim: feat-123` releases instead of adding a phantom claim
        active2, released2 = self.mod.extract_claims([
            {
                "id": 1,
                "html_url": "https://example/1",
                "created_at": "2026-12-18T01:00:00Z",
                "user": {"login": "a"},
                "body": "Task claim: `feat-123` — owned through linked PR terminal state or explicit handoff.",
            },
            {
                "id": 2,
                "html_url": "https://example/2",
                "created_at": "2026-12-18T02:00:00Z",
                "user": {"login": "a"},
                "body": "> Task claim: `feat-123`\n\nReleasing the linked task claim for `feat-123`.",
            },
        ])
        self.assertEqual(active2, [])
        self.assertEqual([c["branch"] for c in released2], ["feat-123"])

        # 3. Single-claim untargeted fallback MUST NOT release when comment names a conflicting branch or comment ID
        active3, released3 = self.mod.extract_claims([
            {
                "id": 10,
                "html_url": "https://example/10",
                "created_at": "2026-12-18T01:00:00Z",
                "user": {"login": "a"},
                "body": "Task claim: `feat-123` — owned through linked PR terminal state or explicit handoff.",
            },
            {
                "id": 11,
                "html_url": "https://example/11",
                "created_at": "2026-12-18T02:00:00Z",
                "user": {"login": "b"},
                "body": "Advisory claim released for feat-123-followup after merge.",
            },
            {
                "id": 12,
                "html_url": "https://example/12",
                "created_at": "2026-12-18T02:05:00Z",
                "user": {"login": "b"},
                "body": "Releasing the linked task claim (https://example/issues/1#issuecomment-999).",
            },
        ])
        self.assertEqual([c["branch"] for c in active3], ["feat-123"])
        self.assertEqual(released3, [])

    def test_terminal_linked_pr_ends_claim_without_release_comment_and_timeline_error_fails_closed(self):
        claim_url = "https://github.com/Rambolarsen/orkworks/issues/3168#issuecomment-7580423855"
        # Linked merged/closed PR in issue timeline ends claim without a separate release phrase
        sources = FakeSources(
            issues={
                3168: {"number": 3168, "state": "open", "title": "Open parent issue", "html_url": "https://github.com/Rambolarsen/orkworks/issues/3168", "body": ""},
            },
            issue_comments={
                3168: [
                    {
                        "id": 7580423855,
                        "html_url": claim_url,
                        "created_at": "2026-12-10T08:47:02Z",
                        "user": {"login": "Rambolarsen"},
                        "body": "Task claim: `compact-fix-prompt-3168` — compact handoff.",
                    },
                    {
                        "id": 7580999999,
                        "html_url": "https://github.com/Rambolarsen/orkworks/issues/3168#issuecomment-7580999999",
                        "created_at": "2026-12-10T09:23:03Z",
                        "user": {"login": "Rambolarsen"},
                        "body": "PR #3169 merged; first slice complete.",
                    },
                ]
            },
            timeline_prs={
                3168: [
                    {
                        "number": 3169,
                        "state": "closed",
                        "title": "fix(taskmaster): compact default recommendation handoffs (#3168)",
                        "headRefName": "",
                        "isDraft": False,
                        "url": "https://github.com/Rambolarsen/orkworks/pull/3169",
                        "body": f"Refs #3168.\nTask claim: {claim_url}",
                    }
                ]
            },
        )
        report, code = self.mod.evaluate("Rambolarsen/orkworks", [3168], [], sources=sources)
        self.assertEqual(code, 0)
        self.assertEqual(report["issues"][0]["status"], "clear-advisory")
        self.assertEqual(report["issues"][0]["activeClaims"], [])
        self.assertEqual(report["issues"][0]["releasedClaims"][0]["releasedByPrNumber"], 3169)

        # If timeline PR verification fails while a claim appears active, fail closed as unresolved
        timeline_fail = FakeSources(
            issues=sources.issues,
            issue_comments=sources.issue_comments,
            timeline_errors={3168: "HTTP 502"},
        )
        report2, code2 = self.mod.evaluate("Rambolarsen/orkworks", [3168], [], sources=timeline_fail)
        self.assertEqual(code2, 1)
        self.assertEqual(report2["issues"][0]["status"], "unresolved")

    def test_issue_matches_text_enforces_numeric_boundaries(self):
        self.assertTrue(self.mod.issue_matches_text(364, "Fixes #364 and docs"))
        self.assertTrue(self.mod.issue_matches_text(364, "https://github.com/Rambolarsen/orkworks/issues/364"))
        self.assertFalse(self.mod.issue_matches_text(364, "Fixes #3645"))
        self.assertFalse(self.mod.issue_matches_text(364, "https://github.com/Rambolarsen/orkworks/issues/3645"))

    def test_fail_closed_when_github_or_git_source_unavailable(self):
        sources = FakeSources(
            pr_error="gh: connection refused",
            issues={
                3654: {"number": 3654, "state": "open", "title": "Preflight", "html_url": "https://github.com/Rambolarsen/orkworks/issues/3654", "body": ""},
            },
        )
        report, code = self.mod.evaluate("Rambolarsen/orkworks", [3654], [], sources=sources)
        self.assertEqual(code, 1)
        self.assertEqual(report["issues"][0]["status"], "unresolved")
        self.assertEqual(report["openPrs"]["state"], "unavailable")

        wt_fail = FakeSources(
            worktree_error="git failed",
            issues={
                3654: {"number": 3654, "state": "open", "title": "Preflight", "html_url": "https://github.com/Rambolarsen/orkworks/issues/3654", "body": ""},
            },
        )
        report2, code2 = self.mod.evaluate("Rambolarsen/orkworks", [3654], [], sources=wt_fail)
        self.assertEqual(code2, 1)
        self.assertEqual(report2["issues"][0]["status"], "unresolved")
        self.assertEqual(report2["localWorktrees"]["state"], "unavailable")

        issue_err = FakeSources(issue_errors={3654: "HTTP 503"})
        report3, code3 = self.mod.evaluate("Rambolarsen/orkworks", [3654], [], sources=issue_err)
        self.assertEqual(code3, 1)
        self.assertEqual(report3["issues"][0]["status"], "unresolved")

        search_err = FakeSources(search_errors={"recommendation-brain-c1dba1f29aa67b61": "search rate limited"})
        report4, code4 = self.mod.evaluate("Rambolarsen/orkworks", [], ["recommendation-brain-c1dba1f29aa67b61"], sources=search_err)
        self.assertEqual(code4, 1)
        self.assertEqual(report4["recommendations"][0]["status"], "unresolved")

    def test_live_sources_pagination_and_fail_closed_validation(self):
        live = self.mod.LiveSources()
        two_pages = json.dumps([
            [{"number": 10, "title": "PR 10", "head": {"ref": "branch-10"}, "draft": False, "html_url": "https://gh/10", "body": ""}],
            [{"number": 11, "title": "PR 11", "head": {"ref": "branch-11"}, "draft": True, "html_url": "https://gh/11", "body": "Refs #11"}],
        ])
        with mock.patch("subprocess.check_output", return_value=two_pages):
            prs = live.list_open_prs("Rambolarsen/orkworks")
        self.assertEqual([p["number"] for p in prs], [10, 11])
        self.assertEqual(prs[1]["headRefName"], "branch-11")
        self.assertTrue(prs[1]["isDraft"])

        with mock.patch("subprocess.check_output", return_value='{"message": "unexpected object"}'):
            with self.assertRaises(RuntimeError):
                live.list_issue_comments("Rambolarsen/orkworks", 3654)

        truncated = json.dumps([{"number": i, "title": f"I{i}", "url": f"https://gh/{i}", "body": ""} for i in range(1, 51)])
        with mock.patch("subprocess.check_output", return_value=truncated):
            with self.assertRaises(RuntimeError):
                live.search_open_issues_for_recommendation("Rambolarsen/orkworks", "recommendation-brain-c1dba1f29aa67b61")

    def test_invalid_inputs_fail_closed(self):
        for bad_repo in ("../evil", "owner/..", "bad repo", "onlyone"):
            with self.subTest(repo=bad_repo):
                buf_out, buf_err = io.StringIO(), io.StringIO()
                with redirect_stdout(buf_out), redirect_stderr(buf_err):
                    rc = self.mod.main(["--repo", bad_repo, "--issue", "1"])
                self.assertEqual(rc, 1)

        buf_out, buf_err = io.StringIO(), io.StringIO()
        with redirect_stdout(buf_out), redirect_stderr(buf_err):
            rc = self.mod.main(["--repo", "Rambolarsen/orkworks", "--issue", "0"])
        self.assertEqual(rc, 1)

        buf_out, buf_err = io.StringIO(), io.StringIO()
        with redirect_stdout(buf_out), redirect_stderr(buf_err):
            rc = self.mod.main(["--repo", "Rambolarsen/orkworks", "--recommendation", "bad id; rm -rf"])
        self.assertEqual(rc, 1)

    def test_ci_and_starting_work_wire_helper(self):
        pr_ci = (REPO_ROOT / ".github" / "workflows" / "pr-ci.yml").read_text(encoding="utf-8")
        self.assertIn("python3 -B scripts/task-ownership-preflight.test.py", pr_ci)
        skill = (REPO_ROOT / "skills" / "starting-work" / "SKILL.md").read_text(encoding="utf-8")
        self.assertIn("scripts/task-ownership-preflight.py", skill)


if __name__ == "__main__":
    unittest.main()
