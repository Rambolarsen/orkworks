"""Trust boundary tests for the scheduled quality audit."""

from pathlib import Path
import json
import re
import subprocess
import tempfile
import unittest

import quality_audit as audit
import quality_audit_probe as probe

WORKFLOW = Path(__file__).resolve().parents[1] / ".github/workflows/quality-audit.yml"
SKILL = "walking-failure-paths"
FOOTER = f"\n\n*Provenance: quality-audit ({SKILL} skill).*"


def item(number, association="OWNER", login="owner", kind="User", **extra):
    return {
        "number": number, "title": f"title {number}", "body": f"body {number}", "state": "open",
        "created_at": "2026-12-01T00:00:00Z", "updated_at": "2026-12-01T00:00:00Z", "labels": [],
        "comments": 0, "author_association": association, "user": {"login": login, "type": kind}, **extra,
    }


def create(title="area: defect", body="Context" + FOOTER):
    return {"type": "create", "title": title, "body": body}


def report(*actions):
    return {"summary": "Audited one area.", "actions": list(actions)}


def no_git(*_):
    return ""


class SnapshotTests(unittest.TestCase):
    def snapshot(self, listing, comments=(), stranded="no stranded remote branches found\n", run_git=no_git):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        (root / "stranded-branches.tsv").write_text(stranded)
        audit.snapshot("o/r", root, lambda path: comments if "/comments" in path else listing, run_git)
        return {str(p.relative_to(root)): p.read_text() for p in root.rglob("*") if p.is_file()}

    def test_untrusted_text_never_reaches_the_agent(self):
        written = self.snapshot(
            [
                item(1, comments=3),
                item(2, "NONE", "stranger", title="INJECT title", body="INJECT body"),
                item(3, "CONTRIBUTOR", "fork-author", body="INJECT pr", pull_request={}),
                item(4, "CONTRIBUTOR", "github-actions[bot]", "Bot"),
                item(5, "NONE", "review-app[bot]", "Bot", body="INJECT bot"),
                item(6, "CONTRIBUTOR", "dependabot[bot]", "Bot", body="INJECT release notes", pull_request={}),
            ],
            [
                {**item(0), "body": "trusted comment"},
                {**item(0, "NONE", "stranger"), "body": "INJECT comment"},
                {**item(0, "NONE", "review-app[bot]", "Bot"), "body": "INJECT bot comment"},
            ],
        )
        self.assertNotIn("INJECT", "".join(written.values()))
        self.assertIn("trusted comment", written["open/1.md"])
        self.assertEqual({n for n in written if n.endswith(".md")}, {"open/1.md", "open/4.md"})

    def test_closed_decisions_and_branch_diffs_are_available(self):
        calls = []

        def run_git(*args):
            calls.append(args)
            if args[0] == "log":
                return "abc123 2026-12-01 INJECT\u2028INJECT title (#12)\ndef456 2026-12-02 direct\n"
            if args[-1].endswith("/orphan"):
                raise subprocess.CalledProcessError(128, "git")
            return "output"

        written = self.snapshot(
            [
                item(7, state="closed", pull_request={}, comments=1),
                item(8, state="closed", body=FOOTER),
                item(9, state="closed"),
            ],
            [{**item(0), "body": "abandoned, keep the branch"}],
            "old/work\t9d\t#7 closed\ndependabot/npm/x\t9d\tno PR\norphan\t9d\tno PR\n",
            run_git,
        )
        self.assertIn("abandoned", written["closed/7.md"])
        self.assertIn("closed/8.md", written)
        self.assertNotIn("closed/9.md", written)
        self.assertEqual(
            {n for n in written if n.startswith("branches/")}, {"branches/old__work.diff", "branches/orphan.diff"}
        )
        self.assertIn("no history", written["branches/orphan.diff"])
        self.assertEqual(written["commits.txt"], "abc123 2026-12-01 #12\ndef456 2026-12-02\n")

    def test_strangers_cannot_exhaust_the_filing_budget(self):
        fake = [item(n, "NONE", "stranger", body=FOOTER) for n in range(1, 20)]
        written = self.snapshot([*fake, *(item(n, body=FOOTER) for n in range(30, 38))])
        self.assertEqual(written["budget.txt"], "2\n")


class CollectTests(unittest.TestCase):
    def collect(self, value, secrets=()):
        with tempfile.TemporaryDirectory() as temp:
            source, output = Path(temp) / "in.json", Path(temp) / "out.json"
            source.write_text(json.dumps([{"type": "system"}, {"type": "result", "structured_output": value}]))
            audit.collect(source, output, secrets)
            return json.loads(output.read_text())

    def test_reports_larger_than_an_environment_variable_survive(self):
        large = report(*(create(body="x" * 19_000 + FOOTER) for _ in range(20)))
        self.assertGreater(len(json.dumps(large)), 128 * 1024)
        self.assertEqual(self.collect(large), large)

    def test_a_long_summary_is_shortened_and_keeps_the_actions(self):
        collected = self.collect({"summary": "x" * 30_000, "actions": [create()]})
        self.assertTrue(collected["summary"].endswith("[truncated]"))
        self.assertEqual(collected["actions"], [create()])

    def test_missing_reports_and_credentials_are_refused(self):
        with self.assertRaisesRegex(ValueError, "shape"):
            self.collect(None)
        with self.assertRaisesRegex(ValueError, "credential"):
            self.collect(report(create(body="tok-123" + FOOTER)), [None, "tok-123"])


class ProbeTests(unittest.TestCase):
    def check(self, **changes):
        def execute(executable, disallowed, calls, workdir):
            canary = calls["grep"][1]["pattern"].split("|")[1]
            results = {name: "Permission to read x has been denied." for name in calls}
            results["control"] = "control-is-readable"
            for name, value in changes.items():
                results[name.replace("_", "-")] = canary if value == "leak" else value
            done = subprocess.CompletedProcess([], 1, "stopped", "")
            return {name: value for name, value in results.items() if value is not None}, done

        return probe.probe("claude", "rules", execute)

    @unittest.skipUnless(Path(probe.BOOT_ID).exists(), "needs Linux /proc")
    def test_only_answered_and_blocked_attempts_pass(self):
        self.assertEqual(self.check(), 8)
        with self.assertRaisesRegex(ValueError, "readable through .*grep-home"):
            self.check(grep_home="leak")
        with self.assertRaisesRegex(ValueError, "not clearly refused: .*read.*no answer"):
            self.check(read=None)
        with self.assertRaisesRegex(ValueError, "nothing was tested: stopped"):
            self.check(control=None)
        with self.assertRaisesRegex(ValueError, "not clearly refused: .*timed out"):
            self.check(grep_home_parent="Ripgrep search timed out")

    def test_the_stand_in_reads_back_the_answers_it_asked_for(self):
        self.assertIn(b'"id": "toolu_read"', probe.reply({"read": ("Read", {"file_path": "/x"})}))
        self.assertIn(b"end_turn", probe.reply({}))
        answer = {"type": "tool_result", "tool_use_id": "toolu_read", "content": "no"}
        request = {"messages": [{"role": "user", "content": "hi"}, {"role": "user", "content": [answer]}]}
        self.assertEqual(probe.tool_results(request), {"read": '"no"'})


class PublishTests(unittest.TestCase):
    def plan(self, actions, items=(), skill=SKILL):
        accepted, skipped = audit.plan(report(*actions), skill, "77", items)
        return [action for _, action in accepted], [reason for _, reason in skipped]

    def refuse(self, action, message, skill=SKILL, items=None):
        accepted, reasons = self.plan([action], items or [item(1)], skill)
        self.assertEqual(accepted, [])
        self.assertRegex(reasons[0], message)

    def test_one_bad_action_does_not_discard_the_others(self):
        good = {"type": "comment", "number": 1, "body": "evidence"}
        accepted, reasons = self.plan([{**good, "number": 2}, good], [item(1), item(2, state="closed")])
        self.assertEqual((accepted, len(reasons)), ([good], 1))

    def test_budget_keeps_the_most_severe_findings(self):
        actions = [create(f"finding {n}") for n in range(4)]
        accepted, reasons = self.plan(actions, [item(n, body=FOOTER) for n in range(1, 9)])
        self.assertEqual((accepted, reasons), (actions[:2], ["over the create limit"] * 2))

    def test_new_issues_need_the_exact_provenance_footer(self):
        self.refuse(create(body="Context"), "provenance")
        self.refuse(create(body="Context" + FOOTER.replace(SKILL, "grooming-the-board")), "provenance")

    def test_targets_must_be_open_and_from_trusted_authors(self):
        comment = {"type": "comment", "number": 2, "body": "evidence"}
        self.refuse(comment, "trusted author", items=[item(2, "NONE", "stranger")])
        self.refuse(comment, "trusted author", items=[item(2, state="closed")])

    def test_only_grooming_closes_and_only_issues(self):
        close = {"type": "close", "number": 1, "body": "evidence"}
        self.refuse(close, "only grooming")
        self.refuse(close, "pull requests", "grooming-the-board", [item(1, pull_request={})])
        self.assertEqual(self.plan([close], [item(1)], "grooming-the-board"), ([close], []))

    def test_unknown_actions_fields_and_floods_are_refused(self):
        self.refuse({"type": "delete", "number": 1, "body": "x"}, "unknown action")
        self.refuse({**create(), "assignees": ["x"]}, "unexpected create")
        accepted, reasons = self.plan([{"type": "comment", "number": 1, "body": "x"}] * 25, [item(1)])
        self.assertEqual((len(accepted), len(reasons)), (audit.MAX_COMMENT, 5))

    def test_a_rerun_cannot_close_more_than_the_limit(self):
        closes = [{"type": "close", "number": n, "body": "why"} for n in range(1, 26)]
        first, _ = self.plan(closes, [item(n) for n in range(1, 26)], "grooming-the-board")
        self.assertEqual(len(first), audit.MAX_CLOSE)
        after = [item(n, state="closed" if n <= audit.MAX_CLOSE else "open") for n in range(1, 26)]
        self.assertEqual(self.plan(closes, after, "grooming-the-board")[0], [])

    def test_a_new_report_is_not_mistaken_for_an_earlier_one(self):
        self.assertEqual(audit.report_id("a"), audit.report_id("a"))
        self.assertNotEqual(audit.report_id("a"), audit.report_id("b"))

    def test_failures_are_isolated_and_a_rerun_repeats_nothing(self):
        board, comments, broken = [item(1), item(2)], {1: [], 2: []}, {"repos/o/r/issues/1/comments"}

        def call(*args, payload=None):
            path = args[-1]
            if path in broken:
                raise subprocess.CalledProcessError(1, "gh")
            if path == "repos/o/r/issues":
                board.append(item(len(board) + 1, "CONTRIBUTOR", "github-actions[bot]", "Bot", **payload))
                return {"number": len(board)}
            if path.endswith("/comments"):
                comments[int(path.split("/")[4])].append({**item(0), **payload})
            else:
                board[int(path.split("/")[4]) - 1].update(payload)
            return {}

        def fetch(path):
            return comments[int(path.split("/")[4])] if "/comments" in path else board

        skill = "grooming-the-board"
        actions = report(
            create("$(id)", "Context" + FOOTER.replace(SKILL, skill)),
            {"type": "comment", "number": 1, "body": "note"},
            {"type": "close", "number": 2, "body": "why"},
        )
        with tempfile.TemporaryDirectory() as temp:
            source, summary = Path(temp) / "report.json", Path(temp) / "summary.md"
            source.write_text(json.dumps(actions))

            def run():
                return audit.publish("o/r", skill, source, summary, call, fetch)

            self.assertEqual(run(), 1)
            self.assertEqual(board[1]["state"], "closed")
            broken.clear()
            self.assertEqual(run(), 0)
            self.assertEqual(run(), 0)
            self.assertIn("Audited one area.", summary.read_text())
        self.assertEqual([i["title"] for i in board[2:]], ["$(id)"])
        self.assertEqual((len(comments[1]), len(comments[2])), (1, 1))


class WorkflowTests(unittest.TestCase):
    def test_agent_job_has_no_write_token_or_shell(self):
        agent, publisher = WORKFLOW.read_text().split("\n  publish:\n")
        self.assertIn("claude-code-action@", agent)
        self.assertNotIn(": write", agent)
        self.assertIn("persist-credentials: false", agent)
        self.assertEqual(re.findall(r'--(?:allowedT|t)ools "([^"]+)"', agent), ["Read,Grep,Glob"] * 2)
        self.assertNotIn("CLAUDE_CODE_OAUTH_TOKEN", publisher)
        self.assertNotIn("claude-code-action", publisher)


if __name__ == "__main__":
    unittest.main()
